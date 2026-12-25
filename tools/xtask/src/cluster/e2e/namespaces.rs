//! The kind end-to-end of several watched namespaces (K6b): ONE operator, installed from its chart with two `watchNamespaces`,
//! reconciles the agents of TWO namespaces, with ONE Role and ONE RoleBinding in each and no ClusterRole anywhere. Its registry lists the
//! agents of both. A service id that both namespaces share is listed for NEITHER of them (the registry refuses to guess which one a
//! client means), and the survivor is listed when one of the two is deleted. The release's namespace is deliberately NOT watched.
//!
//! What it does NOT prove:
//!
//! - a real agent (every pod is the stand-in: it answers /healthz and a card and reads nothing), a model, a task, a store.
//! - a THIRD namespace, or one added or removed while the operator runs: the chart's RBAC is rendered at install, and the operator reads
//!   its list at start.
//! - the registry's NetworkPolicy: the curl pod is the one peer it names. That a pod it does NOT name is refused is coder-e2e's check.
//! - the Platform API and the system's orchestrator (chain-e2e's), a real Keycloak, the edge, run pods, CloudNativePG, or more than one
//!   replica of the operator.
//! - that a `Listed` condition of an agent whose id is skipped says anything about the document. This test asserts the document and the
//!   two log lines, not what the status of `chat` claims.
//!
//! It needs kubectl and helm, and a kind cluster that has the operator image (`OPERATOR_IMAGE_*`, by default `operator:smoke`) and the
//! stand-in (`AGENT_IMAGE`, by default `aap-stub:ci`). An AgentConfig has no pull policy, so the operator renders `IfNotPresent` and the
//! kubelet finds the image that kind loaded.

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use super::{
    AGENT_SECRET, AgentValues, POLL, Place, REGISTRY_SECRET, RELEASE, Run, find, gone, items, ok,
    restarts, run_kubectl, secs, stand_in, step, throwaway_cluster, until,
};

/// The Helm release: the operator's pod, its account, the registry and its token, the curl pod.
const OPS: &str = "aap-e2e-ns-ops";
/// Watched, and the primary: the first of watch.namespaces.
const A: &str = "aap-e2e-ns-a";
/// Watched, and not the primary.
const B: &str = "aap-e2e-ns-b";
const ABOUT: &str = "A folder agent of the kind end-to-end of several watched namespaces (K6b).";

pub fn run() -> Result<()> {
    step("1. a throwaway cluster, the tools, and the three namespaces this test works in");
    let context = throwaway_cluster(&["kubectl", "helm"])?;
    ok(format!(
        "kubectl's context is {context}; the release lives in {OPS} and the operator is asked to watch {A} (the primary) and {B}"
    ));
    let mut run = Run::new("namespaces-e2e", OPS)?;
    let values = run.agent_values()?;
    run.go(|| {
        prepare(&run, &values)?;
        let operator = install(&run)?;
        roles(&run)?;
        rights(&run)?;
        one_in_each(&run)?;
        shared_id(&run)?;
        deletions(&run)?;
        own_image(&run)?;
        nothing_leaked(&run, &operator)
    })?;
    println!("\nSeveral-namespaces end-to-end passed");
    Ok(())
}

fn prepare(run: &Run, values: &AgentValues) -> Result<()> {
    step("2. the three namespaces, with this test's label");
    for name in [OPS, A, B] {
        run.ensure_namespace(name)?;
    }
    ok(format!(
        "{OPS} (the release), {A} and {B} (watched) exist and are this test's; a namespace of one of these names without the label is refused"
    ));

    step("3. the CRDs, server-side");
    run.crds(&[
        "agentconfigs",
        "agentservices",
        "modelendpoints",
        "toolproviders",
    ])?;
    ok("the CRDs of the platform the run uses are installed and Established");

    step(
        "4. the registry's token, the agents' Secrets, and the curl pod the registry's policy admits",
    );
    run.home()
        .secret(REGISTRY_SECRET, &[("token", &run.registry_token)])?;
    for name in [A, B] {
        run.at(name).agent_secrets(values)?;
    }
    run.start_reader()?;
    ok(format!(
        "the Secrets hold this run's values, in both watched namespaces, and the curl pod {} is Ready",
        run.reader
    ));
    Ok(())
}

