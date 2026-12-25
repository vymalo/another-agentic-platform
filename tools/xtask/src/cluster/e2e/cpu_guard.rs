//! The kind end-to-end of the CPU guard of run pods (plat Q179, S7): the half of the guard that this repository owns, against a real
//! metrics-server and the real RBAC of a real API server. The operator's chart is installed with run pods on, first with the guard OFF and
//! then with it ON. The account of a coder is made here, bound to the Role of run pods as the operator binds it for an agent. With the guard
//! on, that Role has one more rule, and the account reads the metrics of a pod that burns its CPU limit and of one that sleeps.
//!
//! What it does NOT prove: that the coder FLAGS or STOPS a run. That needs the real coder (3 GB) and a run that holds a pod with no tool in
//! use for 180 s at least.
//!
//! - cpuguard-coder-e2e (plat Q213) shows the flag.
//! - The tests of adam-rs show the stop and the log fields (`crates/adam-env-kubernetes/src/sweep.rs` at the pinned revision).
//! - The parity test (`coder-run-pods-cpuguard`) holds the variables that the coder reads.
//!
//! It needs kubectl, helm, curl and sha256sum, and a kind cluster that has the operator image (`OPERATOR_IMAGE_*`, by default
//! `operator:smoke`) and the stand-in (`aap-stub:ci`, the image of the pods). The cluster pulls metrics-server from registry.k8s.io, unless
//! it has a metrics API.

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use super::{
    POLL, RELEASE, Run, checked, head, metrics_server, ok, secs, step, throwaway_cluster, until,
};
use crate::cluster::kubectl;

const NAMESPACE: &str = "aap-e2e-cpuguard";
const VALUES: &str = "cpuguard.values.yaml";
/// The account of a coder, as the operator makes one for an agent with run pods.
const CODER: &str = "e2e-coder";
/// highFraction of cpuguard.values.yaml.
const HIGH: f64 = 0.8;
const BURN: &str = "e2e-burn";
const IDLE: &str = "e2e-idle";

pub fn run() -> Result<()> {
    step("0. the cluster");
    let context = throwaway_cluster(&["kubectl", "helm", "curl", "sha256sum"])?;
    let version: Value =
        serde_json::from_str(&checked(&kubectl(&["version", "-o", "json"]), None)?)?;
    let minor = version["serverVersion"]["minor"]
        .as_str()
        .and_then(|minor| minor.trim_end_matches('+').parse::<u32>().ok())
        .context("cannot read the cluster's Kubernetes version")?;
    ensure!(
        minor >= 37,
        "the cluster is Kubernetes 1.{minor}: the platform's floor is 1.37 (AD-067)"
    );
    ok(format!(
        "kubectl's context is {context}, Kubernetes 1.{minor}; everything lives in {NAMESPACE}"
    ));
    let run = Run::new("cpuguard-e2e", NAMESPACE)?;
    run.go(|| {
        let off = guard_off(&run)?;
        step("2. metrics-server");
        metrics_server::ensure_installed(&run)?;
        guard_on(&run, &off)?;
        burner_and_sleeper(&run)
    })?;
    println!(
        "\nThe guard reads what this test read. cpuguard-coder-e2e shows that the coder flags a run; the tests of adam-rs show the stop."
    );
    Ok(())
}

/// The rules of the Role of run pods.
fn rules(run: &Run) -> Result<Vec<Value>> {
    let role = run.home().read(&format!("role/{RELEASE}-run-pods"))?;
    role["rules"]
        .as_array()
        .cloned()
        .context("the Role of run pods has no rules")
}

fn reads_metrics(rule: &Value) -> bool {
    rule["apiGroups"]
        .as_array()
        .is_some_and(|groups| groups.iter().any(|group| group == "metrics.k8s.io"))
}

/// Installs the chart with the guard off, and gives the rules of the Role.
fn guard_off(run: &Run) -> Result<Vec<Value>> {
    step("1. the operator with run pods and the guard OFF");
    run.ensure_namespace(NAMESPACE)?;
    run.crds(&[
        "agentconfigs",
        "agentservices",
        "modelendpoints",
        "toolproviders",
    ])?;
    run.install(VALUES, &["--set", "runPods.cpuGuard.enabled=false"])?;
    let off = rules(run)?;
    ensure!(
        !off.iter().any(reads_metrics),
        "the Role of run pods names metrics.k8s.io with the guard off"
    );
    let file = run.operator_file()?;
    ensure!(
        file.lines().any(|line| line == "runPods:"),
        "the operator's file does not name run pods"
    );
    ensure!(
        !file.contains("cpuGuard"),
        "the operator's file names the CPU guard with the guard off"
    );
    let place = run.home();
    place.apply(json!({
        "apiVersion": "v1", "kind": "ServiceAccount", "metadata": {"name": CODER},
    }))?;
    place.apply(json!({
        "apiVersion": "rbac.authorization.k8s.io/v1", "kind": "RoleBinding", "metadata": {"name": CODER},
        "roleRef": {
            "apiGroup": "rbac.authorization.k8s.io", "kind": "Role", "name": format!("{RELEASE}-run-pods"),
        },
        "subjects": [{"kind": "ServiceAccount", "name": CODER, "namespace": NAMESPACE}],
    }))?;
    // The yes is the control of the no.
    until(secs(30), POLL, "the binding to hold", || {
        run.account_may(CODER, &[(&["get", "pods"], true)])
    })?;
    run.account_may(CODER, &[(&["list", "pods.metrics.k8s.io"], false)])?;
    ok(
        "guard off: the Role has no metrics.k8s.io rule, the operator's file has no cpuGuard, and the coder's account may get pods and not list their metrics",
    );
    Ok(off)
}

