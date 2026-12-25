//! What the tests with the REAL adam-rs image share: its one pin, a throwaway Postgres and a scripted model beside the agent, and the
//! agent itself, asked over A2A from inside its own pod (its NetworkPolicy names nobody else).
//!
//! The image is 3 GB, and the kubelet pulls it by digest: the first agent of a cluster is most of the wait.

use regex_lite::Regex;

use super::*;

/// The one form of a pin of the image that is accepted: a tag AND a digest. The tag is a build of the main branch (`sha-<7 hex>`) or a
/// release (`X.Y.Z`, with no leading zero and no pre-release). The same rule is in bin/operator/tests/coder_pin/mod.rs.
const PIN: &str = r"^ghcr\.io/vymalo/another-adam-rs/coder:(sha-[0-9a-f]{7}|(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*))@sha256:[0-9a-f]{64}$";
/// What the support files say where the image goes.
const PLACEHOLDER: &str = "__CODER_IMAGE__";
/// The label of a part of a support file.
const PART: &str = "aap-e2e/part";
const ROLLOUT: Duration = secs(300);

pub fn is_pin(reference: &str) -> bool {
    Regex::new(PIN).is_ok_and(|pin| pin.is_match(reference))
}

/// How long the first agent of a cluster may take, with the pull of its image.
pub fn first_ready() -> Duration {
    ready_timeout("1500")
}

/// The image that an AgentConfig of a file of `tests/e2e` names. The file pins one, as every test does.
pub fn pinned_image(file: &str) -> Result<String> {
    let path = root().join("deploy/operator/tests/e2e").join(file);
    let text = std::fs::read_to_string(&path).with_context(|| format!("read {path:?}"))?;
    let mut pins: Vec<_> = text
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("ref: "))
        .collect();
    pins.sort_unstable();
    pins.dedup();
    let [pin] = pins[..] else {
        bail!("{file} pins no image, or different ones: {pins:?}")
    };
    ensure!(
        is_pin(pin),
        "the image of {file} is not a sha-<7 hex> or X.Y.Z tag with @sha256:<64 hex>: {pin}"
    );
    Ok(pin.into())
}

/// The cluster is no older than what the platform supports.
pub fn supported_cluster() -> Result<()> {
    let version: Value = serde_json::from_str(&run_kubectl(&["version", "-o", "json"])?)?;
    let minor: u32 = version["serverVersion"]["minor"]
        .as_str()
        .and_then(|minor| minor.trim_end_matches('+').parse().ok())
        .context("cannot read the cluster's Kubernetes version")?;
    ensure!(
        minor >= 37,
        "the cluster is Kubernetes 1.{minor}: the platform's floor is 1.37 (AD-067)"
    );
    run_kubectl(&[
        "wait",
        "--for=condition=Ready",
        "node",
        "--all",
        "--timeout=180s",
    ])?;
    ok(format!(
        "the cluster is Kubernetes 1.{minor} and its node is Ready"
    ));
    Ok(())
}

impl Run {
    /// The objects of a file of `tests/e2e`, with the image where the file leaves a place for it.
    pub fn manifest_with(&self, file: &str, image: &str) -> Result<Vec<Value>> {
        let objects = json!(self.manifest(file)?).to_string();
        Ok(serde_json::from_str(&objects.replace(PLACEHOLDER, image))?)
    }
}

