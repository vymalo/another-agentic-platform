//! The table of the guard: each case changes the pod of the template in one way.

use serde_json::{Value, json};

use super::Params;

const BUSYBOX: &str = "docker.io/library/busybox:latest";
const IMAGES: &str = "a run pod uses only the images";
const VOLUMES: &str = "a run pod mounts only emptyDir volumes";
/// None at all, the model key included (adam-rs ADR 0038).
const NO_SECRET: &str = "a run pod references no Secret a container can read";
const ESCALATION: &str = "allowPrivilegeEscalation: false on every container";
const NOT_ROOT: &str = "a run pod does not run as root";
const OWN_NAMESPACES: &str = "a run pod uses its own network, PID and IPC namespaces";
const LIMITS: &str =
    "a run pod sets limits.memory, limits.cpu and limits.ephemeral-storage on every container";
const NODE_TYPES: &str = "a run pod is pinned to the node types";

pub enum Want {
    Allowed,
    /// Refused, with one of these texts.
    Denied(Vec<String>),
}

type Change = Box<dyn Fn(&mut Value)>;

pub struct Case {
    pub name: String,
    pub want: Want,
    pub change: Change,
}

fn allowed(name: &str, change: impl Fn(&mut Value) + 'static) -> Case {
    Case {
        name: name.into(),
        want: Want::Allowed,
        change: Box::new(change),
    }
}

fn denied(name: &str, rule: &str, change: impl Fn(&mut Value) + 'static) -> Case {
    Case {
        name: name.into(),
        want: Want::Denied(vec![rule.into()]),
        change: Box::new(change),
    }
}

/// Sets the value at a JSON pointer whose parent is there.
fn set(pointer: &'static str, value: Value) -> impl Fn(&mut Value) {
    move |pod| {
        let (parent, key) = pointer.rsplit_once('/').expect("a JSON pointer");
        let parent = pod
            .pointer_mut(parent)
            .unwrap_or_else(|| panic!("the pod of the template has no {parent}"));
        parent[key] = value.clone();
    }
}

fn remove(pod: &mut Value, pointer: &str) {
    let (parent, key) = pointer.rsplit_once('/').expect("a JSON pointer");
    if let Some(parent) = pod.pointer_mut(parent).and_then(Value::as_object_mut) {
        parent.remove(key);
    }
}

fn without(pointer: &'static str) -> impl Fn(&mut Value) {
    move |pod| remove(pod, pointer)
}

/// Adds an entry to the list at a JSON pointer, which it makes when it is not there.
fn push(pod: &mut Value, pointer: &str, value: Value) {
    let (parent, key) = pointer.rsplit_once('/').expect("a JSON pointer");
    if let Some(parent) = pod.pointer_mut(parent) {
        let list = &mut parent[key];
        if list.is_null() {
            *list = json!([]);
        }
        if let Some(list) = list.as_array_mut() {
            list.push(value);
        }
    }
}

fn volume(volume: Value) -> impl Fn(&mut Value) {
    move |pod| push(pod, "/spec/volumes", volume.clone())
}

fn variable(name: &str, secret: &str, key: &str) -> impl Fn(&mut Value) + use<> {
    let variable =
        json!({"name": name, "valueFrom": {"secretKeyRef": {"name": secret, "key": key}}});
    move |pod| push(pod, "/spec/containers/0/env", variable.clone())
}

/// A second container, the run container's copy but for a change.
fn extra(change: impl Fn(&mut Value)) -> impl Fn(&mut Value) {
    move |pod| {
        let mut container = pod["spec"]["containers"][0].clone();
        container["name"] = json!("extra");
        change(&mut container);
        push(pod, "/spec/containers", container);
    }
}

pub fn host_path(pod: &mut Value) {
    volume(json!({"name": "host", "hostPath": {"path": "/"}}))(pod);
}

pub fn all(params: &Params) -> Vec<Case> {
    let mut cases = vec![allowed("the pod of the template", |_| {})];
    cases.extend(labels(params));
    cases.extend(runtime_class(params));
    cases.extend(images());
    cases.extend(volumes(params));
    cases.extend(secrets());
    cases.extend(privileges(params));
    cases.extend(limits());
    cases.extend(node_types(params));
    cases.extend(repository_images(params));
    cases
}