/// The entries of `watch.namespaces` of the operator's file, in order.
fn watched(file: &str) -> Vec<&str> {
    file.lines()
        .skip_while(|line| *line != "  namespaces:")
        .skip(1)
        .map_while(|line| line.strip_prefix("    - "))
        .map(|name| name.trim_matches('"'))
        .collect()
}

/// Installs the chart, and gives the name of the operator's pod.
fn install(run: &Run) -> Result<String> {
    step(&format!(
        "5. the chart, with {A} (the primary) and {B} watched"
    ));
    let namespaces = format!("watchNamespaces={}", json!([A, B]));
    run.install("namespaces.values.yaml", &["--set-json", &namespaces])?;
    let pods = run.ready_pods()?;
    let [pod] = &pods[..] else {
        anyhow::bail!("want one Ready pod of the operator, got {pods:?}");
    };
    let found = run.home().read(&format!("pod/{pod}"))?;
    ensure!(
        restarts(&found) == Some(0),
        "the operator did not read its namespaces cleanly: restarts {:?}",
        restarts(&found)
    );
    let file = run.operator_file()?;
    ensure!(
        file.lines().any(|line| line == "version: 1"),
        "the operator's file has no 'version: 1'"
    );
    ensure!(
        watched(&file) == [A, B],
        "the file watches {:?}, not {A} (the primary) and {B}",
        watched(&file)
    );
    let token = "    file: /var/run/secrets/aap/registry/token";
    ensure!(
        file.lines().any(|line| line == token),
        "the file names no registry token: no registry would be served"
    );
    let container = found["spec"]["containers"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|c| c["name"] == "operator");
    ensure!(
        container.is_some_and(|c| c["args"][0] == "run"),
        "the operator's container does not run the controllers"
    );
    ok(format!(
        "the operator ({pod}) is Ready, did not restart, reads one file that watches {A} (the primary) and {B}, and names the registry's token"
    ));
    Ok(pod.clone())
}

fn roles(run: &Run) -> Result<()> {
    step(&format!(
        "6. one Role and one RoleBinding in {A} and in {B}, and no ClusterRole"
    ));
    let role = format!("role/{RELEASE}");
    let binding = format!("rolebinding/{RELEASE}");
    let account = format!("serviceaccount/{RELEASE}");
    let mut rules = Vec::new();
    for name in [A, B] {
        let place = run.at(name);
        let bound = place.read(&binding)?;
        ensure!(
            bound["roleRef"]
                == json!({"apiGroup": "rbac.authorization.k8s.io", "kind": "Role", "name": RELEASE})
                && bound["subjects"]
                    == json!([{"kind": "ServiceAccount", "name": RELEASE, "namespace": OPS}]),
            "the RoleBinding in {name} does not give the operator's account the Role {RELEASE}: {} {}",
            bound["roleRef"],
            bound["subjects"]
        );
        let found = place.read(&role)?["rules"].clone();
        ensure!(
            !found.to_string().contains("\"secrets\""),
            "the Role in {name} names Secrets, and the operator reads none: {found}"
        );
        rules.push(found);
        ensure!(
            place.find(&account)?.is_none(),
            "the chart made its ServiceAccount in {name}"
        );
    }
    ensure!(
        rules[0] == rules[1],
        "the Roles of {A} and {B} do not have the same rules"
    );
    // The release's namespace is NOT watched.
    for resource in [&role, &binding] {
        ensure!(
            run.home().find(resource)?.is_none(),
            "the chart made {resource} in {OPS}, which is not watched"
        );
    }
    run.home().read(&account)?;
    // Nothing cluster-scoped for the release: by name, and by the label that every object of the release carries.
    for kind in ["clusterrole", "clusterrolebinding"] {
        ensure!(
            find(&[kind, RELEASE])?.is_none(),
            "a {kind} {RELEASE} exists"
        );
        let selector = format!("app.kubernetes.io/instance={RELEASE}");
        let names = run_kubectl(&["get", kind, "-l", &selector, "-o", "name"])?;
        ensure!(
            names.trim().is_empty(),
            "an object of the release is cluster-scoped: {names}"
        );
    }
    ok(format!(
        "one Role and one RoleBinding in each of {A} and {B} (the same rules), none in {OPS}, the account only in {OPS}, and no ClusterRole or ClusterRoleBinding of the release"
    ));
    Ok(())
}