impl Place<'_> {
    pub fn apply_all(&self, objects: impl IntoIterator<Item = Value>) -> Result<()> {
        objects
            .into_iter()
            .try_for_each(|object| self.apply(object))
    }

    /// Applies one part of a support file, and waits for its Deployment.
    pub fn start_part(&self, objects: &[Value], part: &str) -> Result<()> {
        self.start_part_in(objects, part, ROLLOUT)
    }

    /// The same with a limit of its own: the first Deployment on the agent's image waits for its pull.
    pub fn start_part_in(&self, objects: &[Value], part: &str, limit: Duration) -> Result<()> {
        let of_the_part = |object: &&Value| object["metadata"]["labels"][PART] == part;
        let objects: Vec<_> = objects.iter().filter(of_the_part).cloned().collect();
        let deployment = objects
            .iter()
            .find(|object| object["kind"] == "Deployment")
            .and_then(|object| object["metadata"]["name"].as_str())
            .map(String::from)
            .with_context(|| format!("no Deployment is labelled {PART}={part}"))?;
        self.apply_all(objects)?;
        self.rolled_out(&deployment, limit)
    }

    pub fn rolled_out(&self, deployment: &str, limit: Duration) -> Result<()> {
        self.kubectl(&[
            "rollout",
            "status",
            &format!("deployment/{deployment}"),
            &format!("--timeout={}s", limit.as_secs()),
        ])
        .map(drop)
    }

    /// A command in a container of a pod.
    pub fn exec(&self, pod: &str, container: &str, command: &[&str]) -> Result<String> {
        self.kubectl(&[&["exec", pod, "-c", container, "--"], command].concat())
    }

    /// The log of a container. One without a line that only its program writes would pass any scan, and one with a panic is an error.
    pub fn log(&self, pod: &str, container: &str, own: &str) -> Result<String> {
        let log = plain(&self.kubectl(&["logs", pod, "-c", container, "--tail=-1"])?);
        ensure!(
            log.contains(own),
            "the log of {container} in {pod} does not hold '{own}': {}",
            head(&log, 600)
        );
        ensure!(
            !log.contains("panicked at"),
            "the log of {container} in {pod} holds a panic"
        );
        Ok(log)
    }

    /// Makes the ConfigMap that holds a script of `tests/e2e`.
    pub fn script(&self, name: &str, file: &str) -> Result<()> {
        let path = root().join("deploy/operator/tests/e2e").join(file);
        let text = std::fs::read_to_string(&path).with_context(|| format!("read {path:?}"))?;
        self.apply(json!({
            "apiVersion": "v1", "kind": "ConfigMap", "metadata": {"name": name}, "data": {file: text},
        }))
    }
}

/// A running agent, as its own pod reaches it.
pub struct Agent<'a> {
    pub run: &'a Run,
    pub pod: String,
    pub bearer: &'a str,
}

/// What the agent says of a task.
#[derive(Debug, Default, PartialEq)]
pub struct Task {
    pub state: String,
    /// The text of its last message.
    pub answer: String,
}

impl Task {
    fn of(result: &Value) -> Self {
        let status = &result["status"];
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        Self {
            state: text(&status["state"]),
            answer: text(&status["message"]["parts"][0]["text"]),
        }
    }

    /// It moves no more: it ended, or it waits for a person.
    fn is_over(&self) -> bool {
        matches!(
            self.state.trim_start_matches("TASK_STATE_"),
            "COMPLETED" | "FAILED" | "CANCELED" | "REJECTED" | "INPUT_REQUIRED"
        )
    }

    pub fn is(&self, state: &str) -> Result<()> {
        ensure!(
            self.state == format!("TASK_STATE_{state}"),
            "the task is {}, not {state}: {}",
            self.state,
            head(&self.answer, 500)
        );
        Ok(())
    }
}

