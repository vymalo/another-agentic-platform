//! The run pods of an agent, as the cluster has them and as a command in them sees itself.

use super::*;

/// The run pod of one task.
pub struct RunPod<'a> {
    pub run: &'a Run,
    pub name: String,
}

/// The run pods of an agent, those that are going included.
pub fn run_pods(run: &Run, agent: &str) -> Result<Vec<Value>> {
    let selector = format!("app.kubernetes.io/instance={agent},{RUN_LABEL}");
    let pods = run
        .home()
        .kubectl(&["get", "pods", "-l", &selector, "-o", "json"])?;
    let mut pods: Value = serde_json::from_str(&pods)?;
    Ok(serde_json::from_value(pods["items"].take())?)
}

/// The run pods of an agent are gone.
pub fn none_left(run: &Run, agent: &str) -> Result<()> {
    until(secs(300), POLL, "the run pods to be gone", || {
        let left = run_pods(run, agent)?.len();
        ensure!(left == 0, "{left} are still there");
        Ok(())
    })
}

impl<'a> RunPod<'a> {
    /// The pod of a task, which names it in an annotation, or nothing.
    pub fn find(run: &'a Run, agent: &str, task: &str) -> Result<Option<Self>> {
        let of_the_task =
            |pod: &&Value| pod["metadata"]["annotations"]["adam.vymalo.com/run-id"] == task;
        let pods = run_pods(run, agent)?;
        let name = pods
            .iter()
            .find(of_the_task)
            .and_then(|pod| pod["metadata"]["name"].as_str());
        Ok(name.map(|name| Self {
            run,
            name: name.into(),
        }))
    }

    /// Waits for the pod of a task to be there and Ready.
    pub fn ready(run: &'a Run, agent: &str, task: &str) -> Result<Self> {
        let pod = until(secs(300), POLL, "the coder to make a run pod", || {
            Self::find(run, agent, task)?.with_context(|| format!("the task {task} has none"))
        })?;
        let resource = format!("pod/{}", pod.name);
        run.home()
            .await_object(&resource, secs(300), "to be Ready", |pod| {
                condition(pod, "Ready")
            })?;
        Ok(pod)
    }

    /// A command in the container that the commands of the run run in.
    pub fn exec(&self, command: &[&str]) -> Result<String> {
        self.run.home().exec(&self.name, "run", command)
    }

    /// Lets the command of the run end.
    pub fn release(&self, run: &str) -> Result<()> {
        self.exec(&["touch", &format!("/tmp/release-{run}")])
            .map(drop)
    }

    /// What the command of the run wrote in the pod, once it wrote the line of the last key.
    pub fn probe(&self, run: &str, last: &str) -> Result<Probe> {
        let file = format!("/tmp/probe-{run}.out");
        until(secs(120), POLL, "the command to write what it sees", || {
            let probe = Probe(self.exec(&["cat", &file])?);
            ensure!(probe.find(last).is_some(), "{file} has no line {last}=");
            Ok(probe)
        })
    }

    /// The pod that the kubelet runs is the one that the operator's template describes, narrowed to the run. Gives the pod.
    pub fn is_of_the_template(&self, task: &str) -> Result<Value> {
        let name = &self.name;
        let pod = self.run.home().read(&format!("pod/{name}"))?;
        let template = template(self.run)?;
        of_the_template(&pod, &template, task).with_context(|| format!("the run pod {name}"))?;
        holds_no_secret(&pod["spec"]).with_context(|| format!("the run pod {name}"))?;
        Ok(pod)
    }
}

/// The template of the run pods that the operator made for the coder.
pub fn template(run: &Run) -> Result<Value> {
    let map = run.home().read(&format!("configmap/{CODER}-run-pod"))?;
    let template = map["data"]["pod.yaml"].as_str().unwrap_or_default();
    serde_json::from_str(template).context("the template is not a Pod in JSON")
}