fn rights(run: &Run) -> Result<()> {
    step(
        "7. what the operator's account may do, asked of the API server (kubectl auth can-i --as)",
    );
    run.may(&[
        (&["list", "agentservices", "-n", A], true),
        (&["list", "agentservices", "-n", B], true),
        (&["patch", "agentservices", "-n", B], true),
        (&["create", "deployments.apps", "-n", B], true),
        (&["list", "agentservices", "--all-namespaces"], false),
        (&["list", "agentservices", "-n", OPS], false),
        (&["list", "agentservices", "-n", "kube-system"], false),
        (&["list", "pods", "-n", A], true),
        (&["list", "pods", "--all-namespaces"], false),
        (&["get", "secrets", "-n", A], false),
    ])?;
    ok(format!(
        "list and patch agentservices, make a Deployment and list pods in {A} and {B}; nothing in {OPS}, in kube-system or in every namespace; and no Secret"
    ));
    Ok(())
}

/// The Deployment and the Service of an agent are in this namespace and the operator's, and its one pod runs and is Ready.
fn runs_in(place: Place<'_>, agent: &str) -> Result<()> {
    for resource in [format!("deployment/{agent}"), format!("service/{agent}")] {
        let object = place.read(&resource)?;
        let labels = &object["metadata"]["labels"];
        ensure!(
            labels["app.kubernetes.io/instance"] == agent
                && labels["app.kubernetes.io/managed-by"] == "aap-operator",
            "{resource} in {} is not the operator's object of {agent}: {labels}",
            place.name
        );
        if object["kind"] == "Service" {
            ensure!(
                object["spec"]["ports"][0]["port"] == 8080,
                "{resource} is not on 8080"
            );
        }
    }
    let selector = format!("app.kubernetes.io/instance={agent},app.kubernetes.io/component=agent");
    let pods = pods(place, &selector)?;
    let [pod] = &pods[..] else {
        anyhow::bail!("{agent} has {} pods in {}, not one", pods.len(), place.name);
    };
    ensure!(
        pod["status"]["phase"] == "Running"
            && pod["status"]["containerStatuses"][0]["ready"] == true,
        "the pod of {agent} in {} is not Running and Ready: {}",
        place.name,
        pod["status"]["phase"]
    );
    Ok(())
}

fn pods(place: Place<'_>, selector: &str) -> Result<Vec<Value>> {
    let list = find(&["-n", place.name, "pod", "-l", selector])?.unwrap_or_default();
    Ok(list["items"].as_array().cloned().unwrap_or_default())
}

/// The namespace has nothing of an agent.
fn has_nothing_of(place: Place<'_>, agent: &str) -> Result<()> {
    for kind in ["deployment", "service", "agentservice", "agentconfig"] {
        ensure!(
            place.find(&format!("{kind}/{agent}"))?.is_none(),
            "{} has a {kind} {agent}, which it does not run",
            place.name
        );
    }
    let left = pods(place, &format!("app.kubernetes.io/instance={agent}"))?;
    ensure!(left.is_empty(), "{} has a pod of {agent}", place.name);
    Ok(())
}

fn ready(place: Place<'_>, agent: &str) -> Result<()> {
    let took = place.await_ready(agent)?;
    ok(format!(
        "{agent} is Ready in {} after {}s",
        place.name,
        took.as_secs()
    ));
    Ok(())
}

