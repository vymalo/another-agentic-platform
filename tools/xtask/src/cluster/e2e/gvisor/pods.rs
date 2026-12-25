//! The pods of the measurement: the operator's template, with as little changed as these images allow, and what was found.

use std::cell::{Cell, RefCell};

use super::*;

#[derive(Clone, Copy, PartialEq)]
pub enum Runtime {
    Runsc,
    /// The node's own: the control of every measure.
    Runc,
}

impl std::fmt::Display for Runtime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Runsc => "runsc",
            Self::Runc => "runc",
        })
    }
}

/// Who makes a pod. The admission policy judges the pods of the agent's account alone: one without the class, or with a relaxed security
/// context, is the administrator's.
#[derive(Clone, Copy, PartialEq)]
pub enum By {
    Agent,
    Administrator,
}

pub struct Bench<'a> {
    pub run: &'a Run,
    base: Value,
    summary: RefCell<Vec<String>>,
    breached: Cell<bool>,
}

impl<'a> Bench<'a> {
    pub fn new(run: &'a Run) -> Result<Self> {
        let map = home_has(run, &format!("configmap/{CODER}-run-pod"))?;
        let template = map["data"]["pod.yaml"].as_str().unwrap_or_default();
        Ok(Self {
            run,
            base: base(serde_json::from_str(template).context("the template is not JSON")?)?,
            summary: RefCell::default(),
            breached: Cell::new(false),
        })
    }

    /// The pod of the template, with this name, image and runtime.
    pub fn pod(&self, name: &str, image: &str, runtime: Runtime) -> Value {
        let mut pod = self.base.clone();
        pod["metadata"]["name"] = json!(name);
        pod["spec"]["containers"][0]["image"] = json!(image);
        if runtime == Runtime::Runc
            && let Some(spec) = pod["spec"].as_object_mut()
        {
            spec.remove("runtimeClassName");
        }
        pod
    }

    fn create_with(&self, pod: &Value, by: By, more: &[&str]) -> Result<()> {
        let account = format!("--as=system:serviceaccount:{NAMESPACE}:{CODER}");
        let mut create = kubectl(&["create", "-f", "-"]).args(more);
        if by == By::Agent {
            create = create.arg(account);
        }
        let (code, _, err) = create.feed(pod.to_string().as_bytes())?;
        ensure!(code == 0, "{}", head(&err, 400));
        Ok(())
    }

    pub fn create(&self, pod: &Value, by: By) -> Result<()> {
        self.create_with(pod, by, &[])
    }

    /// Whether the agent's account may make the pod, without making it.
    pub fn may_create(&self, pod: &Value) -> Result<()> {
        self.create_with(pod, By::Agent, &["--dry-run=server"])
    }

    /// Makes a pod and waits until it is Ready.
    pub fn start(&self, pod: &Value, by: By) -> Result<()> {
        self.create(pod, by)?;
        self.ready(pod["metadata"]["name"].as_str().unwrap_or_default())
    }

    pub fn ready(&self, name: &str) -> Result<()> {
        self.ready_in(name, ready_timeout("420"))
    }

    /// Waits until a pod is Ready, or until its image turns out not to exist. The error has the last events of the pod.
    pub fn ready_in(&self, name: &str, limit: Duration) -> Result<()> {
        let home = self.run.home();
        let deadline = Instant::now() + limit;
        let late = loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let wait = home.kubectl(&[
                "wait",
                &format!("pod/{name}"),
                "--for=condition=Ready",
                &format!("--timeout={}s", left.min(secs(15)).as_secs()),
            ]);
            let Err(late) = wait else { return Ok(()) };
            // A pod that cannot be read now is asked for again, up to the limit.
            let missing = home
                .kubectl(&["get", "pod", name, "-o", "json"])
                .ok()
                .and_then(|pod| missing_image(&serde_json::from_str(&pod).ok()?));
            if let Some(why) = missing {
                break anyhow!("its image does not exist: {why}");
            }
            if Instant::now() >= deadline {
                break late;
            }
        };
        let events = home.kubectl(&[
            "get",
            "events",
            &format!("--field-selector=involvedObject.name={name}"),
            "--sort-by=.lastTimestamp",
            "-o",
            r#"jsonpath={range .items[*]}{.reason}: {.message}{"\n"}{end}"#,
        ])?;
        let events: Vec<_> = events.lines().rev().take(3).collect();
        bail!(
            "{name} is not Ready ({late:#}); its last events: {}",
            events.join(" | ")
        )
    }

    /// Runs a shell program in the container `run`: what it printed. A failure has the end of it.
    pub fn program(&self, pod: &str, program: &str) -> Result<String> {
        let exec = ["-n", NAMESPACE, "exec", pod, "-c", "run", "--"];
        let (code, out, err) = kubectl(&[&exec[..], &["sh", "-c", program]].concat()).capture()?;
        ensure!(
            code == 0,
            "exit {code}: {}",
            flat(&format!("{out}{err}"), 420)
        );
        Ok(out)
    }

    pub fn delete(&self, pods: &[&str]) {
        let delete = kubectl(&["-n", NAMESPACE, "delete", "pod"])
            .args(pods)
            .args(["--ignore-not-found", "--timeout=90s"]);
        undo(&delete);
    }

    /// A result, for the summary.
    pub fn record(&self, result: impl std::fmt::Display) {
        println!("MEASURE {result}");
        self.summary.borrow_mut().push(result.to_string());
    }

    /// A result that fails the job at its end: the admission policy did not do its work.
    pub fn breach(&self, result: impl std::fmt::Display) {
        self.breached.set(true);
        self.record(format!("FAILED {result}"));
    }

    pub fn is_breached(&self) -> bool {
        self.breached.get()
    }

    pub fn summary(&self) -> String {
        self.summary.borrow().join("\n")
    }
}

