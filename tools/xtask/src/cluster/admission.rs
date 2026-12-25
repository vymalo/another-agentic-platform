//! What the admission policy of run pods (deploy/operator/templates/run-pods-admission.yaml) lets an agent's account make, asked of a
//! real API server: the pod the operator's own template makes is admitted, and each pod that breaks a rule of the guard is refused with
//! that rule's message.
//!
//! It reads from the cluster what the operator made for the service: the template (the ConfigMap `<service>-run-pod`) and the
//! parameters of the guard (`<service>-run-pods-policy`). It builds the pod the coder would build from the template, and creates it AS
//! THE SERVICE'S ACCOUNT with `--dry-run=server`: the request goes through authentication, authorization and admission and nothing is
//! stored, so nothing is left behind and no pod needs a node. Each case changes that pod to break one rule. It needs a user who may
//! impersonate (an administrator), Kubernetes 1.37 or later (the chart's floor, AD-067), the operator's chart with `runPods.enabled`,
//! and the service with `coder.runPods`.
//!
//! What it does NOT prove: that a kubelet starts the pod, the quota's accounting (a dry run is counted by no controller), the
//! NetworkPolicy's enforcement, or what the coder's own checks refuse before a request is made.

mod cases;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use super::{Cleanup, find, kubectl, undo};
use cases::{Case, Want};

/// What the guard is told of the agent.
struct Params {
    account: String,
    managed_by: String,
    run_label: String,
    /// The work volume's first, then the package cache's when the agent has one.
    claims: Vec<String>,
    priority_class: String,
    runtime_class: Option<String>,
    /// The label key of the admitted node types, and their values.
    node_types: Option<(String, Vec<String>)>,
    /// Whether the policy has a rule on node types: it does exactly when the chart names some.
    node_rule: bool,
    /// The image prefixes the run container may use, from the coder's own environment.
    prefixes: Vec<String>,
}

fn lines(text: &str) -> Vec<String> {
    text.lines()
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect()
}

impl Params {
    fn read(data: &Value) -> Result<Self> {
        let value = |key: &str| data[key].as_str().filter(|v| !v.is_empty());
        let required = |key: &str| {
            value(key)
                .map(String::from)
                .with_context(|| format!("the parameters of the guard have no {key}: {data}"))
        };
        required("claim")?;
        Ok(Self {
            account: required("serviceAccount")?,
            managed_by: required("managedBy")?,
            run_label: required("runLabel")?,
            claims: lines(&required("claims")?),
            priority_class: required("priorityClass")?,
            runtime_class: value("runtimeClassName").map(String::from),
            node_types: value("nodeTypeKey")
                .map(|key| (key.into(), lines(value("nodeTypeAdmitted").unwrap_or("")))),
            node_rule: false,
            prefixes: Vec::new(),
        })
    }
}

/// The pod the coder builds from the template: the name, the namespace, the labels and the annotations it fills in, and the subPath it
/// gives every mount of the work volume (adam-rs#967: the policy requires one, so each case breaks its own rule alone).
fn build(template: &str, namespace: &str, service: &str, params: &Params) -> Result<Value> {
    let mut pod: Value =
        serde_json::from_str(template).context("the template is not a Pod in JSON")?;
    let metadata = &mut pod["metadata"];
    metadata["name"] = json!("rp-admission-probe");
    metadata["namespace"] = json!(namespace);
    metadata["labels"]["app.kubernetes.io/managed-by"] = json!(params.managed_by);
    metadata["labels"]["app.kubernetes.io/instance"] = json!(service);
    metadata["labels"][&params.run_label] = json!("0123456789ab");
    metadata["annotations"]["adam.vymalo.com/run-id"] = json!("probe");
    metadata["annotations"]["adam.vymalo.com/worker"] = json!(format!("{service}-0"));
    let containers = pod["spec"]["containers"]
        .as_array_mut()
        .context("the template has no containers")?;
    for mount in containers
        .iter_mut()
        .filter_map(|c| c["volumeMounts"].as_array_mut())
        .flatten()
        .filter(|mount| mount["name"] == "work")
    {
        mount["subPath"] = json!("probe");
    }
    Ok(pod)
}