/// Waits until the registry lists exactly these agents, each with the card URL of its own namespace. They are in the registry's order: by
/// namespace, then name.
fn listed(run: &Run, agents: &[(&str, &str)]) -> Result<Value> {
    let names: Vec<_> = agents.iter().map(|(_, agent)| *agent).collect();
    let url = run.registry_url();
    let what = format!("the registry to list {names:?}");
    let document = until(secs(120), POLL, &what, || run.lists_at(&url, &names))?;
    for (item, (namespace, agent)) in items(&document).zip(agents) {
        let card = format!("http://{agent}.{namespace}.svc:8080/.well-known/agent-card.json");
        ensure!(
            item["href"] == card.as_str(),
            "the registry lists {agent} with the card URL {}, not {card}",
            item["href"]
        );
    }
    Ok(document)
}

fn one_in_each(run: &Run) -> Result<()> {
    let (a, b) = (run.at(A), run.at(B));
    step(&format!(
        "8. alpha in {A} and beta in {B}: both Ready, each in its own namespace"
    ));
    a.folder_agent("alpha", "Alpha", ABOUT, "k6b")?;
    b.folder_agent("beta", "Beta", ABOUT, "k6b")?;
    ready(a, "alpha")?;
    ready(b, "beta")?;
    runs_in(a, "alpha")?;
    runs_in(b, "beta")?;
    has_nothing_of(b, "alpha")?;
    has_nothing_of(a, "beta")?;
    has_nothing_of(run.home(), "alpha")?;
    has_nothing_of(run.home(), "beta")?;
    ok(format!(
        "each agent has its Deployment, its Service and a Ready pod in its OWN namespace, and the other namespace and {OPS} have none of them: one operator, two independent reconciliations"
    ));

    step("9. the registry, from the curl pod");
    let status = run.registry_without_a_token()?;
    ensure!(
        status == 401,
        "the registry answered a request with no token {status}, not 401"
    );
    let document = listed(run, &[(A, "alpha"), (B, "beta")])?;
    let titles: Vec<_> = items(&document).map(|item| &item["title"]).collect();
    ensure!(
        titles == ["Alpha", "Beta"],
        "the registry lists the titles {titles:?}"
    );
    ok(format!(
        "the registry answers 401 without the token and lists alpha (from {A}) and beta (from {B}) with it, each with the card URL and the title of its own namespace"
    ));
    Ok(())
}

fn shared_id(run: &Run) -> Result<()> {
    let (a, b) = (run.at(A), run.at(B));
    step(&format!(
        "10. chat in {A} and in {B}: the registry lists it nowhere"
    ));
    a.folder_agent("chat", "Chat", ABOUT, "k6b")?;
    b.folder_agent("chat", "Chat", ABOUT, "k6b")?;
    ready(a, "chat")?;
    ready(b, "chat")?;
    // A request forces a document, and the log must say that BOTH entries are skipped. "The document does not list chat" is also true of
    // a registry that never saw either of them. The wording is the registry's (crates/registry/src/server.rs).
    let url = run.registry_url();
    until(secs(120), POLL, "the registry to skip both chats", || {
        run.lists_at(&url, &["alpha", "beta"])?;
        let log = operator_log(run)?;
        for namespace in [A, B] {
            let line = format!("{namespace}/chat is not in the registry");
            ensure!(
                log.contains(&line),
                "the log does not say that {namespace}/chat is skipped"
            );
        }
        Ok(())
    })?;
    // Once more, now that both are known to be seen.
    run.lists_at(&url, &["alpha", "beta"])?;
    ok(format!(
        "chat, Ready in both {A} and {B}, is listed NOWHERE: the document lists alpha and beta only, and the operator's log says that neither chat is in the registry"
    ));

    step(&format!(
        "11. the chat of {B} deleted: chat appears, from {A}"
    ));
    delete(b, "chat")?;
    listed(run, &[(A, "alpha"), (A, "chat"), (B, "beta")])?;
    gone(b, "deployment/chat")?;
    ensure!(
        b.find("agentservice/chat")?.is_none(),
        "the chat of {B} is still there"
    );
    still_ready(a, "chat")?;
    ok(format!(
        "the registry lists chat again, with the card URL of {A}; the workload of {B} is gone, and the agent of {A} is Ready"
    ));
    Ok(())
}