impl Agent<'_> {
    /// A command in the agent's container.
    pub fn exec(&self, command: &[&str]) -> Result<String> {
        self.run.home().exec(&self.pod, "agent", command)
    }

    /// The command that makes a JSON-RPC call of A2A.
    fn curl(&self, options: &[&str], method: &str, params: Value) -> Vec<String> {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let headers = [
            "-H",
            &format!("Authorization: Bearer {}", self.bearer),
            "-H",
            "Content-Type: application/json",
        ];
        let call = [
            "-X",
            "POST",
            "-d",
            &body.to_string(),
            "http://127.0.0.1:8080/",
        ];
        [&["curl"], options, &headers, &call]
            .concat()
            .into_iter()
            .map(String::from)
            .collect()
    }

    /// The result of a call. What the agent said is kept for the scan at the end.
    fn call(&self, method: &str, params: Value) -> Result<Value> {
        let command = self.curl(&["-sS", "-m", "60"], method, params);
        let said = self.exec(&command.iter().map(String::as_str).collect::<Vec<_>>())?;
        self.run.seen.borrow_mut().push_str(&said);
        let mut answer: Value = serde_json::from_str(&said)
            .with_context(|| format!("{method}: not JSON: {}", head(&said, 300)))?;
        ensure!(
            answer["result"].is_object(),
            "{method} gave no result: {}",
            head(&said, 400)
        );
        Ok(answer["result"].take())
    }

    /// Sends a message that begins a conversation, and does not wait: the id of its task.
    pub fn send(&self, text: &str) -> Result<String> {
        let configuration = json!({"returnImmediately": true});
        let params = json!({"message": message(text)?, "configuration": configuration});
        let result = self.call("SendMessage", params)?;
        result["task"]["id"]
            .as_str()
            .map(String::from)
            .with_context(|| format!("SendMessage gave no task: {result}"))
    }

    /// Sends a message that begins a conversation, and reads the stream of what happens, with an extension of A2A.
    pub fn stream(&self, text: &str, extension: &str) -> Result<Background> {
        let extension = format!("A2A-Extensions: {extension}");
        let options = ["-sN", "-m", "1200", "-H", &extension];
        let params = json!({"message": message(text)?});
        kubectl(&["-n", self.run.namespace, "exec", &self.pod])
            .args(["-c", "agent", "--"])
            .args(self.curl(&options, "SendStreamingMessage", params))
            .background(&self.run.work.path().join("stream.log"))
    }

    pub fn task(&self, id: &str) -> Result<Task> {
        Ok(Task::of(&self.call("GetTask", json!({"id": id}))?))
    }

    /// Waits for a task to end, however it ends.
    pub fn ended(&self, id: &str) -> Result<Task> {
        self.ended_in(id, secs(240))
    }

    pub fn ended_in(&self, id: &str, limit: Duration) -> Result<Task> {
        until(limit, POLL, "the task to end", || {
            let task = self.task(id)?;
            ensure!(task.is_over(), "it is {}", task.state);
            Ok(task)
        })
    }

    /// What the scripted model was asked, and the tool results that it was given.
    pub fn journal(&self, model: &str) -> Result<Vec<Value>> {
        let url = format!("http://{model}:8080/journal");
        let said = self.exec(&["curl", "-sS", "-m", "20", &url])?;
        self.run.seen.borrow_mut().push_str(&said);
        serde_json::from_str(&said)
            .with_context(|| format!("the journal is not a list: {}", head(&said, 300)))
    }
}

fn message(text: &str) -> Result<Value> {
    let id = format!("e2e-{}", random(6)?);
    Ok(json!({"messageId": id, "role": "ROLE_USER", "parts": [{"text": text}]}))
}

/// The turns of a journal that are about a run.
pub fn turns(journal: &[Value], run: impl Fn(&Value) -> bool) -> Vec<u64> {
    let asked = journal.iter().filter(|entry| run(entry));
    asked.filter_map(|entry| entry["step"].as_u64()).collect()
}

/// The container of a pod or of a pod template.
pub fn container<'a>(spec: &'a Value, name: &str) -> Result<&'a Value> {
    list(&spec["containers"])
        .find(|container| container["name"] == name)
        .with_context(|| format!("no container {name}"))
}

/// An environment variable of a container.
pub fn variable<'a>(container: &'a Value, name: &str) -> &'a Value {
    list(&container["env"])
        .find(|variable| variable["name"] == name)
        .unwrap_or(&Value::Null)
}