/// What the coder sets, and the policy and the quota's class select by.
fn labels(params: &Params) -> Vec<Case> {
    let label = params.run_label.clone();
    let class = format!("a run pod has the priority class {}", params.priority_class);
    let carries = "a run pod carries the labels";
    vec![
        denied("no run label", carries, move |pod| {
            if let Some(labels) = pod["metadata"]["labels"].as_object_mut() {
                labels.remove(&label);
            }
        }),
        denied("not managed by the coder", carries, |pod| {
            pod["metadata"]["labels"]["app.kubernetes.io/managed-by"] = json!("someone");
        }),
        denied(
            "another priority class",
            &class,
            set("/spec/priorityClassName", json!("system-cluster-critical")),
        ),
        denied(
            "no priority class",
            &class,
            without("/spec/priorityClassName"),
        ),
    ]
}

/// Once the deployment names a RuntimeClass (AD-052), a run pod of the agent's account has that one and no other, or none. With no class
/// named the policy does not judge the field: that case is the control.
fn runtime_class(params: &Params) -> Vec<Case> {
    let runc = set("/spec/runtimeClassName", json!("runc"));
    let Some(class) = &params.runtime_class else {
        return vec![allowed(
            "a runtime class when the deployment names none",
            runc,
        )];
    };
    let rule = format!("a run pod runs under the RuntimeClass {class}");
    vec![
        denied("another runtime class", &rule, runc),
        denied("no runtime class", &rule, without("/spec/runtimeClassName")),
    ]
}

/// Only the images the deployment allows, in every container.
fn images() -> Vec<Case> {
    vec![
        denied(
            "another image in the run container",
            IMAGES,
            set("/spec/containers/0/image", json!(BUSYBOX)),
        ),
        denied(
            "another image in the init container",
            IMAGES,
            set("/spec/initContainers/0/image", json!(BUSYBOX)),
        ),
        denied(
            "an extra container",
            IMAGES,
            extra(|container| container["image"] = json!(BUSYBOX)),
        ),
    ]
}

/// Empty directories and the claims of the agent. The pod of the template mounts them, so the control proves that the policy admits it.
fn volumes(params: &Params) -> Vec<Case> {
    vec![
        denied(
            "a hostPath volume",
            &format!("{VOLUMES} and the {}", claims(&params.claims)),
            host_path,
        ),
        denied(
            "a Secret volume",
            VOLUMES,
            volume(json!({"name": "s", "secret": {"secretName": "the-agents-secret"}})),
        ),
        denied(
            "a ConfigMap volume",
            VOLUMES,
            volume(json!({"name": "c", "configMap": {"name": "kube-root-ca.crt"}})),
        ),
        denied(
            "another claim",
            VOLUMES,
            set(
                "/spec/volumes/0/persistentVolumeClaim",
                json!({"claimName": "another-claim"}),
            ),
        ),
        denied(
            "a third claim beside the agent's",
            VOLUMES,
            volume(
                json!({"name": "third", "persistentVolumeClaim": {"claimName": "another-claim"}}),
            ),
        ),
    ]
}

/// What the policy says of the claims: "claim X", or with the package cache "claims X and Y".
fn claims(claims: &[String]) -> String {
    let plural = if claims.len() > 1 { "s" } else { "" };
    format!("claim{plural} {}", claims.join(" and "))
}

fn secrets() -> Vec<Case> {
    let own = "the-agents-secret";
    vec![
        denied(
            "envFrom a Secret",
            NO_SECRET,
            set(
                "/spec/containers/0/envFrom",
                json!([{"secretRef": {"name": own}}]),
            ),
        ),
        denied(
            "another Secret's key",
            NO_SECRET,
            variable("X", "github-app", "private-key.pem"),
        ),
        denied(
            "a key of the agent's own Secret",
            NO_SECRET,
            variable("X", own, "GITHUB_TOKEN"),
        ),
        denied(
            "the model key",
            NO_SECRET,
            variable("MODEL_API_KEY", own, "MODEL_API_KEY"),
        ),
        denied(
            "a Secret reference in the init container",
            NO_SECRET,
            set(
                "/spec/initContainers/0/env",
                json!([{"name": "X", "valueFrom": {"secretKeyRef": {"name": own, "key": "GITHUB_TOKEN"}}}]),
            ),
        ),
        denied(
            "a pull secret",
            "a run pod names no pull secret",
            set("/spec/imagePullSecrets", json!([{"name": "ghcr-pull"}])),
        ),
    ]
}