fn delete(place: Place<'_>, agent: &str) -> Result<()> {
    place
        .kubectl(&[
            "delete",
            "agentservice",
            agent,
            "--wait=true",
            "--timeout=120s",
        ])
        .map(drop)
}

fn still_ready(place: Place<'_>, agent: &str) -> Result<()> {
    let state = place.read(&format!("agentservice/{agent}"))?["status"]["state"].clone();
    ensure!(
        state == "Ready",
        "{agent} of {} is not Ready any more: {state}",
        place.name
    );
    Ok(())
}

fn deletions(run: &Run) -> Result<()> {
    let (a, b) = (run.at(A), run.at(B));
    step("12. alpha deleted: the registry keeps beta");
    delete(a, "alpha")?;
    listed(run, &[(A, "chat"), (B, "beta")])?;
    gone(a, "deployment/alpha")?;
    still_ready(b, "beta")?;
    runs_in(b, "beta")?;
    ok(format!(
        "alpha is gone from {A} (its Deployment too) and the registry lists chat and beta only, with beta's own card URL: the deletion of one namespace's agent does not disturb the other's"
    ));
    Ok(())
}

/// A bring-your-own A2A image (K11a, AD-054), on the stand-in, which serves its card at the default path and answers /healthz on 8080: one
/// literal variable and one from a Secret, no model, and no environment.image (the harness names the image).
fn own_image(run: &Run) -> Result<()> {
    let a = run.at(A);
    step(&format!(
        "12b. gamma in {A}: harness.type a2a, Ready and listed at its harness's card path"
    ));
    let about = "An image that serves A2A itself, in the kind end-to-end of several watched namespaces (K11a).";
    a.service("gamma", "Gamma", about, "k11a")?;
    a.config(
        "gamma",
        json!({"harness": {"type": "a2a", "a2a": {
            "image": {"ref": stand_in()},
            "env": [
                {"name": "E2E_LITERAL", "value": "from-the-config"},
                {"name": "MODEL_API_KEY", "secretKeyRef": {"name": AGENT_SECRET, "key": "MODEL_API_KEY"}},
            ],
        }}}),
    )?;
    ready(a, "gamma")?;
    runs_in(a, "gamma")?;
    listed(run, &[(A, "chat"), (A, "gamma"), (B, "beta")])?;
    // The operator invents nothing beyond the token that the service named. This is the harness with its DEFAULTS; another port and other
    // paths are in the tests of the domain and of the provider.
    let pod = a.read("deployment/gamma")?["spec"]["template"]["spec"].clone();
    only_its_own(&pod).with_context(|| format!("the pod of gamma: {pod}"))?;
    ok(
        "gamma runs the image's entrypoint with E2E_LITERAL, MODEL_API_KEY (a secretKeyRef) and the service's A2A_BEARER_TOKENS and no other variable, no volume and no sidecar, probes its /healthz, and is in the registry",
    );
    delete(a, "gamma")?;
    listed(run, &[(A, "chat"), (B, "beta")])?;
    gone(a, "deployment/gamma")?;
    ok("gamma deleted: the registry lists chat and beta again and its Deployment is gone");
    Ok(())
}