/// An environment variable comes from a key of a Secret, and its value is not in the pod.
pub fn from_secret(container: &Value, name: &str, secret: &str, key: &str) -> Result<()> {
    let variable = variable(container, name);
    let source = &variable["valueFrom"]["secretKeyRef"];
    ensure!(
        source["name"] == secret && source["key"] == key && variable.get("value").is_none(),
        "{name} does not come from {secret}/{key}: {source}"
    );
    Ok(())
}

/// The text of a file of `tests/e2e`.
#[cfg(test)]
pub fn fixture(file: &str) -> String {
    let path = root().join("deploy/operator/tests/e2e").join(file);
    std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

/// A file names all of these: a broken fixture is found here, and not minutes into a job.
#[cfg(test)]
pub fn names(file: &str, wanted: &[&str]) {
    let text = fixture(file);
    for name in wanted {
        assert!(
            text.lines().any(|line| line
                .split(" #")
                .next()
                .unwrap_or_default()
                .trim_end()
                .ends_with(name)),
            "{file} does not say {name}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pin_has_a_tag_of_a_known_form_and_a_digest() {
        const IMAGE: &str = "ghcr.io/vymalo/another-adam-rs/coder";
        let hex = "0123456789abcdef".repeat(4);
        for tag in ["sha-b6ff2ba", "0.41.0", "1.0.10", "10.200.3000"] {
            assert!(is_pin(&format!("{IMAGE}:{tag}@sha256:{hex}")), "{tag}");
        }
        for tag in [
            "latest",
            "v0.41.0",
            "0.41",
            "0.41.0-rc.1",
            "0.41.0.1",
            "00.41.0",
            "0.041.0",
            "sha-b6ff2b",
            "sha-b6ff2bab",
            "sha-B6FF2BA",
        ] {
            assert!(!is_pin(&format!("{IMAGE}:{tag}@sha256:{hex}")), "{tag}");
        }
        for bad in [
            format!("{IMAGE}:0.41.0"),
            format!("{IMAGE}:sha-b6ff2ba"),
            format!("{IMAGE}:0.41.0@sha256:{}", &hex[1..]),
            format!("{IMAGE}@sha256:{hex}"),
            format!("{IMAGE}:0.41.0@sha256:{hex}a"),
            format!("x{IMAGE}:0.41.0@sha256:{hex}"),
            format!("ghcr.io/other/coder:0.41.0@sha256:{hex}"),
        ] {
            assert!(!is_pin(&bad), "{bad}");
        }
    }

    #[test]
    fn every_file_pins_one_image() {
        let pins = ["coder.yaml", "run-pods.yaml", "sleep.yaml"].map(|f| pinned_image(f).unwrap());
        assert!(pins.iter().all(|pin| *pin == pins[0]), "{pins:?}");
    }

    #[test]
    fn a_task_is_over_when_it_ended_or_waits_for_a_person() {
        let task = |state: &str| {
            Task::of(&json!({"status": {"state": state, "message": {"parts": [{"text": "hi"}]}}}))
        };
        assert_eq!(task("TASK_STATE_COMPLETED").answer, "hi");
        assert!(task("TASK_STATE_COMPLETED").is_over());
        assert!(task("TASK_STATE_COMPLETED").is("COMPLETED").is_ok());
        assert!(task("TASK_STATE_INPUT_REQUIRED").is_over());
        assert!(!task("TASK_STATE_WORKING").is_over());
        assert!(!Task::of(&json!({})).is_over());
    }

    #[test]
    fn a_variable_with_its_value_in_the_pod_is_not_from_a_secret() {
        let source = json!({"secretKeyRef": {"name": "s", "key": "k"}});
        let pod = json!({"env": [{"name": "A", "valueFrom": source}, {"name": "B", "value": "v"}]});
        assert!(from_secret(&pod, "A", "s", "k").is_ok());
        assert!(from_secret(&pod, "A", "s", "other").is_err());
        assert!(from_secret(&pod, "B", "s", "k").is_err());
        assert!(from_secret(&pod, "C", "s", "k").is_err());
    }
}
