//! The limits canary (P-040, G2): does a pod under the sandboxed runtime class still have its memory limit enforced?
//!
//! Run it on the cluster you mean to name a class on, BEFORE you set `runPods.runtimeClassName`. It makes two pods, as you, each with
//! `limits.memory: 64Mi` and a program that tries to hold 256 MiB:
//!
//! - the control has no runtime class (the node's own runtime). It must be killed, reason OOMKilled. If it is not, this cluster cannot
//!   show a limit being enforced, and the answer for the class means nothing: exit 2.
//! - the sandbox has the class you pass. It must be killed the same way. If it completes, the class does not enforce limits on this
//!   node (the case of a runsc that needs `ignore-cgroups`): the quota and the template's limits do not protect the node from a run
//!   pod, so you do not name the class. Any other end (a pull error, a handler that fails, an eviction) means that the class could not
//!   be checked. Both exit 1.
//!
//! The pods are deleted at the end.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use super::{Cleanup, find, kubectl, undo};
use crate::util::refuse;

/// The one gvisor-k3d.sh pins, by tag and digest.
const IMAGE: &str = "mirror.gcr.io/library/alpine:3.23@sha256:469c9ea410b9215eaee7976ba6c0639039b444be8e5d638f7abbada189971eb2";
const HOLD: &str = r#"x=$(head -c 268435456 /dev/zero | tr "\0" a); echo "held ${#x} bytes""#;
const WAIT: Duration = Duration::from_secs(180);

/// A pod that tries to hold 256 MiB under a 64Mi limit.
fn pod(name: &str, class: Option<&str>) -> Value {
    let resources = json!({"memory": "64Mi", "cpu": "100m"});
    let mut pod = json!({
        "apiVersion": "v1",
        "kind": "Pod",
        "metadata": {"name": name},
        "spec": {
            "restartPolicy": "Never",
            "containers": [{
                "name": "canary",
                "image": IMAGE,
                "command": ["sh", "-c", HOLD],
                "resources": {"requests": resources, "limits": resources},
            }],
        },
    });
    if let Some(class) = class {
        pod["spec"]["runtimeClassName"] = json!(class);
    }
    pod
}

/// How a pod ended.
#[derive(Debug, PartialEq)]
struct End {
    phase: String,
    reason: Option<String>,
}

impl End {
    /// Nothing while the pod is not at its end.
    fn of(pod: &Value) -> Option<Self> {
        let phase = pod["status"]["phase"].as_str()?;
        if !["Succeeded", "Failed"].contains(&phase) {
            return None;
        }
        let state = &pod["status"]["containerStatuses"][0]["state"];
        Some(Self {
            phase: phase.into(),
            reason: state["terminated"]["reason"].as_str().map(String::from),
        })
    }

    fn killed(&self) -> bool {
        self.reason.as_deref() == Some("OOMKilled")
    }
}

/// Makes the pod and waits for its end; nothing when it has none in time.
fn ends(namespace: &str, name: &str, class: Option<&str>) -> Result<Option<End>> {
    let (code, _, err) = kubectl(&["-n", namespace, "create", "-f", "-"])
        .feed(pod(name, class).to_string().as_bytes())?;
    if code != 0 {
        bail!("the pod {name} could not be made: {}", err.trim());
    }
    let deadline = Instant::now() + WAIT;
    loop {
        // A look that failed is taken again.
        let seen = find(&["-n", namespace, "pod", name]).unwrap_or_default();
        let end = seen.and_then(|pod| End::of(&pod));
        if let Some(end) = end {
            let reason = end.reason.as_deref().unwrap_or("none");
            println!("{name}: reason={reason} phase={}", end.phase);
            return Ok(Some(end));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

pub fn run(namespace: &str, class: &str) -> Result<()> {
    if find(&["runtimeclass", class])?.is_none() {
        refuse!("there is no RuntimeClass named {class}");
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("read the clock")?
        .as_secs();
    let control = format!("limits-canary-control-{now}");
    let sandbox = format!("limits-canary-sandbox-{now}");
    let _cleanup = Cleanup::new({
        let pods = kubectl(&[
            "-n",
            namespace,
            "delete",
            "pod",
            &control,
            &sandbox,
            "--ignore-not-found",
            "--wait=false",
        ]);
        move || undo(&pods)
    })?;

    match ends(namespace, &control, None)? {
        None => refuse!("the control pod did not finish in 180 s (image pull, or no node)"),
        Some(end) if !end.killed() => refuse!(
            "the control pod was not OOMKilled, so this cluster cannot show a limit being enforced: the answer for {class} means nothing"
        ),
        Some(_) => {}
    }
    match ends(namespace, &sandbox, Some(class))? {
        None => bail!(
            "the pod under {class} did not finish in 180 s: the class could not be checked (it may not start here)"
        ),
        Some(end) if end.killed() => {
            println!("ok   memory limits are enforced under {class} on this node");
            Ok(())
        }
        Some(end) if end.phase == "Succeeded" => bail!(
            "a pod under {class} held 256 MiB against a 64Mi limit and completed: limits are not enforced here, so do not name this class"
        ),
        Some(_) => bail!(
            "the pod under {class} ended for another reason than the limit (see the reason above): the class could not be checked"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_sandbox_names_a_class() {
        assert!(pod("a", None)["spec"].get("runtimeClassName").is_none());
        assert_eq!(
            pod("a", Some("gvisor"))["spec"]["runtimeClassName"],
            "gvisor"
        );
    }

    #[test]
    fn a_pod_has_an_end_once_its_phase_is_final() {
        let status = |phase: &str, state: Value| json!({"status": {"phase": phase, "containerStatuses": [{"state": state}]}});
        assert_eq!(End::of(&status("Running", json!({}))), None);
        let killed = End::of(&status(
            "Failed",
            json!({"terminated": {"reason": "OOMKilled"}}),
        ));
        assert!(killed.is_some_and(|end| end.killed()));
        // An evicted pod has no status of its container.
        let evicted = End::of(&json!({"status": {"phase": "Failed"}}));
        assert!(evicted.is_some_and(|end| !end.killed() && end.reason.is_none()));
    }
}