/// Every alternative of the pod's placement holds it to the node type of the values.
pub fn is_pinned(spec: &Value) -> bool {
    let required =
        &spec["affinity"]["nodeAffinity"]["requiredDuringSchedulingIgnoredDuringExecution"];
    let (key, value) = NODE_TYPE;
    let mut terms = list(&required["nodeSelectorTerms"]).peekable();
    terms.peek().is_some()
        && terms.all(|term| {
            list(&term["matchExpressions"])
                .any(|e| e["key"] == key && e["operator"] == "In" && e["values"] == json!([value]))
        })
}

fn of_the_template(pod: &Value, template: &Value, task: &str) -> Result<()> {
    let (spec, wanted) = (&pod["spec"], &template["spec"]);
    let run = &spec["containers"][0];
    same("the phase", &pod["status"]["phase"], json!("Running"))?;
    same("the class", &spec["priorityClassName"], json!(CLASS))?;
    same(
        "the class of the template",
        &wanted["priorityClassName"],
        json!(CLASS),
    )?;
    let labels = &pod["metadata"]["labels"];
    same(
        "the label managed-by",
        &labels["app.kubernetes.io/managed-by"],
        json!("adam-agent"),
    )?;
    same(
        "the label instance",
        &labels["app.kubernetes.io/instance"],
        json!(CODER),
    )?;
    ensure!(
        labels[RUN_LABEL]
            .as_str()
            .is_some_and(|run| !run.is_empty()),
        "it has no label {RUN_LABEL}"
    );
    same(
        "the task",
        &pod["metadata"]["annotations"]["adam.vymalo.com/run-id"],
        json!(task),
    )?;
    same(
        "whether it mounts a token",
        &spec["automountServiceAccountToken"],
        json!(false),
    )?;
    ensure!(
        is_pinned(spec),
        "it is not pinned to {NODE_TYPE:?}: {}",
        spec["affinity"]
    );
    let names = |containers: &Value| -> Vec<Value> {
        list(containers).map(|c| c["name"].clone()).collect()
    };
    ensure!(
        names(&spec["containers"]) == ["run"] && names(&spec["initContainers"]) == ["tools"],
        "its containers are not run, and tools before it"
    );
    for part in [
        "/containers/0/image",
        "/containers/0/resources",
        "/initContainers/0/image",
    ] {
        let of = |spec: &Value| spec.pointer(part).cloned().unwrap_or_default();
        same(part, &of(spec), of(wanted))?;
    }
    let image = run["image"].as_str().unwrap_or_default();
    let digest = image.rsplit_once("@sha256:").map_or("", |(_, hex)| hex);
    ensure!(
        digest.len() == 64,
        "its image is not pinned by digest: {image}"
    );
    let status = &pod["status"]["containerStatuses"][0];
    ensure!(
        status["ready"] == true
            && status["imageID"]
                .as_str()
                .is_some_and(|id| id.ends_with(digest)),
        "its container is not ready on the pinned image: {status}"
    );
    let security = &spec["securityContext"];
    ensure!(
        security["runAsUser"] == 10001 && security["runAsNonRoot"] == true,
        "it does not run as 10001: {security}"
    );
    // The network of the pod is closed: a command reaches the internet through the proxy or not at all.
    let (proxy, of_template) = (
        proxy_variables(run),
        proxy_variables(&wanted["containers"][0]),
    );
    ensure!(
        proxy == of_template && proxy == want_proxy(),
        "its proxy variables are {proxy:?}, and the template's {of_template:?}"
    );
    Ok(())
}

/// The variables that send a program through the egress proxy. Programs read one case or the other.
pub fn want_proxy() -> Vec<(String, String)> {
    const LOCAL: &str = "localhost,127.0.0.1";
    [
        ("HTTPS_PROXY", PROXY_URL),
        ("HTTP_PROXY", PROXY_URL),
        ("NO_PROXY", LOCAL),
        ("http_proxy", PROXY_URL),
        ("https_proxy", PROXY_URL),
        ("no_proxy", LOCAL),
    ]
    .map(|(name, value)| (name.into(), value.into()))
    .to_vec()
}

fn proxy_variables(container: &Value) -> Vec<(String, String)> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let mut variables: Vec<_> = list(&container["env"])
        .map(|variable| (text(&variable["name"]), text(&variable["value"])))
        .filter(|(name, _)| name.to_lowercase().ends_with("_proxy"))
        .collect();
    variables.sort_unstable();
    variables
}

