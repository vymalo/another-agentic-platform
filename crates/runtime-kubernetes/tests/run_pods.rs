//! The objects of run pods (slice D15a): what the provider makes of `RuntimeSpec::run_pods`, rule by rule and as a
//! golden, and that they agree with the workloads they belong to. What the coder's chart renders for the same
//! (names, selectors, quota, rules) is `tests/run_pods_parity.rs`; the requests against an API server are
//! `tests/api.rs`'s.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::PathBuf;

use aap_ports::RuntimeId;
use aap_runtime_kubernetes::names::{DIGEST_ANNOTATION, MANAGED_BY_LABEL, MANAGED_BY_VALUE};
use aap_runtime_kubernetes::{Rendered, render};
use common::{resolved, resolved_run_pods, resolved_run_pods_with, set};
use serde_json::{Value, json};

fn rendered(r: &aap_domain::ResolvedAgent) -> Rendered {
    render(&r.id, &r.runtime).unwrap()
}

fn find<'a>(docs: &'a [Value], kind: &str, name: &str) -> &'a Value {
    docs.iter()
        .find(|d| d["kind"] == kind && d["metadata"]["name"] == name)
        .unwrap_or_else(|| panic!("no {kind} {name} in {:?}", kinds(docs)))
}

fn kinds(docs: &[Value]) -> Vec<String> {
    docs.iter()
        .map(|d| format!("{}/{}", d["kind"], d["metadata"]["name"]))
        .collect()
}

fn golden_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.yaml"))
}

fn yaml(r: &Rendered) -> String {
    r.documents()
        .iter()
        .map(|d| serde_yaml::to_string(d).unwrap())
        .collect::<Vec<_>>()
        .join("---\n")
}

/// Regenerate with `AAP_UPDATE_GOLDENS=1 cargo test -p aap-runtime-kubernetes --test run_pods` and read the diff: it is the
/// change of what the operator makes for run pods.
fn assert_golden(name: &str, r: &Rendered) {
    let got = yaml(r);
    let path = golden_path(name);
    if std::env::var("AAP_UPDATE_GOLDENS").as_deref() == Ok("1") {
        std::fs::write(&path, &got).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}; run with AAP_UPDATE_GOLDENS=1", path.display()));
    assert!(
        got == want,
        "{name} differs from {}; run with AAP_UPDATE_GOLDENS=1 and read the diff.\n--- got ---\n{got}",
        path.display()
    );
}

// ---------------------------------------------------------------- the golden and the names

#[test]
fn the_coder_with_run_pods() {
    assert_golden("coder-run-pods", &rendered(&resolved_run_pods(|_, _| {})));
}

#[test]
fn the_template_is_the_file_set_the_provider_removes_by_name() {
    // The provider clears the template when a service stops asking for run pods, and finds it by this name: the file set
    // the domain makes, `<service>-run-pod`.
    let r = resolved_run_pods(|_, _| {});
    let name = aap_runtime_kubernetes::names::run_pod_template(&r.id);
    let docs = rendered(&r).documents();
    let template = find(&docs, "ConfigMap", &name);
    assert!(template["data"]["pod.yaml"].is_string());
}

#[test]
fn the_objects_and_their_order() {
    let docs = rendered(&resolved_run_pods(|_, _| {})).documents();
    assert_eq!(
        kinds(&docs),
        [
            // The template and the file of the extra MCP servers are file sets, in the order of the spec.
            "\"ConfigMap\"/\"coder-mcp\"",
            "\"ConfigMap\"/\"coder-run-pod\"",
            // The guard's parameters and the account exist before the right to make a pod does.
            "\"ConfigMap\"/\"coder-run-pods-policy\"",
            "\"ServiceAccount\"/\"coder\"",
            "\"ResourceQuota\"/\"coder-run-pods\"",
            // The egress proxy is there before the policy that makes it the one way out, and both before the right to make a pod.
            "\"ConfigMap\"/\"coder-egress-allow\"",
            "\"ServiceAccount\"/\"coder-egress\"",
            "\"Deployment\"/\"coder-egress\"",
            "\"Service\"/\"coder-egress\"",
            "\"PodDisruptionBudget\"/\"coder-egress\"",
            "\"NetworkPolicy\"/\"coder-egress\"",
            "\"NetworkPolicy\"/\"coder-run-pods\"",
            "\"RoleBinding\"/\"coder-run-pods\"",
            "\"Service\"/\"coder\"",
            "\"StatefulSet\"/\"coder\"",
            "\"NetworkPolicy\"/\"coder\"",
        ]
    );
}

#[test]
fn without_run_pods_none_of_it_is_made() {
    let docs = rendered(&resolved("coder", |_, _| {})).documents();
    for d in &docs {
        assert!(
            !["ServiceAccount", "ResourceQuota", "RoleBinding"]
                .contains(&d["kind"].as_str().unwrap()),
            "{}",
            d["metadata"]["name"]
        );
    }
    assert!(
        docs.iter()
            .all(|d| d["metadata"]["name"] != "coder-run-pods")
    );
    let sts = find(&docs, "StatefulSet", "coder");
    let pod = &sts["spec"]["template"]["spec"];
    assert_eq!(pod["automountServiceAccountToken"], false);
    assert!(pod.get("serviceAccountName").is_none());
}