/// Whether the policy in the cluster has the rule on node types.
fn has_node_rule() -> Result<bool> {
    let policies =
        find(&["validatingadmissionpolicy"])?.context("the admission policies cannot be read")?;
    let rule = "a run pod is pinned to the node types";
    Ok(policies["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|policy| policy["spec"]["validations"].as_array())
        .flatten()
        .filter_map(|validation| validation["messageExpression"].as_str())
        .any(|message| message.contains(rule)))
}

/// `RUN_POD_REPOSITORY_IMAGES` of the coder, which the operator writes from the chart value the policy reads (adam-rs ADR 0052).
fn prefixes(workloads: &Value, service: &str) -> Vec<String> {
    let entries = |value: &Value| value.as_array().cloned().unwrap_or_default();
    entries(&workloads["items"])
        .iter()
        .filter(|workload| workload["metadata"]["name"] == service)
        .flat_map(|workload| entries(&workload["spec"]["template"]["spec"]["containers"]))
        .filter(|container| container["name"] == "agent")
        .flat_map(|container| entries(&container["env"]))
        .find(|variable| variable["name"] == "RUN_POD_REPOSITORY_IMAGES")
        .and_then(|variable| variable["value"].as_str().map(String::from))
        .map(|value| {
            value
                .split(',')
                .filter(|p| !p.is_empty())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

/// Both cases of the runtime class name one that must exist: the API server's own admission answers `RuntimeClass "runc" not found`
/// before the policy is asked when the cluster has no such object (k3s and kind make none). A RuntimeClass with a handler nothing runs
/// is admitted, and a dry run never starts it. It is cluster-scoped: it is made only when absent, and removed only when made here.
fn ensure_runc() -> Result<Option<Cleanup<impl Fn()>>> {
    if find(&["runtimeclass", "runc"])?.is_some() {
        return Ok(None);
    }
    let cleanup = Cleanup::new(|| {
        undo(&kubectl(&[
            "delete",
            "runtimeclass",
            "runc",
            "--ignore-not-found",
        ]));
    })?;
    let class = json!({
        "apiVersion": "node.k8s.io/v1",
        "kind": "RuntimeClass",
        "metadata": {"name": "runc"},
        "handler": "runc",
    });
    let (code, _, err) = kubectl(&["create", "-f", "-"]).feed(class.to_string().as_bytes())?;
    if code != 0 {
        bail!("the RuntimeClass runc could not be made: {}", err.trim());
    }
    Ok(Some(cleanup))
}

/// A dry run of the pod's creation, as an account or as the caller: what the API server says when it refuses.
fn create(pod: &Value, account: Option<&str>) -> Result<Result<(), String>> {
    let mut command = kubectl(&["--dry-run=server", "create", "-f", "-"]);
    if let Some(account) = account {
        command = command.arg(format!("--as={account}"));
    }
    let (code, _, err) = command.feed(pod.to_string().as_bytes())?;
    Ok(if code == 0 {
        Ok(())
    } else {
        Err(err.trim().to_string())
    })
}

/// Why the case does not hold, or nothing.
fn judge(want: &Want, answer: Result<(), String>) -> Option<String> {
    match (want, answer) {
        (Want::Allowed, Ok(())) => None,
        (Want::Allowed, Err(says)) => Some(format!("expected allowed, the cluster denied: {says}")),
        (Want::Denied(_), Ok(())) => Some("expected denied, the cluster allowed".into()),
        (Want::Denied(rules), Err(says)) => (!rules.iter().any(|rule| says.contains(rule)))
            .then(|| format!("refused, but not with {rules:?}: {says}")),
    }
}

pub fn run(namespace: &str, service: &str) -> Result<()> {
    let data = |name: String| -> Result<Option<Value>> {
        Ok(find(&["-n", namespace, "configmap", &name])?.map(|map| map["data"].clone()))
    };
    let template = data(format!("{service}-run-pod"))?
        .and_then(|data| data["pod.yaml"].as_str().map(String::from))
        .with_context(|| {
            format!("the template ConfigMap {service}-run-pod is not there in {namespace}: has the service run pods on?")
        })?;
    let guard = data(format!("{service}-run-pods-policy"))?.with_context(|| {
        format!(
            "the parameters of the guard ({service}-run-pods-policy) are not there in {namespace}"
        )
    })?;
    let mut params = Params::read(&guard)?;
    params.node_rule = has_node_rule()?;
    if let Some(workloads) = find(&["-n", namespace, "statefulset,deployment"])? {
        params.prefixes = prefixes(&workloads, service);
    }
    let pod = build(&template, namespace, service, &params)?;
    let _runc = ensure_runc()?;

    let mut failed = 0;
    let mut say = |name: &str, holds: &str, failure: Option<String>| match failure {
        None => println!("ok   {name}{holds}"),
        Some(why) => {
            failed += 1;
            println!("FAIL {name}: {why}");
        }
    };
    if let (Some((key, _)), false) = (&params.node_types, params.node_rule) {
        say(
            "node types",
            "",
            Some(format!(
                "the parameters name the node type {key} and the policy has no node-type rule: the chart does not name node types, or the policy is an old one"
            )),
        );
    }
    for Case { name, want, change } in cases::all(&params) {
        let mut changed = pod.clone();
        change(&mut changed);
        let holds = match want {
            Want::Allowed => ": allowed",
            Want::Denied(_) => ": denied",
        };
        say(
            &name,
            holds,
            judge(&want, create(&changed, Some(&params.account))?),
        );
    }

    // The guard is for the agent's account, and for it alone: another account is judged by what the cluster judges everybody by. An
    // administrator's pod can still be refused by something else (Pod Security): that is not the guard's.
    let mut host = pod.clone();
    cases::host_path(&mut host);
    let guarded = create(&host, None)?
        .err()
        .filter(|says| says.contains("a run pod"));
    say(
        "another account's pod is not this guard's business",
        "",
        guarded.map(|says| format!("the guard judged an account that is not the agent's: {says}")),
    );

    if failed > 0 {
        bail!(
            "the guard of {namespace}/{service} does not do what its table says: {failed} cases failed"
        );
    }
    println!("\nthe guard of {namespace}/{service}: every case as expected");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guard() -> Value {
        json!({
            "serviceAccount": "system:serviceaccount:n:s", "managedBy": "adam-agent", "runLabel": "adam.vymalo.com/run",
            "claim": "work-s-0", "claims": "work-s-0\ncache-s", "priorityClass": "p",
            "nodeTypeKey": "x/node-type", "nodeTypeAdmitted": "a\nb",
        })
    }

    #[test]
    fn the_parameters_are_read_and_an_incomplete_guard_is_an_error() {
        let params = Params::read(&guard()).unwrap();
        assert_eq!(params.claims, ["work-s-0", "cache-s"]);
        assert_eq!(params.runtime_class, None);
        assert_eq!(
            params.node_types,
            Some(("x/node-type".into(), vec!["a".into(), "b".into()]))
        );
        let mut without = guard();
        without["priorityClass"] = json!("");
        assert!(Params::read(&without).is_err());
    }

    #[test]
    fn the_pod_is_what_the_coder_builds() {
        let params = Params::read(&guard()).unwrap();
        let template = r#"{"metadata": {"labels": {"kept": "1"}}, "spec": {"containers": [{"volumeMounts": [{"name": "work"}, {"name": "tmp"}]}]}}"#;
        let pod = build(template, "n", "s", &params).unwrap();
        assert_eq!(pod["metadata"]["labels"]["kept"], "1");
        assert_eq!(
            pod["metadata"]["labels"]["adam.vymalo.com/run"],
            "0123456789ab"
        );
        let mounts = &pod["spec"]["containers"][0]["volumeMounts"];
        assert_eq!(mounts[0]["subPath"], "probe");
        assert!(mounts[1].get("subPath").is_none());
        assert!(build("kind: Pod", "n", "s", &params).is_err());
    }

    #[test]
    fn a_refusal_counts_only_with_the_words_of_its_rule() {
        let want = Want::Denied(vec!["not root".into(), "no token".into()]);
        assert_eq!(judge(&want, Err("… no token …".into())), None);
        assert!(judge(&want, Err("forbidden".into())).is_some());
        assert!(judge(&want, Ok(())).is_some());
        assert!(judge(&Want::Allowed, Err("x".into())).is_some());
        assert_eq!(judge(&Want::Allowed, Ok(())), None);
    }

    #[test]
    fn the_prefixes_are_the_agents_own() {
        let workloads = json!({"items": [
            {"metadata": {"name": "other"}, "spec": {"template": {"spec": {"containers": [{"name": "agent", "env": [{"name": "RUN_POD_REPOSITORY_IMAGES", "value": "no/"}]}]}}}},
            {"metadata": {"name": "s"}, "spec": {"template": {"spec": {"containers": [{"name": "x"}, {"name": "agent", "env": [{"name": "RUN_POD_REPOSITORY_IMAGES", "value": "ghcr.io/a/,ghcr.io/b:"}]}]}}}},
        ]});
        assert_eq!(prefixes(&workloads, "s"), ["ghcr.io/a/", "ghcr.io/b:"]);
        assert!(prefixes(&workloads, "none").is_empty());
    }
}