/// The pod that a coder builds from the template: the names, labels and annotations that it fills in, and the subPath that it gives every
/// mount of the volume (the policy asks for one). What is of this job alone: the image is alpine, which has no `tini`, so the command is a
/// `sleep`; and the container that copies adam's tools, which alpine does not have, does nothing.
fn base(mut pod: Value) -> Result<Value> {
    ensure!(
        pod["spec"]["runtimeClassName"] == CLASS,
        "the template does not name the class {CLASS}: {}",
        pod["spec"]["runtimeClassName"]
    );
    ensure!(
        pod["spec"]["initContainers"][0]["image"] == ALPINE,
        "the template's first container does not run the agent's image: {}",
        pod["spec"]["initContainers"][0]["image"]
    );
    let metadata = &mut pod["metadata"];
    metadata["namespace"] = json!(NAMESPACE);
    metadata["labels"]["app.kubernetes.io/managed-by"] = json!("adam-agent");
    metadata["labels"]["app.kubernetes.io/instance"] = json!(CODER);
    metadata["labels"]["adam.vymalo.com/run"] = json!("0123456789ab");
    metadata["annotations"] = json!({
        "adam.vymalo.com/run-id": "gvisor",
        "adam.vymalo.com/worker": format!("{CODER}-0"),
    });
    let spec = &mut pod["spec"];
    spec["containers"][0]["command"] = json!(["sleep", "infinity"]);
    spec["initContainers"][0]["command"] = json!(["true"]);
    for container in spec["containers"].as_array_mut().into_iter().flatten() {
        for mount in container["volumeMounts"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .filter(|mount| mount["name"] == "work")
        {
            mount["subPath"] = json!("gvisor");
        }
    }
    Ok(pod)
}

/// Adds an entry to a list of an object, which may not have it yet.
pub fn push(list: &mut Value, entry: Value) {
    match list.as_array_mut() {
        Some(list) => list.push(entry),
        None => *list = json!([entry]),
    }
}

/// What the kubelet says of an image that its registry does not have. Another failure to pull may pass, so it is no answer.
fn missing_image(pod: &Value) -> Option<String> {
    ["initContainerStatuses", "containerStatuses"]
        .iter()
        .filter_map(|list| pod["status"][list].as_array())
        .flatten()
        .map(|container| &container["state"]["waiting"])
        .filter(|waiting| {
            matches!(
                waiting["reason"].as_str(),
                Some("ErrImagePull" | "ImagePullBackOff")
            )
        })
        .filter_map(|waiting| waiting["message"].as_str())
        .find(|message| message.trim_end().ends_with(": not found"))
        .map(|message| flat(message, 300))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template() -> Value {
        json!({"metadata": {"labels": {"kept": "yes"}}, "spec": {
            "runtimeClassName": CLASS,
            "initContainers": [{"image": ALPINE, "command": ["cp"]}],
            "containers": [{"image": "run", "volumeMounts": [
                {"name": "work", "mountPath": "/work"}, {"name": "tools", "mountPath": "/tools"},
            ]}],
        }})
    }

    #[test]
    fn only_an_image_that_does_not_exist_ends_the_wait() {
        let pod = |reason: &str, message: &str| {
            json!({"status": {"containerStatuses": [
                {"state": {"running": {}}},
                {"state": {"waiting": {"reason": reason, "message": message}}},
            ]}})
        };
        let gone =
            "failed to resolve reference \"quay.io/x@sha256:0\": quay.io/x@sha256:0: not found";
        for reason in ["ErrImagePull", "ImagePullBackOff"] {
            assert!(missing_image(&pod(reason, gone)).is_some(), "{reason}");
        }
        for (reason, message) in [
            ("ErrImagePull", "dial tcp: i/o timeout"),
            ("ErrImagePull", "lookup quay.io: host not found, try again"),
            ("ContainerCreating", gone),
        ] {
            assert_eq!(missing_image(&pod(reason, message)), None, "{message}");
        }
        assert_eq!(missing_image(&json!({})), None);
    }

    #[test]
    fn the_base_is_the_template_with_what_a_coder_fills_in() {
        let pod = base(template()).unwrap();
        assert_eq!(pod["metadata"]["labels"]["kept"], "yes");
        assert_eq!(
            pod["metadata"]["labels"]["app.kubernetes.io/instance"],
            CODER
        );
        let mounts = &pod["spec"]["containers"][0]["volumeMounts"];
        assert_eq!(mounts[0]["subPath"], "gvisor");
        assert_eq!(mounts[1].get("subPath"), None);
    }

    #[test]
    fn a_template_without_the_class_or_on_another_image_is_no_base() {
        for (at, value) in [
            ("/spec/runtimeClassName", Value::Null),
            ("/spec/initContainers/0/image", json!("other")),
        ] {
            let mut wrong = template();
            *wrong.pointer_mut(at).unwrap() = value;
            assert!(base(wrong).is_err(), "{at}");
        }
    }
}