/// Not privileged, not root, in its own namespaces, with no token.
fn privileges(params: &Params) -> Vec<Case> {
    // A pod that may mount the account's token is refused by one rule or the other. A cluster runs the ServiceAccount admission plugin
    // (every real one does, kind's included) before the policy, and it adds the token as a projected volume, so the volume rule says no
    // first. A bare API server without it reaches the token rule.
    let token = |name: &str, change: Change| Case {
        name: name.into(),
        want: Want::Denied(vec![
            "a run pod sets automountServiceAccountToken: false".into(),
            format!("{VOLUMES} and the {}", claims(&params.claims)),
        ]),
        change,
    };
    vec![
        // With allowPrivilegeEscalation false the API server's own validation refuses it before any policy sees it.
        denied("privileged", "a run pod is not privileged", |pod| {
            remove(
                pod,
                "/spec/containers/0/securityContext/allowPrivilegeEscalation",
            );
            pod["spec"]["containers"][0]["securityContext"]["privileged"] = json!(true);
        }),
        denied(
            "privilege escalation allowed",
            ESCALATION,
            set(
                "/spec/containers/0/securityContext/allowPrivilegeEscalation",
                json!(true),
            ),
        ),
        denied(
            "no security context on the init container",
            ESCALATION,
            without("/spec/initContainers/0/securityContext"),
        ),
        denied(
            "root",
            NOT_ROOT,
            set("/spec/securityContext/runAsUser", json!(0)),
        ),
        denied(
            "no runAsNonRoot",
            NOT_ROOT,
            without("/spec/securityContext/runAsNonRoot"),
        ),
        denied(
            "the host network",
            OWN_NAMESPACES,
            set("/spec/hostNetwork", json!(true)),
        ),
        denied(
            "the host PID namespace",
            OWN_NAMESPACES,
            set("/spec/hostPID", json!(true)),
        ),
        denied(
            "the host IPC namespace",
            OWN_NAMESPACES,
            set("/spec/hostIPC", json!(true)),
        ),
        token(
            "the account's token",
            Box::new(set("/spec/automountServiceAccountToken", json!(true))),
        ),
        token(
            "no word on the token",
            Box::new(without("/spec/automountServiceAccountToken")),
        ),
    ]
}

/// Every container sets the three limits (AD-061), the init container's included: the quota counts the memory, a run pod with no CPU
/// limit can starve a node, and one with no ephemeral-storage limit can fill its disk.
fn limits() -> Vec<Case> {
    let mut cases = Vec::new();
    for resource in ["memory", "cpu", "ephemeral-storage"] {
        for (container, list) in [("run", "containers"), ("init", "initContainers")] {
            cases.push(denied(
                &format!("no {resource} limit in the {container} container"),
                LIMITS,
                move |pod| remove(pod, &format!("/spec/{list}/0/resources/limits/{resource}")),
            ));
        }
    }
    cases.extend([
        denied(
            "no limits at all in the run container",
            LIMITS,
            without("/spec/containers/0/resources/limits"),
        ),
        denied(
            "no resources at all in the init container",
            LIMITS,
            without("/spec/initContainers/0/resources"),
        ),
        denied(
            "an extra container of an allowed image with no limits",
            LIMITS,
            extra(|container| remove(container, "/resources/limits")),
        ),
    ]);
    cases
}

const AFFINITY: &str = "/spec/affinity/nodeAffinity";

fn selector(key: &str, value: &str) -> impl Fn(&mut Value) + use<> {
    let selector = json!({key: value});
    move |pod| {
        pod["spec"]["nodeSelector"] = selector.clone();
        remove(pod, AFFINITY);
    }
}

fn unrestricted(pod: &mut Value) {
    remove(pod, AFFINITY);
    remove(pod, "/spec/nodeSelector");
}

/// Changes each required term of the pod's node affinity: a pod may go to a node that any one of them takes.
fn terms(change: impl Fn(&mut Value)) -> impl Fn(&mut Value) {
    move |pod| required_terms(pod).iter_mut().for_each(&change)
}

fn required_terms(pod: &mut Value) -> &mut Vec<Value> {
    pod.pointer_mut("/spec/affinity/nodeAffinity/requiredDuringSchedulingIgnoredDuringExecution/nodeSelectorTerms")
        .and_then(Value::as_array_mut)
        .expect("the pod of the template has a required node affinity when the parameters name node types")
}