fn only_its_own(pod: &Value) -> Result<()> {
    let containers = pod["containers"].as_array().map_or(0, Vec::len);
    ensure!(containers == 1, "it has {containers} containers, not one");
    ensure!(pod.get("volumes").is_none(), "it has a volume");
    let container = &pod["containers"][0];
    for key in ["command", "args"] {
        ensure!(
            container.get(key).is_none(),
            "it has {key}: the image's entrypoint must run"
        );
    }
    ensure!(
        container.get("volumeMounts").is_none(),
        "its container mounts a volume"
    );
    let variables: std::collections::BTreeMap<_, _> = container["env"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|variable| Some((variable["name"].as_str()?, variable)))
        .collect();
    ensure!(
        variables
            .keys()
            .eq(["A2A_BEARER_TOKENS", "E2E_LITERAL", "MODEL_API_KEY"].iter()),
        "its variables are not its own two and the service's token"
    );
    ensure!(
        variables["E2E_LITERAL"]["value"] == "from-the-config",
        "the literal variable did not reach it"
    );
    ensure!(
        variables["MODEL_API_KEY"]["valueFrom"]["secretKeyRef"]["key"] == "MODEL_API_KEY",
        "the secret variable is not a secretKeyRef"
    );
    for probe in ["startupProbe", "readinessProbe"] {
        ensure!(
            container[probe]["httpGet"]["path"] == "/healthz",
            "its {probe} does not ask the harness's health path"
        );
    }
    Ok(())
}

/// The log of the one operator.
fn operator_log(run: &Run) -> Result<String> {
    let pods = run.ready_pods()?;
    let pod = pods.first().context("the operator has no Ready pod")?;
    run.operator_log(pod)?
        .with_context(|| format!("the log of {pod} was not read"))
}

fn nothing_leaked(run: &Run, operator: &str) -> Result<()> {
    step("13. no secret value and no token in any answer or log");
    let log = operator_log(run)?;
    // One process reconciled both namespaces from start to finish.
    let pod = run.home().read(&format!("pod/{operator}"))?;
    ensure!(
        restarts(&pod) == Some(0),
        "the operator restarted during the run: {:?}",
        restarts(&pod)
    );
    let bytes = log.len();
    run.holds_no_secret(&[log])?;
    ok(format!(
        "none of the four secret values is in the operator's log ({bytes} bytes) or in the {} bytes of registry answers; the operator did not restart, and its log holds no panic",
        run.seen.borrow().len()
    ));

    step("14. the cleanup, which undoes only what this run made");
    ok(format!(
        "the agents of {A} and {B}, the release in {OPS} and the three labelled namespaces go; the CRDs stay"
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_watched_namespaces_are_read_in_order_and_no_further() {
        let file =
            "version: 1\nwatch:\n  namespaces:\n    - \"a\"\n    - \"b\"\nregistry:\n    - \"c\"\n";
        assert_eq!(watched(file), ["a", "b"]);
        assert!(watched("version: 1\n").is_empty());
    }

    #[test]
    fn a_pod_with_anything_of_the_operators_is_not_its_own() {
        let probe = json!({"httpGet": {"path": "/healthz"}});
        let pod = json!({"containers": [{
            "name": "agent", "startupProbe": probe, "readinessProbe": probe,
            "env": [
                {"name": "MODEL_API_KEY", "valueFrom": {"secretKeyRef": {"name": "s", "key": "MODEL_API_KEY"}}},
                {"name": "E2E_LITERAL", "value": "from-the-config"},
                {"name": "A2A_BEARER_TOKENS", "valueFrom": {"secretKeyRef": {"name": "s", "key": "k"}}},
            ],
        }]});
        only_its_own(&pod).unwrap();
        type Change = fn(&mut Value);
        let changes: [Change; 7] = [
            |pod| pod["volumes"] = json!([]),
            |pod| pod["containers"][0]["args"] = json!(["x"]),
            |pod| pod["containers"][0]["volumeMounts"] = json!([]),
            |pod| pod["containers"][0]["env"][0]["name"] = json!("OTHER"),
            |pod| pod["containers"][0]["env"][1]["value"] = json!("x"),
            |pod| pod["containers"][0]["readinessProbe"] = json!({}),
            |pod| {
                let more = json!([pod["containers"][0], {}]);
                pod["containers"] = more;
            },
        ];
        for (at, change) in changes.iter().enumerate() {
            let mut changed = pod.clone();
            change(&mut changed);
            assert!(only_its_own(&changed).is_err(), "change {at}");
        }
    }
}