/// No Secret and no token reaches a run pod (adam-rs ADR 0038): it holds no model key either, and names no pull secret.
fn holds_no_secret(spec: &Value) -> Result<()> {
    let carries = |volume: &&Value| {
        ["secret", "projected", "configMap", "hostPath"]
            .iter()
            .any(|kind| volume.get(kind).is_some())
    };
    if let Some(volume) = list(&spec["volumes"]).find(carries) {
        bail!("it has the volume {volume}");
    }
    for container in list(&spec["containers"]) {
        if let Some(variable) = list(&container["env"]).find(|v| v.get("value").is_none()) {
            bail!("a variable has no plain value: {variable}");
        }
        ensure!(
            list(&container["envFrom"]).next().is_none(),
            "it has variables from {}",
            container["envFrom"]
        );
    }
    ensure!(
        spec.get("imagePullSecrets").is_none(),
        "it names a pull secret"
    );
    Ok(())
}

/// What a pod mounts of the coder's work volume, sorted: `rw <path> <- <subPath>`.
pub fn work_mounts(pod: &Value) -> Vec<String> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let mut mounts: Vec<_> = list(&pod["spec"]["containers"][0]["volumeMounts"])
        .filter(|mount| mount["name"] == "work")
        .map(|mount| {
            let mode = if mount["readOnly"] == true {
                "ro"
            } else {
                "rw"
            };
            format!(
                "{mode} {} <- {}",
                text(&mount["mountPath"]),
                text(&mount["subPath"])
            )
        })
        .collect();
    mounts.sort_unstable();
    mounts
}

/// The lines `key=value` that the scripted model's command prints.
pub struct Probe(pub String);

impl Probe {
    fn find(&self, key: &str) -> Option<&str> {
        self.0
            .lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
            .map(str::trim_end)
    }

    pub fn get(&self, key: &str) -> &str {
        self.find(key).unwrap_or_default()
    }

    pub fn is(&self, key: &str, want: &str) -> Result<()> {
        ensure!(
            self.get(key) == want,
            "the command says {key}={}, and not {want}",
            self.get(key)
        );
        Ok(())
    }

    /// The run ended with the model's answer, and that holds every line which the command wrote in the pod.
    pub fn is_in(&self, run: &str, answer: &str) -> Result<()> {
        let output = output_of(run, answer)?;
        let output: Vec<_> = output.lines().map(str::trim_end).collect();
        let missing = self
            .0
            .lines()
            .find(|line| !output.contains(&line.trim_end()));
        ensure!(
            missing.is_none(),
            "the answer of the run {run} lacks a line that its command wrote: {missing:?}"
        );
        Ok(())
    }
}