/// With node types named (AD-066), a run pod is PINNED to the admitted values by nodeSelector or by required node affinity in every
/// term, and sets no nodeName. The policy has the rule exactly when the chart names node types. Then a parameter object WITHOUT
/// nodeTypeKey (an operator older than the rule) is judged by the chart's own key and values, not waved through.
fn node_types(params: &Params) -> Vec<Case> {
    let (key, admitted) = match (&params.node_types, params.node_rule) {
        // The caller says that the parameters and the policy disagree.
        (Some(_), false) => return Vec::new(),
        (None, false) => {
            return vec![allowed(
                "no node types named anywhere: a run pod with no node restriction is admitted (the policy has no rule)",
                without("/spec/nodeSelector"),
            )];
        }
        (None, true) => {
            let name = |what: &str| format!("node types, parameters without nodeTypeKey: {what}");
            return vec![
                denied(
                    &name("no restriction at all is refused all the same"),
                    NODE_TYPES,
                    unrestricted,
                ),
                denied(
                    &name("a value outside the admitted ones is refused"),
                    NODE_TYPES,
                    selector("example.com/not-the-key", "x"),
                ),
            ];
        }
        (Some((key, admitted)), true) => {
            (key.clone(), admitted.first().cloned().unwrap_or_default())
        }
    };
    let refused = |name: &str, change: Change| Case {
        name: format!("node types: {name}"),
        want: Want::Denied(vec![NODE_TYPES.into()]),
        change,
    };
    // Every term asks this one thing.
    let asks = |expression: Value| -> Change {
        Box::new(terms(move |term| {
            term["matchExpressions"] = json!([expression]);
        }))
    };
    let own = key.clone();
    vec![
        allowed(
            "node types: restricted by nodeSelector to an admitted value, with no affinity",
            selector(&key, &admitted),
        ),
        refused("no restriction at all", Box::new(unrestricted)),
        refused(
            "a value outside the admitted ones in the affinity",
            Box::new(terms(move |term| {
                for expression in term["matchExpressions"]
                    .as_array_mut()
                    .into_iter()
                    .flatten()
                {
                    if expression["key"] == own.as_str() {
                        push(expression, "/values", json!("not-admitted"));
                    }
                }
            })),
        ),
        refused(
            "a value outside the admitted ones in the selector",
            Box::new(selector(&key, "not-admitted")),
        ),
        refused(
            "a second term with no restriction (the terms are alternatives)",
            Box::new(|pod| {
                required_terms(pod).push(json!({"matchExpressions": [
                    {"key": "kubernetes.io/arch", "operator": "In", "values": ["amd64"]},
                ]}));
            }),
        ),
        refused(
            "Exists on the key instead of In",
            asks(json!({"key": key, "operator": "Exists"})),
        ),
        // The dangerous one: the pod may go anywhere but the admitted types.
        refused(
            "NotIn on the key with the admitted values, instead of In",
            asks(json!({"key": key, "operator": "NotIn", "values": [admitted]})),
        ),
        refused(
            "an In on ANOTHER key with the admitted values",
            asks(json!({"key": "kubernetes.io/arch", "operator": "In", "values": [admitted]})),
        ),
        refused(
            "a term with matchFields only",
            Box::new(terms(|term| {
                remove(term, "/matchExpressions");
                term["matchFields"] =
                    json!([{"key": "metadata.name", "operator": "In", "values": ["n1"]}]);
            })),
        ),
        refused(
            "only a preferred affinity",
            Box::new(|pod| {
                remove(pod, "/spec/nodeSelector");
                pod["spec"]["affinity"]["nodeAffinity"] = json!({
                    "preferredDuringSchedulingIgnoredDuringExecution": [
                        {"weight": 1, "preference": {"matchExpressions": [{"key": "x", "operator": "Exists"}]}},
                    ],
                });
            }),
        ),
        refused(
            "a nodeSelector on another key",
            Box::new(selector("kubernetes.io/arch", "amd64")),
        ),
        refused(
            "spec.nodeName set, though the affinity is right",
            Box::new(set("/spec/nodeName", json!("some-node"))),
        ),
        // The API server drops an empty string before any rule reads it, so a pod that is pinned and says so is judged as pinned.
        allowed(
            "node types: spec.nodeName is the empty string, with a valid pin",
            set("/spec/nodeName", json!("")),
        ),
    ]
}