#[test]
fn every_object_carries_the_labels_the_digest_and_the_owner_and_the_parameters_the_policys_label() {
    let r = resolved_run_pods(|_, _| {});
    let docs = rendered(&r).documents();
    for name in [
        "coder-run-pods-policy",
        "coder-run-pods",
        "coder",
        "coder-egress",
        "coder-egress-allow",
    ] {
        for d in docs.iter().filter(|d| d["metadata"]["name"] == name) {
            let what = format!("{}/{name}", d["kind"]);
            let labels = &d["metadata"]["labels"];
            assert_eq!(labels[MANAGED_BY_LABEL], MANAGED_BY_VALUE, "{what}");
            assert_eq!(labels["app.kubernetes.io/instance"], "coder", "{what}");
            assert_eq!(
                d["metadata"]["annotations"][DIGEST_ANNOTATION], r.digest,
                "{what}"
            );
            assert_eq!(
                d["metadata"]["namespace"], "another-agentic-system",
                "{what}"
            );
            assert_eq!(
                d["metadata"]["ownerReferences"][0]["kind"], "AgentService",
                "{what}"
            );
        }
    }
    // The label the chart's binding selects the parameters by is on them and on nothing else.
    let labelled: Vec<_> = docs
        .iter()
        .filter(|d| d["metadata"]["labels"]["agents.vymalo.com/run-pods-policy"] == "true")
        .map(|d| d["metadata"]["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(labelled, ["coder-run-pods-policy"]);
}

// ---------------------------------------------------------------- the objects, one by one

#[test]
fn the_account_holds_its_token_in_the_workers_pod_alone() {
    let docs = rendered(&resolved_run_pods(|_, _| {})).documents();
    let account = find(&docs, "ServiceAccount", "coder");
    assert_eq!(
        account["automountServiceAccountToken"], false,
        "the account's own default"
    );
    let pod = &find(&docs, "StatefulSet", "coder")["spec"]["template"]["spec"];
    assert_eq!(pod["serviceAccountName"], "coder");
    // The pod mounts no token by itself: that would put it in every container, the git sandbox's included. It is a projected
    // volume that the coder container alone mounts, where an in-cluster client reads it.
    assert_eq!(pod["automountServiceAccountToken"], false);
    let volume = pod["volumes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == "kube-api-access")
        .expect("the account's credentials are a volume of the pod");
    assert_eq!(volume["projected"]["defaultMode"], 420);
    let sources = volume["projected"]["sources"].as_array().unwrap();
    assert_eq!(
        sources.len(),
        3,
        "the token, the cluster's CA and the namespace"
    );
    assert_eq!(
        sources[0]["serviceAccountToken"],
        json!({"expirationSeconds": 3607, "path": "token"})
    );
    assert_eq!(sources[1]["configMap"]["name"], "kube-root-ca.crt");
    assert_eq!(
        sources[2]["downwardAPI"]["items"][0]["fieldRef"]["fieldPath"],
        "metadata.namespace"
    );
    let holders: Vec<&str> = pod["containers"]
        .as_array()
        .unwrap()
        .iter()
        .chain(pod["initContainers"].as_array().unwrap())
        .filter(|c| {
            c["volumeMounts"]
                .as_array()
                .is_some_and(|m| m.iter().any(|m| m["name"] == "kube-api-access"))
        })
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        holders,
        ["agent"],
        "the coder container alone holds the token"
    );
    let mount = pod["containers"][0]["volumeMounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == "kube-api-access")
        .unwrap();
    assert_eq!(
        (mount["mountPath"].as_str(), mount["readOnly"].as_bool()),
        (
            Some("/var/run/secrets/kubernetes.io/serviceaccount"),
            Some(true)
        )
    );
    let env = pod["containers"][0]["env"].as_array().unwrap();
    let namespace = env
        .iter()
        .find(|e| e["name"] == "RUN_POD_NAMESPACE")
        .unwrap();
    assert_eq!(
        namespace["valueFrom"]["fieldRef"]["fieldPath"],
        "metadata.namespace"
    );

    // A split front has the namespace's default account and no token.
    let split = resolved_run_pods(|s, c| {
        set(s, "/spec/scaling/topology", json!("split"));
        set(s, "/spec/scaling/workers", json!(2));
        set(s, "/spec/scaling/front", json!({"replicas": 1}));
        set(
            c,
            "/spec/harness/adam/coder/workspacePlacement",
            json!("shared"),
        );
        set(
            c,
            "/spec/environment/volumes/0/source/persistent/perReplica",
            json!(false),
        );
    });
    let docs = rendered(&split).documents();
    let front = &find(&docs, "Deployment", "coder-front")["spec"]["template"]["spec"];
    assert_eq!(front["automountServiceAccountToken"], false);
    assert!(front.get("serviceAccountName").is_none());
    let workers = &find(&docs, "StatefulSet", "coder")["spec"]["template"]["spec"];
    assert_eq!(workers["serviceAccountName"], "coder");
    assert_eq!(workers["automountServiceAccountToken"], false);
    assert!(
        front["volumes"].is_null()
            || front["volumes"]
                .as_array()
                .unwrap()
                .iter()
                .all(|v| { v.get("projected").is_none() && v.get("emptyDir").is_none() })
    );
    assert!(
        front.get("initContainers").is_none(),
        "no sandbox for a front"
    );
}

#[test]
fn the_git_sandbox_is_a_native_sidecar_with_no_secret_no_token_and_a_read_only_root() {
    let docs = rendered(&resolved_run_pods(|_, _| {})).documents();
    let pod = &find(&docs, "StatefulSet", "coder")["spec"]["template"]["spec"];
    let inits = pod["initContainers"].as_array().unwrap();
    let names: Vec<&str> = inits.iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        ["git-sandbox", "github-mcp"],
        "the sandbox starts first"
    );
    let sandbox = &inits[0];
    assert_eq!(sandbox["restartPolicy"], "Always", "a native sidecar");
    assert_eq!(
        sandbox["command"],
        json!(["tini", "--", "adam-git-sandbox"])
    );
    assert_eq!(
        sandbox["image"], pod["containers"][0]["image"],
        "the agent's own image"
    );
    assert_eq!(
        sandbox["securityContext"],
        json!({
            "allowPrivilegeEscalation": false,
            "capabilities": {"drop": ["ALL"]},
            "readOnlyRootFilesystem": true,
        })
    );
    // No Secret anywhere in it: no envFrom, no variable from a source, no mount of a volume that carries a credential.
    assert!(sandbox.get("envFrom").is_none());
    assert!(
        sandbox["env"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e.get("valueFrom").is_none() && e["value"].is_string())
    );
    let volumes = pod["volumes"].as_array().unwrap();
    let volume = |name: &str| volumes.iter().find(|v| v["name"] == name).unwrap();
    let mounted: Vec<(&str, &str)> = sandbox["volumeMounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["name"].as_str().unwrap(),
                m["mountPath"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        mounted,
        [
            ("work", "/work"),
            ("git-sandbox", "/run/git-sandbox"),
            ("git-sandbox-tmp", "/tmp"),
        ]
    );
    for (name, _) in &mounted {
        if *name == "work" {
            continue; // a claim: the StatefulSet's claim template, or a shared claim
        }
        let v = volume(name);
        assert!(
            v.get("emptyDir").is_some()
                && v.get("secret").is_none()
                && v.get("projected").is_none()
                && v.get("configMap").is_none(),
            "{name}: {v}"
        );
    }
    assert_eq!(volume("git-sandbox")["emptyDir"], json!({}));
    assert_eq!(
        volume("git-sandbox-tmp")["emptyDir"],
        json!({"medium": "Memory", "sizeLimit": "64Mi"})
    );
    // No process namespace shared with the coder's container: the pod says nothing of it.
    for key in ["shareProcessNamespace", "hostPID", "hostIPC", "hostNetwork"] {
        assert!(pod.get(key).is_none(), "{key}");
    }
    // The coder container talks to it over the socket, and nothing else of the sandbox is its.
    let coder_env = pod["containers"][0]["env"].as_array().unwrap();
    let socket = coder_env
        .iter()
        .find(|e| e["name"] == "GIT_SANDBOX_SOCKET")
        .unwrap();
    assert_eq!(socket["value"], "/run/git-sandbox/git.sock");
    let listen = sandbox["env"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "GIT_SANDBOX_LISTEN")
        .unwrap();
    assert_eq!(socket["value"], listen["value"]);
    // Its probes are real commands through the relay.
    for probe in ["startupProbe", "livenessProbe"] {
        assert_eq!(
            sandbox[probe]["exec"]["command"][2],
            "cd /work && exec env GIT_SANDBOX_SOCKET=/run/git-sandbox/git.sock adam-git --version",
            "{probe}"
        );
    }
}

#[test]
fn a_coder_without_run_pods_has_none_of_it() {
    // The example as it is: the GitHub server is its only sidecar, there is no volume of those kinds and the pod mounts no token.
    let docs = rendered(&resolved("coder", |_, _| {})).documents();
    let pod = &find(&docs, "StatefulSet", "coder")["spec"]["template"]["spec"];
    let names: Vec<&str> = pod["initContainers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["github-mcp"]);
    assert_eq!(pod["automountServiceAccountToken"], false);
    assert!(pod.get("serviceAccountName").is_none());
    for v in pod["volumes"].as_array().unwrap() {
        assert!(
            v.get("projected").is_none() && v.get("emptyDir").is_none(),
            "{v}"
        );
    }
    let text = serde_json::to_string(pod).unwrap();
    for absent in [
        "git-sandbox",
        "GIT_SANDBOX",
        "kube-api-access",
        "readOnlyRootFilesystem",
    ] {
        assert!(
            !text.contains(absent),
            "{absent} is in the pod of a coder without run pods"
        );
    }
}

#[test]
fn the_account_is_bound_to_the_deployments_role_and_to_no_other() {
    let docs = rendered(&resolved_run_pods(|_, _| {})).documents();
    let binding = find(&docs, "RoleBinding", "coder-run-pods");
    assert_eq!(
        binding["roleRef"],
        json!({"apiGroup": "rbac.authorization.k8s.io", "kind": "Role", "name": "coder-run-pods"})
    );
    assert_eq!(
        binding["subjects"],
        json!([{"kind": "ServiceAccount", "name": "coder", "namespace": "another-agentic-system"}])
    );
    // The provider makes no Role: it binds the one the deployment made.
    assert!(
        docs.iter()
            .all(|d| d["kind"] != "Role" && d["kind"] != "ClusterRole")
    );
}

#[test]
fn the_quota_is_scoped_to_the_priority_class() {
    let docs = rendered(&resolved_run_pods(|_, _| {})).documents();
    let quota = &find(&docs, "ResourceQuota", "coder-run-pods")["spec"];
    assert_eq!(quota["hard"], json!({"limits.memory": "8Gi", "pods": "4"}));
    assert_eq!(
        quota["scopeSelector"]["matchExpressions"],
        json!([{"scopeName": "PriorityClass", "operator": "In", "values": ["coder-run"]}])
    );
}

#[test]
fn the_network_policy_selects_the_coders_run_pods_and_denies_all_but_dns_and_the_proxy() {
    let docs = rendered(&resolved_run_pods(|_, _| {})).documents();
    let np = &find(&docs, "NetworkPolicy", "coder-run-pods")["spec"];
    assert_eq!(
        np["podSelector"],
        json!({
            "matchLabels": {"app.kubernetes.io/managed-by": "adam-agent", "app.kubernetes.io/instance": "coder"},
            "matchExpressions": [{"key": "adam.vymalo.com/run", "operator": "Exists"}],
        })
    );
    assert_eq!(np["policyTypes"], json!(["Ingress", "Egress"]));
    assert_eq!(
        np["ingress"],
        json!([]),
        "nothing connects to a run pod, and the policy says it"
    );
    let dns = &np["egress"][0];
    assert_eq!(
        dns["to"][0],
        json!({
            "namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": "kube-system"}},
            "podSelector": {"matchLabels": {"k8s-app": "kube-dns"}},
        })
    );
    assert_eq!(
        dns["ports"],
        json!([{"protocol": "UDP", "port": 53}, {"protocol": "TCP", "port": 53}])
    );
    // The one way out: the proxy's pods, on its port.
    assert_eq!(
        np["egress"][1],
        json!({
            "to": [{"podSelector": {"matchLabels": {
                "app.kubernetes.io/name": "coder-egress",
                "app.kubernetes.io/instance": "coder",
                "app.kubernetes.io/component": "egress-proxy",
            }}}],
            "ports": [{"protocol": "TCP", "port": 3128}],
        })
    );
    assert_eq!(np["egress"].as_array().unwrap().len(), 2);
    // Deny by default: no rule names an address range, so the old rule that opened the internet is not there.
    let text = serde_json::to_string(np).unwrap();
    for open in ["ipBlock", "0.0.0.0/0", "except", "::/0"] {
        assert!(
            !text.contains(open),
            "the run pods' policy has {open}: {text}"
        );
    }
    // The agent's own ingress policy (`coder`) does not select a run pod: they are managed by adam-agent, not by us.
    let own = &find(&docs, "NetworkPolicy", "coder")["spec"]["podSelector"]["matchLabels"];
    assert_eq!(own[MANAGED_BY_LABEL], MANAGED_BY_VALUE);
}

#[test]
fn the_extra_egress_of_the_deployment_follows_the_proxy_and_nothing_else_is_added() {
    let r = common::resolved_run_pods_with(
        |settings| {
            settings["networkPolicy"]["extraEgress"] = json!([{
                "to": [{"ipBlock": {"cidr": "10.9.0.5/32"}}],
                "ports": [{"protocol": "TCP", "port": 443}],
            }]);
            settings["egressProxy"]["extraNoProxy"] = json!(["models.internal"]);
        },
        |_, _| {},
    );
    let docs = rendered(&r).documents();
    let egress = &find(&docs, "NetworkPolicy", "coder-run-pods")["spec"]["egress"];
    assert_eq!(
        egress.as_array().unwrap().len(),
        3,
        "DNS, the proxy, the rule"
    );
    assert_eq!(
        egress[2],
        json!({"to": [{"ipBlock": {"cidr": "10.9.0.5/32"}}], "ports": [{"protocol": "TCP", "port": 443}]})
    );
}

// ---------------------------------------------------------------- the egress proxy (D15c)

#[test]
fn the_proxy_is_named_and_labelled_for_the_service_as_the_chart_does_for_a_release() {
    let docs = rendered(&resolved_run_pods(|_, _| {})).documents();
    let selector = json!({
        "app.kubernetes.io/name": "coder-egress",
        "app.kubernetes.io/instance": "coder",
        "app.kubernetes.io/component": "egress-proxy",
    });
    let deployment = find(&docs, "Deployment", "coder-egress");
    assert_eq!(deployment["spec"]["selector"]["matchLabels"], selector);
    // The pods carry the selector labels and not `managed-by`: the service's own ingress policy and the listing of its pods
    // select by it, and neither may take the proxy's pods.
    assert_eq!(
        deployment["spec"]["template"]["metadata"]["labels"],
        selector
    );
    assert_eq!(
        find(&docs, "Service", "coder-egress")["spec"]["selector"],
        selector
    );
    assert_eq!(
        find(&docs, "PodDisruptionBudget", "coder-egress")["spec"]["selector"]["matchLabels"],
        selector
    );
    assert_eq!(
        find(&docs, "NetworkPolicy", "coder-egress")["spec"]["podSelector"]["matchLabels"],
        selector
    );
    // …and its object labels are those and `managed-by`, which makes them ours.
    assert_eq!(
        deployment["metadata"]["labels"],
        json!({
            "app.kubernetes.io/name": "coder-egress",
            "app.kubernetes.io/instance": "coder",
            "app.kubernetes.io/component": "egress-proxy",
            MANAGED_BY_LABEL: MANAGED_BY_VALUE,
        })
    );
    // It is a Role of no workload: the observation of the service reads the `component` label.
    assert!(aap_runtime_kubernetes::names::role_of("egress-proxy").is_none());
    // The service's own policy selects the agent's pods by `managed-by` and the instance: not these.
    let own = &find(&docs, "NetworkPolicy", "coder")["spec"]["podSelector"]["matchLabels"];
    assert_eq!(own[MANAGED_BY_LABEL], MANAGED_BY_VALUE);
    assert!(
        deployment["spec"]["template"]["metadata"]["labels"]
            .get(MANAGED_BY_LABEL)
            .is_none()
    );
}

#[test]
fn the_proxy_holds_no_token_no_secret_and_writes_nothing() {
    let docs = rendered(&resolved_run_pods(|_, _| {})).documents();
    let account = find(&docs, "ServiceAccount", "coder-egress");
    assert_eq!(account["automountServiceAccountToken"], false);
    let pod = &find(&docs, "Deployment", "coder-egress")["spec"]["template"]["spec"];
    assert_eq!(pod["serviceAccountName"], "coder-egress");
    assert_eq!(pod["automountServiceAccountToken"], false);
    assert_eq!(pod["enableServiceLinks"], false);
    assert_eq!(pod["securityContext"]["runAsNonRoot"], true);
    assert_eq!(pod["securityContext"]["runAsUser"], 10001);
    assert_eq!(
        pod["securityContext"]["seccompProfile"]["type"],
        "RuntimeDefault"
    );
    let c = &pod["containers"][0];
    assert_eq!(c["securityContext"]["readOnlyRootFilesystem"], true);
    assert_eq!(c["securityContext"]["allowPrivilegeEscalation"], false);
    assert_eq!(c["securityContext"]["capabilities"]["drop"], json!(["ALL"]));
    let text = serde_json::to_string(pod).unwrap();
    for secret in [
        "secretKeyRef",
        "\"secret\"",
        "envFrom",
        "MODEL_API_KEY",
        "coder-secrets",
    ] {
        assert!(!text.contains(secret), "the proxy's pod has {secret}");
    }
    // The only thing it mounts is its allow-list, read-only.
    assert_eq!(
        pod["volumes"],
        json!([{"name": "allow", "configMap": {"name": "coder-egress-allow"}}])
    );
    assert_eq!(
        c["volumeMounts"],
        json!([{"name": "allow", "mountPath": "/etc/adam-egress", "readOnly": true}])
    );
}

#[test]
fn the_proxys_pods_roll_with_their_allow_list_and_with_nothing_else() {
    let rolled = |over: fn(&mut Value)| -> String {
        let r = common::resolved_run_pods_with(over, |_, _| {});
        let docs = rendered(&r).documents();
        find(&docs, "Deployment", "coder-egress")["spec"]["template"]["metadata"]["annotations"]
            ["checksum/egress-allow"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let base = rolled(|_| {});
    assert_eq!(base.len(), 64);
    assert_ne!(
        base,
        rolled(|s| s["egressProxy"]["extraAllow"] = json!(["artifacts.example.com"])),
        "a changed list is a changed annotation: the file is read at start only"
    );
    assert_eq!(
        base,
        rolled(|s| s["egressProxy"]["replicas"] = json!(5)),
        "a number of replicas is not a roll"
    );
    assert_eq!(
        base,
        rolled(|s| s["egressProxy"]["extraNoProxy"] = json!(["x.internal"]))
    );
}

#[test]
fn one_replica_has_no_budget_and_a_suspended_service_has_none_to_run() {
    let one =
        common::resolved_run_pods_with(|s| s["egressProxy"]["replicas"] = json!(1), |_, _| {});
    let docs = rendered(&one).documents();
    assert!(
        docs.iter().all(|d| d["kind"] != "PodDisruptionBudget"),
        "a budget of 1 of 1 would block every drain"
    );
    assert_eq!(
        find(&docs, "Deployment", "coder-egress")["spec"]["replicas"],
        1
    );

    let many =
        common::resolved_run_pods_with(|s| s["egressProxy"]["replicas"] = json!(3), |_, _| {});
    let docs = rendered(&many).documents();
    assert_eq!(
        find(&docs, "Deployment", "coder-egress")["spec"]["replicas"],
        3
    );
    assert_eq!(
        find(&docs, "PodDisruptionBudget", "coder-egress")["spec"]["minAvailable"],
        1
    );

    // Suspended: the proxy is scaled with the agent, so that `ensure` of a suspended service does not start it.
    let mut suspended = resolved_run_pods(|_, _| {});
    suspended.runtime.suspend = true;
    let docs = rendered(&suspended).documents();
    assert_eq!(
        find(&docs, "Deployment", "coder-egress")["spec"]["replicas"],
        0
    );
}

#[test]
fn the_proxys_policy_admits_the_run_pods_only_and_reaches_dns_and_the_internet_on_its_ports_but_not_the_ranges()
 {
    let docs = rendered(&resolved_run_pods(|_, _| {})).documents();
    let np = &find(&docs, "NetworkPolicy", "coder-egress")["spec"];
    assert_eq!(np["policyTypes"], json!(["Ingress", "Egress"]));
    assert_eq!(
        np["ingress"],
        json!([{
            "from": [{"podSelector": {
                "matchLabels": {"app.kubernetes.io/managed-by": "adam-agent", "app.kubernetes.io/instance": "coder"},
                "matchExpressions": [{"key": "adam.vymalo.com/run", "operator": "Exists"}],
            }}],
            "ports": [{"protocol": "TCP", "port": 3128}],
        }]),
        "the same selector as the run pods' own policy"
    );
    assert_eq!(
        np["egress"][0]["ports"],
        json!([{"protocol": "UDP", "port": 53}, {"protocol": "TCP", "port": 53}])
    );
    let internet = &np["egress"][1];
    assert_eq!(internet["ports"], json!([{"protocol": "TCP", "port": 443}]));
    assert_eq!(internet["to"][0]["ipBlock"]["cidr"], "0.0.0.0/0");
    assert_eq!(
        internet["to"][0]["ipBlock"]["except"],
        json!([
            "10.0.0.0/8",
            "172.16.0.0/12",
            "192.168.0.0/16",
            "169.254.0.0/16",
            "100.64.0.0/10"
        ])
    );
    assert_eq!(np["egress"].as_array().unwrap().len(), 2);
    // IPv4 only: no rule of any policy of run pods names an IPv6 range, so IPv6 egress is denied.
    for name in ["coder-egress", "coder-run-pods"] {
        let spec = &find(&docs, "NetworkPolicy", name)["spec"];
        for rule in spec["egress"].as_array().unwrap() {
            for peer in rule["to"].as_array().unwrap() {
                let block = &peer["ipBlock"];
                let ranges = std::iter::once(&block["cidr"])
                    .chain(block["except"].as_array().into_iter().flatten())
                    .filter_map(Value::as_str);
                for range in ranges {
                    assert!(!range.contains(':'), "{name}: {range} is not IPv4");
                }
            }
        }
    }
}

#[test]
fn the_policys_parameters_are_what_the_guard_checks() {
    let r = resolved_run_pods(|_, _| {});
    let docs = rendered(&r).documents();
    let params = &find(&docs, "ConfigMap", "coder-run-pods-policy")["data"];
    let rp = r.runtime.run_pods.as_ref().unwrap();
    assert_eq!(
        params["serviceAccount"],
        "system:serviceaccount:another-agentic-system:coder"
    );
    assert_eq!(params["priorityClass"], "coder-run");
    assert_eq!(params["managedBy"], "adam-agent");
    assert_eq!(params["runLabel"], "adam.vymalo.com/run");
    assert_eq!(params["claim"], "work-coder-0");
    assert_eq!(
        params["claims"], "work-coder-0",
        "no cache: the work claim alone"
    );
    assert_eq!(params["images"], rp.guard.images.join("\n"));
    assert_eq!(
        params.as_object().unwrap().len(),
        7,
        "and no Secret name or key: a run pod reads no Secret (adam-rs ADR 0038): {params}"
    );
    assert!(params.get("secretName").is_none() && params.get("secretKey").is_none());
}

// ---------------------------------------------------------------- they agree with the workloads

#[test]
fn the_template_is_mounted_where_the_coder_reads_it() {
    let docs = rendered(&resolved_run_pods(|_, _| {})).documents();
    let pod = &find(&docs, "StatefulSet", "coder")["spec"]["template"]["spec"];
    let volume = pod["volumes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == "run-pod")
        .unwrap();
    assert_eq!(volume["configMap"]["name"], "coder-run-pod");
    assert_eq!(volume["configMap"]["defaultMode"], 0o444);
    let agent = &pod["containers"][0];
    let mount = agent["volumeMounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == "run-pod")
        .unwrap();
    assert_eq!(mount["mountPath"], "/etc/adam/run-pod");
    assert_eq!(mount["readOnly"], true);
    let file = agent["env"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "RUN_POD_TEMPLATE_FILE")
        .unwrap();
    // The file the variable names is an item of the ConfigMap in the directory the volume is mounted at.
    let items = volume["configMap"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(
        file["value"],
        format!("/etc/adam/run-pod/{}", items[0]["path"].as_str().unwrap())
    );
    let template = find(&docs, "ConfigMap", "coder-run-pod");
    assert!(
        template["data"]
            .get(items[0]["key"].as_str().unwrap())
            .is_some()
    );
}

/// The labels the pods of a workload carry, which the template's pod affinity selects.
#[test]
fn the_run_pod_goes_beside_the_coder_it_selects() {
    let r = resolved_run_pods(|_, _| {});
    let docs = rendered(&r).documents();
    let pod_labels = &find(&docs, "StatefulSet", "coder")["spec"]["template"]["metadata"]["labels"];
    let template: Value = serde_json::from_str(
        find(&docs, "ConfigMap", "coder-run-pod")["data"]["pod.yaml"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let wanted = &template["spec"]["affinity"]["podAffinity"]["requiredDuringSchedulingIgnoredDuringExecution"]
        [0]["labelSelector"]["matchLabels"];
    assert!(!wanted.as_object().unwrap().is_empty());
    for (k, v) in wanted.as_object().unwrap() {
        assert_eq!(&pod_labels[k], v, "the coder's pod has no label {k}={v}");
    }
    // …and no other workload's pod would match it: the front of a split shares the instance, not the name.
    let name = wanted["app.kubernetes.io/name"].as_str().unwrap();
    assert_eq!(name, "coder");
    // The run pods themselves are not selected by anything of the service: their name label is not a workload's.
    let run_name = template["metadata"]["labels"]["app.kubernetes.io/name"]
        .as_str()
        .unwrap();
    assert_eq!(run_name, "coder-run");
    assert!(
        docs.iter()
            .filter(|d| d["kind"] == "StatefulSet" || d["kind"] == "Deployment")
            .all(|d| d["metadata"]["name"] != run_name)
    );
}

/// The coder's own pod carries what the deployment says of its run pods, beside which they must run, and so does the proxy's: a
/// namespace kept for one node group refuses a pod that does not ask for it.
#[test]
fn the_coders_pod_goes_where_its_run_pods_may() {
    let r = resolved_run_pods_with(
        |file| {
            file["nodeSelector"] = json!({ "workload": "sandbox" });
            file["tolerations"] =
                json!([{ "key": "workload", "value": "sandbox", "effect": "NoSchedule" }]);
            file["nodeAffinity"] = json!({ "requiredDuringSchedulingIgnoredDuringExecution": { "nodeSelectorTerms": [
                { "matchExpressions": [{ "key": "kubernetes.io/arch", "operator": "In", "values": ["amd64"] }] }
            ] } });
        },
        |_, _| {},
    );
    let docs = rendered(&r).documents();
    let coder = &find(&docs, "StatefulSet", "coder")["spec"]["template"]["spec"];
    assert_eq!(coder["nodeSelector"], json!({ "workload": "sandbox" }));
    assert_eq!(
        coder["tolerations"],
        json!([{ "key": "workload", "value": "sandbox", "effect": "NoSchedule" }])
    );
    let run: Value = serde_json::from_str(
        find(&docs, "ConfigMap", "coder-run-pod")["data"]["pod.yaml"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(coder["nodeSelector"], run["spec"]["nodeSelector"]);
    assert_eq!(coder["tolerations"], run["spec"]["tolerations"]);
    assert_eq!(
        coder["affinity"]["nodeAffinity"],
        run["spec"]["affinity"]["nodeAffinity"]
    );
    for other in docs
        .iter()
        .filter(|d| d["kind"] == "Deployment" || d["kind"] == "StatefulSet")
        .filter(|d| d["metadata"]["name"] != "coder")
    {
        let other = &other["spec"]["template"]["spec"];
        for field in ["nodeSelector", "tolerations", "affinity"] {
            assert_eq!(other[field], coder[field], "{field}");
        }
    }
    assert!(
        docs.iter()
            .any(|d| d["metadata"]["name"] == "coder-egress" && d["kind"] == "Deployment")
    );
    // Nothing restricted, nothing written.
    let docs = rendered(&resolved_run_pods(|_, _| {})).documents();
    for (kind, name) in [("StatefulSet", "coder"), ("Deployment", "coder-egress")] {
        let pod = &find(&docs, kind, name)["spec"]["template"]["spec"];
        for field in ["nodeSelector", "tolerations", "affinity"] {
            assert!(pod.get(field).is_none(), "{name}: {field}");
        }
    }
}

#[test]
fn the_claim_the_pod_and_the_guard_name_is_a_claim_the_service_has() {
    for (per_replica, change) in [
        (
            true,
            (|_: &mut Value, _: &mut Value| {}) as fn(&mut Value, &mut Value),
        ),
        (false, |s, c| {
            set(s, "/spec/scaling/workers", json!(2));
            set(
                c,
                "/spec/harness/adam/coder/workspacePlacement",
                json!("shared"),
            );
            set(
                c,
                "/spec/environment/volumes/0/source/persistent/perReplica",
                json!(false),
            );
        }),
    ] {
        let r = resolved_run_pods(change);
        let docs = rendered(&r).documents();
        let guard_claim = r.runtime.run_pods.as_ref().unwrap().guard.claim.clone();
        let template: Value = serde_json::from_str(
            find(&docs, "ConfigMap", "coder-run-pod")["data"]["pod.yaml"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            template["spec"]["volumes"][0]["persistentVolumeClaim"]["claimName"], guard_claim,
            "the template and the guard name one claim"
        );
        if per_replica {
            // The StatefulSet makes `<template name>-<pod name>`: the claim of the first worker.
            let sts = find(&docs, "StatefulSet", "coder");
            let t = sts["spec"]["volumeClaimTemplates"][0]["metadata"]["name"]
                .as_str()
                .unwrap();
            assert_eq!(guard_claim, format!("{t}-coder-0"));
        } else {
            assert!(
                docs.iter().any(|d| d["kind"] == "PersistentVolumeClaim"
                    && d["metadata"]["name"] == guard_claim.as_str()),
                "no claim {guard_claim} in {:?}",
                kinds(&docs)
            );
            assert!(template["spec"].get("affinity").is_none());
        }
    }
}

#[test]
fn a_spec_the_provider_cannot_render_is_refused_by_name() {
    let r = resolved_run_pods(|_, _| {});
    let mut spec = r.runtime.clone();
    spec.run_pods.as_mut().unwrap().service_account = String::new();
    let e = render(&RuntimeId::new("ns", "coder"), &spec);
    // `RuntimeSpec::check` refuses it before `render` would; render makes no object of a name it was not given.
    assert!(spec.check().is_err(), "{e:?}");
}

#[test]
fn the_run_pod_template_carries_the_class_the_deployment_names_and_none_otherwise() {
    // K14a (AD-052): the template the workers read, and the parameters the admission policy requires the class from.
    let pod = |r: &aap_domain::ResolvedAgent| -> Value {
        let docs = rendered(r).documents();
        serde_json::from_str(
            find(&docs, "ConfigMap", "coder-run-pod")["data"]["pod.yaml"]
                .as_str()
                .unwrap(),
        )
        .unwrap()
    };
    let none = resolved_run_pods(|_, _| {});
    assert!(
        pod(&none)["spec"].get("runtimeClassName").is_none(),
        "no class named, no field"
    );
    let docs = rendered(&none).documents();
    assert!(
        find(&docs, "ConfigMap", "coder-run-pods-policy")["data"]
            .get("runtimeClassName")
            .is_none(),
        "no class named, no parameter: the policy has no rule to read it"
    );

    let named = resolved_run_pods_with(
        |file| {
            file["runtimeClassName"] = json!("gvisor");
        },
        |_, _| {},
    );
    assert_eq!(pod(&named)["spec"]["runtimeClassName"], "gvisor");
    let docs = rendered(&named).documents();
    assert_eq!(
        find(&docs, "ConfigMap", "coder-run-pods-policy")["data"]["runtimeClassName"],
        "gvisor"
    );
}

#[test]
fn the_guards_parameters_name_the_node_types_only_when_the_deployment_does() {
    // ANR-660 (AD-066): the parameters the policy's last rule reads, one admitted value per line, and nothing when none are named.
    let none = resolved_run_pods(|_, _| {});
    let docs = rendered(&none).documents();
    let data = &find(&docs, "ConfigMap", "coder-run-pods-policy")["data"];
    assert!(data.get("nodeTypeKey").is_none() && data.get("nodeTypeAdmitted").is_none());

    let named = resolved_run_pods_with(
        |file| {
            file["nodeType"] =
                json!({ "labelKey": "example.com/node-type", "admitted": ["a", "b"] });
        },
        |_, _| {},
    );
    let docs = rendered(&named).documents();
    let data = &find(&docs, "ConfigMap", "coder-run-pods-policy")["data"];
    assert_eq!(data["nodeTypeKey"], "example.com/node-type");
    assert_eq!(data["nodeTypeAdmitted"], "a\nb");
    // The template the workers read carries the affinity the rule accepts.
    let pod: Value = serde_json::from_str(
        find(&docs, "ConfigMap", "coder-run-pod")["data"]["pod.yaml"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        pod["spec"]["affinity"]["nodeAffinity"]["requiredDuringSchedulingIgnoredDuringExecution"]["nodeSelectorTerms"]
            [0]["matchExpressions"][0]["key"],
        "example.com/node-type"
    );
}