/// The output of the command, in the model's answer.
pub fn output_of<'t>(run: &str, answer: &'t str) -> Result<&'t str> {
    let (first, rest) = answer.split_once('\n').unwrap_or((answer, ""));
    let output = rest
        .split_once("--- output ---\n")
        .map(|(_, output)| output);
    output
        .filter(|output| first == format!("RUNPODS-PROBE {run}") && !output.trim().is_empty())
        .with_context(|| {
            format!(
                "the answer of the run {run} is not the model's, with an output: {}",
                head(answer, 500)
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pod() -> Value {
        let (key, value) = NODE_TYPE;
        let image = format!("x:1@sha256:{}", "a".repeat(64));
        let env: Vec<_> = want_proxy()
            .into_iter()
            .map(|(name, value)| json!({"name": name, "value": value}))
            .collect();
        json!({
            "metadata": {
                "labels": {"app.kubernetes.io/managed-by": "adam-agent", "app.kubernetes.io/instance": CODER, RUN_LABEL: "1"},
                "annotations": {"adam.vymalo.com/run-id": "t"},
            },
            "spec": {
                "priorityClassName": CLASS, "automountServiceAccountToken": false,
                "affinity": {"nodeAffinity": {"requiredDuringSchedulingIgnoredDuringExecution": {"nodeSelectorTerms": [
                    {"matchExpressions": [{"key": key, "operator": "In", "values": [value]}]},
                ]}}},
                "securityContext": {"runAsUser": 10001, "runAsNonRoot": true},
                "initContainers": [{"name": "tools", "image": "y"}],
                "containers": [{"name": "run", "image": image, "resources": {"limits": {"cpu": "2"}}, "env": env}],
            },
            "status": {"phase": "Running", "containerStatuses": [{"ready": true, "imageID": image}]},
        })
    }

    #[test]
    fn a_pod_that_is_not_the_templates_is_found() {
        let template = pod();
        assert!(of_the_template(&pod(), &template, "t").is_ok());
        assert!(of_the_template(&pod(), &template, "other").is_err());
        for (at, value) in [
            ("/status/phase", json!("Pending")),
            ("/spec/priorityClassName", json!("other")),
            ("/spec/automountServiceAccountToken", json!(true)),
            ("/spec/containers/0/image", json!("x:1")),
            ("/spec/containers/0/resources", json!({})),
            ("/spec/containers/0/env/0/value", json!("http://other")),
            ("/spec/initContainers/0/name", json!("other")),
            ("/spec/securityContext/runAsUser", json!(0)),
            ("/spec/affinity", json!({})),
            ("/status/containerStatuses/0/imageID", json!("x")),
        ] {
            let mut other = pod();
            *other.pointer_mut(at).unwrap() = value;
            assert!(of_the_template(&other, &template, "t").is_err(), "{at}");
        }
    }

    #[test]
    fn a_second_term_that_pins_nothing_is_an_alternative() {
        let mut spec = pod()["spec"].take();
        assert!(is_pinned(&spec));
        let terms = "/affinity/nodeAffinity/requiredDuringSchedulingIgnoredDuringExecution/nodeSelectorTerms";
        let terms = spec.pointer_mut(terms).unwrap().as_array_mut().unwrap();
        terms.push(json!({"matchFields": []}));
        assert!(!is_pinned(&spec));
    }

    #[test]
    fn a_secret_of_any_kind_in_a_pod_is_found() {
        assert!(holds_no_secret(&pod()["spec"]).is_ok());
        for (key, value) in [
            ("volumes", json!([{"name": "v", "secret": {}}])),
            ("volumes", json!([{"name": "v", "projected": {}}])),
            ("imagePullSecrets", json!([])),
            (
                "containers",
                json!([{"env": [{"name": "K", "valueFrom": {}}]}]),
            ),
            ("containers", json!([{"envFrom": [{}]}])),
        ] {
            let mut spec = pod()["spec"].take();
            spec[key] = value.clone();
            assert!(holds_no_secret(&spec).is_err(), "{key}: {value}");
        }
    }

    #[test]
    fn the_answer_holds_what_the_command_wrote() {
        let probe = Probe("host=a \nwork=x y \n".into());
        assert_eq!(probe.get("work"), "x y");
        assert!(probe.is("host", "a").is_ok() && probe.is("host", "b").is_err());
        let answer = "RUNPODS-PROBE a\nexit 0\n--- output ---\nhost=a\nwork=x y\nreleased=a";
        assert!(probe.is_in("a", answer).is_ok());
        assert!(probe.is_in("b", answer).is_err());
        assert!(
            probe
                .is_in("a", "RUNPODS-PROBE a\n--- output ---\nhost=a")
                .is_err()
        );
        assert!(
            probe
                .is_in("a", "RUNPODS-PROBE a\nhost=a\nwork=x y")
                .is_err()
        );
    }

    #[test]
    fn the_mounts_of_the_work_volume_say_how() {
        let pod = json!({"spec": {"containers": [{"volumeMounts": [
            {"name": "work", "mountPath": "/w/b", "subPath": "b", "readOnly": true},
            {"name": "work", "mountPath": "/w/a", "subPath": "a"},
            {"name": "tmp", "mountPath": "/tmp"},
        ]}]}});
        assert_eq!(work_mounts(&pod), ["ro /w/b <- b", "rw /w/a <- a"]);
    }
}