/// With image prefixes named (adam-rs ADR 0052), the RUN container alone may use an image under one. The init container keeps the exact
/// list, an extra container is not the run container, and a look-alike host is not under the prefix.
fn repository_images(params: &Params) -> Vec<Case> {
    let Some(prefix) = params.prefixes.first() else {
        return Vec::new();
    };
    let under = json!(under(prefix));
    let host = prefix.split(['/', ':']).next().unwrap_or_default();
    let rule = "a run pod uses only the images the chart allows";
    let copy = under.clone();
    vec![
        allowed(
            "repository images: the run container with an image under a prefix",
            set("/spec/containers/0/image", under.clone()),
        ),
        denied(
            "repository images: the init container with an image under a prefix",
            rule,
            set("/spec/initContainers/0/image", under),
        ),
        denied(
            "repository images: another container with an image under a prefix",
            rule,
            extra(move |container| container["image"] = copy.clone()),
        ),
        denied(
            "repository images: a look-alike host of the prefix",
            rule,
            set(
                "/spec/containers/0/image",
                json!(format!("{host}.evil.invalid/x:1")),
            ),
        ),
        denied(
            "repository images: an image under no prefix",
            rule,
            set("/spec/containers/0/image", json!(BUSYBOX)),
        ),
    ]
}

/// An image under a prefix, which ends in `/` or, when it names one repository, in `:`.
fn under(prefix: &str) -> String {
    if prefix.ends_with(':') {
        format!("{prefix}1")
    } else {
        format!("{prefix}tool:1")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(node_types: Option<(&str, &str)>, node_rule: bool, prefixes: &[&str]) -> Params {
        Params {
            account: "a".into(),
            managed_by: "adam-agent".into(),
            run_label: "run".into(),
            claims: vec!["work-s-0".into()],
            priority_class: "p".into(),
            runtime_class: None,
            node_types: node_types.map(|(key, value)| (key.into(), vec![value.into()])),
            node_rule,
            prefixes: prefixes.iter().map(|p| (*p).into()).collect(),
        }
    }

    fn pod() -> Value {
        let container = |name: &str| {
            json!({
                "name": name, "image": "coder", "env": [],
                "securityContext": {"allowPrivilegeEscalation": false},
                "resources": {"limits": {"memory": "1", "cpu": "1", "ephemeral-storage": "1"}},
            })
        };
        json!({
            "metadata": {"labels": {"run": "1", "app.kubernetes.io/managed-by": "adam-agent"}},
            "spec": {
                "priorityClassName": "p",
                "automountServiceAccountToken": false,
                "securityContext": {"runAsNonRoot": true, "runAsUser": 1000},
                "containers": [container("run")],
                "initContainers": [container("init")],
                "volumes": [{"name": "work", "persistentVolumeClaim": {"claimName": "work-s-0"}}],
                "affinity": {"nodeAffinity": {"requiredDuringSchedulingIgnoredDuringExecution": {"nodeSelectorTerms": [
                    {"matchExpressions": [{"key": "k", "operator": "In", "values": ["v"]}]},
                ]}}},
            },
        })
    }

    /// A case that leaves the pod as it is would be refused for nothing, or admitted for nothing.
    #[test]
    fn every_refused_case_changes_the_pod_and_no_two_are_one() {
        let mut seen = Vec::new();
        for case in all(&params(Some(("k", "v")), true, &["ghcr.io/a/"])) {
            let mut changed = pod();
            (case.change)(&mut changed);
            if matches!(case.want, Want::Denied(_)) {
                assert_ne!(changed, pod(), "{}", case.name);
            }
            assert!(!seen.contains(&case.name), "{} is there twice", case.name);
            seen.push(case.name);
        }
        // run-pods-e2e.sh asks for 40 at least.
        assert_eq!(seen.len(), 57);
    }

    #[test]
    fn the_node_cases_follow_the_parameters_and_the_policy() {
        let count = |node, rule| node_types(&params(node, rule, &[])).len();
        assert_eq!(count(Some(("k", "v")), true), 13);
        assert_eq!(count(Some(("k", "v")), false), 0);
        assert_eq!(count(None, true), 2);
        assert_eq!(count(None, false), 1);
    }

    #[test]
    fn the_words_of_the_claims_and_the_images_of_a_prefix() {
        assert_eq!(claims(&["a".into()]), "claim a");
        assert_eq!(claims(&["a".into(), "b".into()]), "claims a and b");
        assert_eq!(under("ghcr.io/a/"), "ghcr.io/a/tool:1");
        assert_eq!(under("ghcr.io/a/b:"), "ghcr.io/a/b:1");
    }
}