/// The Role with the guard on is the Role with it off, and one rule that reads the metrics of pods.
fn one_rule_more(on: &[Value], off: &[Value]) -> bool {
    let (metrics, rest): (Vec<_>, Vec<_>) = on.iter().partition(|rule| reads_metrics(rule));
    let [rule] = metrics[..] else {
        return false;
    };
    let mut verbs: Vec<_> = rule["verbs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    verbs.sort_unstable();
    rule["apiGroups"] == json!(["metrics.k8s.io"])
        && rule["resources"] == json!(["pods"])
        && verbs == ["get", "list"]
        && rest.into_iter().eq(off)
}

fn guard_on(run: &Run, off: &[Value]) -> Result<()> {
    step("3. the same chart with the guard ON");
    run.install(VALUES, &[])?;
    let on = rules(run)?;
    ensure!(
        one_rule_more(&on, off),
        "the Role is not the Role with the guard off and one read-only rule on pods of metrics.k8s.io: {}",
        json!(on)
    );
    let file = run.operator_file()?;
    for number in [
        "action: flag",
        "highFraction: 0.8",
        "quietSecs: 60",
        "sampleSecs: 10",
        "source: metrics-api",
        "sustainedSecs: 120",
        "warmupSecs: 0",
        "warnSecs: 0",
    ] {
        ensure!(
            file.contains(number),
            "the operator's file does not hold '{number}' for the guard"
        );
    }
    until(secs(30), POLL, "the account to list pod metrics", || {
        run.account_may(CODER, &[(&["list", "pods.metrics.k8s.io"], true)])
    })?;
    run.account_may(
        CODER,
        &[
            (&["get", "pods.metrics.k8s.io"], true),
            (&["create", "pods.metrics.k8s.io"], false),
            (&["delete", "pods.metrics.k8s.io"], false),
            (&["list", "nodes.metrics.k8s.io"], false),
        ],
    )?;
    let (code, _, err) = metrics(run, "kube-system", "").capture()?;
    ensure!(code != 0, "the account read the pod metrics of kube-system");
    ensure!(
        err.to_lowercase().contains("forbidden"),
        "the read of kube-system's metrics failed, but not as forbidden: {}",
        head(&err, 300)
    );
    ok(
        "guard on: the Role gains exactly one rule (get and list pods of metrics.k8s.io) and the operator's file holds the numbers; the account reads pod metrics here, writes none, and reads neither those of nodes nor those of another namespace",
    );
    Ok(())
}

/// Asks the metrics API as the coder's account, from outside the pods, as the guard does.
fn metrics(run: &Run, namespace: &str, pod: &str) -> crate::util::Cmd {
    let path = format!("/apis/metrics.k8s.io/v1beta1/namespaces/{namespace}/pods/{pod}");
    let account = format!("--as=system:serviceaccount:{}:{CODER}", run.namespace);
    kubectl(&[&account, "get", "--raw", path.trim_end_matches('/')])
}

/// A CPU quantity of the metrics API, in cores.
fn cores(quantity: &str) -> Option<f64> {
    let (number, unit) = match quantity.char_indices().last()? {
        (at, 'n') => (&quantity[..at], 1e-9),
        (at, 'u') => (&quantity[..at], 1e-6),
        (at, 'm') => (&quantity[..at], 1e-3),
        _ => (quantity, 1.0),
    };
    Some(number.parse::<f64>().ok()? * unit)
}

/// The CPU that a run pod uses over its limit, which is the guard's own ratio. An error when there is no sample yet.
fn fraction(run: &Run, name: &str) -> Result<f64> {
    let pod = run.home().read(&format!("pod/{name}"))?;
    let limit = &pod["spec"]["containers"][0]["resources"]["limits"]["cpu"];
    let limit = limit.as_str().and_then(cores).filter(|limit| *limit > 0.0);
    let sample = checked(&metrics(run, run.namespace, name), None)?;
    let sample: Value = serde_json::from_str(&sample)?;
    let used: Option<Vec<_>> = sample["containers"]
        .as_array()
        .filter(|containers| !containers.is_empty())
        .context("the sample has no container")?
        .iter()
        .map(|container| cores(container["usage"]["cpu"].as_str()?))
        .collect();
    let used = used.with_context(|| format!("the sample names no CPU: {sample}"))?;
    Ok(used.iter().sum::<f64>() / limit.context("the pod has no CPU limit")?)
}

/// Waits until the metrics API says that one pod burns its budget and the other is far below it. Gives both fractions.
pub(super) fn over_and_under(run: &Run, burning: &str, idle: &str) -> Result<(f64, f64)> {
    // The metrics API samples every 15 s, and the first sample of a new pod can take a minute.
    let what = "the burning pod to reach its budget";
    let burn = until(secs(240), POLL, what, || {
        let burn = fraction(run, burning)?;
        ensure!(
            burn >= HIGH,
            "it is at {burn:.2} of its limit, under {HIGH}"
        );
        Ok(burn)
    })?;
    let idle = until(secs(60), POLL, "a sample of the other pod", || {
        fraction(run, idle)
    })?;
    ensure!(
        idle < HIGH / 2.0,
        "the other pod reads {idle:.2} of its limit: not far below {HIGH}, so the burner proves nothing"
    );
    Ok((burn, idle))
}

fn burner_and_sleeper(run: &Run) -> Result<()> {
    step("4. a pod over its CPU budget, and one under it, read as the coder reads them");
    let place = run.home();
    for (name, command) in [(BURN, "while :; do :; done"), (IDLE, "sleep 3600")] {
        // The labels, the limit and the security context of a run pod. The cluster's administrator makes it, so the chart's admission policy,
        // which judges the pods that an agent's account makes, does not select it.
        place.apply(json!({
            "apiVersion": "v1", "kind": "Pod",
            "metadata": {"name": name, "labels": {
                "app.kubernetes.io/managed-by": "adam-agent",
                "app.kubernetes.io/component": "run",
                "app.kubernetes.io/instance": "e2e-cpuguard",
                "adam.vymalo.com/run": "0123456789ab",
            }},
            "spec": {
                "restartPolicy": "Never",
                "automountServiceAccountToken": false,
                "terminationGracePeriodSeconds": 1,
                "securityContext": {"runAsNonRoot": true, "runAsUser": 10001},
                "containers": [{
                    "name": "run",
                    "image": "aap-stub:ci",
                    "imagePullPolicy": "IfNotPresent",
                    "command": ["sh", "-c", command],
                    "resources": {
                        "requests": {"cpu": "100m", "memory": "16Mi"},
                        "limits": {"cpu": "200m", "memory": "64Mi"},
                    },
                    "securityContext": {
                        "allowPrivilegeEscalation": false, "privileged": false, "readOnlyRootFilesystem": true,
                        "runAsNonRoot": true, "runAsUser": 10001,
                    },
                }],
            },
        }))?;
    }
    let pods = [BURN, IDLE].map(|name| format!("pod/{name}"));
    place.kubectl(&[
        "wait",
        &pods[0],
        &pods[1],
        "--for=condition=Ready",
        "--timeout=120s",
    ])?;
    ok("both pods are Ready (CPU limit 200m, request 100m)");
    let (burn, idle) = over_and_under(run, BURN, IDLE)?;
    ok(format!(
        "read as the coder's account, the burning pod is at {burn:.2} of its CPU limit (at least {HIGH}) and the sleeping one at {idle:.2}"
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quantity_is_in_cores() {
        for (quantity, want) in [
            ("200m", 0.2),
            ("5000n", 5e-6),
            ("7u", 7e-6),
            ("2", 2.0),
            ("0", 0.0),
        ] {
            assert!(
                (cores(quantity).unwrap() - want).abs() < 1e-12,
                "{quantity}"
            );
        }
        assert_eq!(cores("x"), None);
        assert_eq!(cores(""), None);
    }

    #[test]
    fn only_one_read_only_rule_may_be_new() {
        let pods = json!({"apiGroups": [""], "resources": ["pods"], "verbs": ["get"]});
        let rule = |groups: Value, resources: Value, verbs: Value| json!({"apiGroups": groups, "resources": resources, "verbs": verbs});
        let good = rule(
            json!(["metrics.k8s.io"]),
            json!(["pods"]),
            json!(["list", "get"]),
        );
        let off = [pods.clone()];
        assert!(one_rule_more(&[pods.clone(), good.clone()], &off));
        assert!(!one_rule_more(&off, &off));
        assert!(!one_rule_more(std::slice::from_ref(&good), &off));
        assert!(!one_rule_more(&[pods.clone(), good.clone(), good], &off));
        for bad in [
            rule(
                json!(["metrics.k8s.io", ""]),
                json!(["pods"]),
                json!(["get", "list"]),
            ),
            rule(
                json!(["metrics.k8s.io"]),
                json!(["pods", "nodes"]),
                json!(["get", "list"]),
            ),
            rule(
                json!(["metrics.k8s.io"]),
                json!(["pods"]),
                json!(["get", "list", "watch"]),
            ),
        ] {
            assert!(!one_rule_more(&[pods.clone(), bad.clone()], &off), "{bad}");
        }
    }
}
