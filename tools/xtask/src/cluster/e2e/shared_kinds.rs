//! The kind end-to-end of the shared kinds (AD-088 to AD-091): ONE operator, installed from its chart with a route provider of kind
//! `ingress`, reconciles ONE agent. The agent reads an AgentEnvironment, a SecurityProfile, a ToolUniverse (which extends another) and an
//! AccessPolicy through its references. A deleted SecurityProfile blocks the service and leaves what runs alone. An AgentRoute makes an
//! Ingress, and takes it away.
//!
//! What it does NOT prove:
//!
//! - a real agent (the pod is the stand-in: it answers /healthz and a card and reads nothing, so no agent reads the file that names the MCP
//!   servers), a model, a task, a store.
//! - that a controller serves the Ingress: the cluster has none. A route of the `none` provider, a public route and a TLS Secret are in the
//!   tests of the route controller.
//! - that the audience of an AccessPolicy reaches Keycloak: the operator lists the service in the policy's `usedBy`, and does no more.
//! - the Platform API (off) and its routes for these kinds (api-e2e's), the registry, run pods, a second namespace or a second replica.
//!
//! It needs kubectl and helm, and a kind cluster that has the operator image (`OPERATOR_IMAGE_*`, by default `operator:smoke`) and the
//! stand-in (`AGENT_IMAGE`, by default `aap-stub:ci`). An AgentEnvironment has no pull policy, so the operator renders `IfNotPresent` and
//! the kubelet finds the image that kind loaded.

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

use super::{
    AgentValues, Place, RELEASE, Run, find, folder, gone, ok, restarts, secs, stand_in, step,
    throwaway_cluster,
};

const NAMESPACE: &str = "aap-e2e-shared";
/// The AgentService and the AgentConfig, and so the Deployment, the Service and the pod.
const AGENT: &str = "sk";
const TITLE: &str = "Shared kinds";
const ABOUT: &str = "An agent of the shared-kinds end-to-end.";
const ENVIRONMENT: &str = "agentenvironment/e2e-env";
const PROFILE: &str = "securityprofile/e2e-strict";
/// The ToolUniverse that the config names, and the one it extends.
const UNIVERSE: &str = "tooluniverse/e2e-review";
const BASE: &str = "tooluniverse/e2e-base";
const POLICY: &str = "accesspolicy/e2e-readers";
const SHARED: [&str; 5] = [ENVIRONMENT, PROFILE, UNIVERSE, BASE, POLICY];
/// The AgentRoute, and so the Ingress.
const ROUTE: &str = "sk-route";
const HOST: &str = "sk.e2e.example.test";
const DOCS: &str = "https://mcp-docs.e2e.invalid/mcp";
const SEARCH: &str = "https://mcp-search.e2e.invalid/mcp";

pub fn run() -> Result<()> {
    step("1. a throwaway cluster, the tools, and the namespace this test works in");
    let context = throwaway_cluster(&["kubectl", "helm"])?;
    ok(format!(
        "kubectl's context is {context}; everything lives in {NAMESPACE}"
    ));
    let mut run = Run::new("shared-kinds-e2e", NAMESPACE)?;
    let values = run.agent_values()?;
    run.go(|| {
        let operator = install(&run, &values)?;
        shared_objects(&run)?;
        let runs = an_agent(&run)?;
        without_its_profile(&run, &runs)?;
        a_route(&run, &runs)?;
        nothing_leaked(&run, &operator)
    })?;
    println!("\nShared-kinds end-to-end passed");
    Ok(())
}

/// The name of an object, from `kind/name`.
fn name_of(resource: &str) -> &str {
    resource.split_once('/').map_or(resource, |(_, name)| name)
}

/// Installs the chart, and gives the name of the operator's pod.
fn install(run: &Run, values: &AgentValues) -> Result<String> {
    step("2. the namespace, with this test's label");
    run.ensure_namespace(NAMESPACE)?;
    ok(format!(
        "{NAMESPACE} exists and is this test's; a namespace of that name without the label is refused"
    ));

    step("3. the CRDs of the platform, server-side");
    run.crds(&[
        "agentconfigs",
        "agentservices",
        "modelendpoints",
        "toolproviders",
        "agentroutes",
        "tooluniverses",
        "accesspolicies",
        "securityprofiles",
        "agentenvironments",
        "agentrevisions",
    ])?;
    ok("the ten CRDs of the platform are installed and Established");

    step("4. the agent's Secrets, and the chart with a route provider of kind ingress");
    run.home().agent_secrets(values)?;
    run.install("shared-kinds.values.yaml", &[])?;
    let pods = run.ready_pods()?;
    let [pod] = &pods[..] else {
        bail!("want one Ready pod of the operator, got {pods:?}");
    };
    did_not_restart(run, pod)?;
    ok(format!("the operator ({pod}) is Ready and did not restart"));
    Ok(pod.clone())
}

fn did_not_restart(run: &Run, pod: &str) -> Result<()> {
    let times = restarts(&run.home().read(&format!("pod/{pod}"))?);
    ensure!(times == Some(0), "the operator restarted: {times:?}");
    Ok(())
}

/// The profile, whose numbers are not the operator's defaults: the same numbers in the pod can only come from it. So are those of the
/// environment below.
fn apply_profile(place: Place<'_>) -> Result<()> {
    place.ours(
        "SecurityProfile",
        name_of(PROFILE),
        json!({
            "title": "Strict, for the shared-kinds end-to-end",
            "runAsUser": 10123, "runAsGroup": 10124, "fsGroup": 10125,
            "runAsNonRoot": true, "privileged": false,
        }),
    )
}

fn shared_objects(run: &Run) -> Result<()> {
    step(
        "5. an AgentEnvironment, a SecurityProfile, two ToolUniverses (one extends the other) and an AccessPolicy are accepted",
    );
    let place = run.home();
    place.ours(
        "AgentEnvironment",
        name_of(ENVIRONMENT),
        json!({
            "image": {"ref": stand_in()},
            "resources": {"requests": {"cpu": "20m", "memory": "32Mi"}, "limits": {"memory": "96Mi"}},
            "terminationGracePeriodSeconds": 17,
        }),
    )?;
    place.ours(
        "ToolUniverse",
        name_of(BASE),
        json!({"mcpServers": {"docs": {"url": DOCS}}}),
    )?;
    place.ours(
        "ToolUniverse",
        name_of(UNIVERSE),
        json!({"extends": [{"name": name_of(BASE)}], "mcpServers": {"search": {"url": SEARCH}}}),
    )?;
    place.ours(
        "AccessPolicy",
        name_of(POLICY),
        json!({"title": "Readers of the shared-kinds end-to-end", "audience": ["agent.use:e2e"]}),
    )?;
    apply_profile(place)?;
    // The API server took them, which is the schema's verdict. This is the controller's.
    for resource in SHARED {
        place.await_object(resource, secs(120), "to be Accepted", |object| {
            statuses(object, &["Accepted"]) == ["True"]
        })?;
    }
    ok("the operator says Accepted=True of each of the five");
    Ok(())
}

/// The statuses of the conditions of these types.
fn statuses<'a>(object: &'a Value, types: &[&str]) -> Vec<&'a Value> {
    object["status"]["conditions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|condition| types.iter().any(|name| condition["type"] == *name))
        .map(|condition| &condition["status"])
        .collect()
}

/// Waits until a shared object lists the service, and only it.
fn used(place: Place<'_>, resource: &str) -> Result<()> {
    let what = format!("to list {AGENT} in status.usedBy");
    place
        .await_object(resource, secs(120), &what, |object| {
            object["status"]["usedBy"] == json!([AGENT])
        })
        .map(drop)
}

/// The workload of the agent: the uid of its Deployment and those of its pods.
#[derive(PartialEq, Debug)]
struct Workload {
    deployment: Value,
    pods: Vec<Value>,
}

impl Workload {
    fn read(place: Place<'_>) -> Result<Self> {
        let selector =
            format!("app.kubernetes.io/instance={AGENT},app.kubernetes.io/component=agent");
        let pods = find(&["-n", place.name, "pod", "-l", &selector])?.unwrap_or_default();
        let pods = pods["items"].as_array().into_iter().flatten();
        Ok(Self {
            deployment: place.read(&format!("deployment/{AGENT}"))?["metadata"]["uid"].clone(),
            pods: pods.map(|pod| pod["metadata"]["uid"].clone()).collect(),
        })
    }

    /// The same Deployment and the same pod still run.
    fn still_runs(&self, place: Place<'_>, when: &str) -> Result<()> {
        let now = Self::read(place)?;
        ensure!(
            now == *self,
            "the workload of {AGENT} was replaced {when}: {self:?}, now {now:?}"
        );
        let ready = place.read(&format!("deployment/{AGENT}"))?["status"]["readyReplicas"].clone();
        ensure!(
            ready == 1,
            "the Deployment of {AGENT} is not ready {when}: {ready}"
        );
        Ok(())
    }
}

fn an_agent(run: &Run) -> Result<Workload> {
    step(
        "6. an AgentConfig and an AgentService that name them are Ready, and the workload carries what they say",
    );
    let place = run.home();
    let mut service = place.service_spec(AGENT, TITLE, ABOUT, "shared-kinds");
    service["authorization"] = json!({"policyRef": {"name": name_of(POLICY)}});
    place.ours("AgentService", AGENT, service)?;
    let mut config = folder(AGENT, TITLE, ABOUT);
    config["environmentRef"] = json!({"name": name_of(ENVIRONMENT)});
    config["securityRef"] = json!({"name": name_of(PROFILE)});
    config["toolUniverseRef"] = json!({"name": name_of(UNIVERSE)});
    place.ours("AgentConfig", AGENT, config)?;
    let took = place.await_ready(AGENT)?;
    ok(format!(
        "{AGENT} is Ready after {}s, with its four conditions True",
        took.as_secs()
    ));

    let pod = place.read(&format!("deployment/{AGENT}"))?["spec"]["template"]["spec"].clone();
    carries_what_they_say(&pod, &stand_in())
        .with_context(|| format!("the pod of {AGENT}: {pod}"))?;
    let map = place.read(&format!("configmap/{}", mcp_map(&pod)?))?;
    let file = map["data"]["mcp.json"].as_str().unwrap_or_default();
    ensure!(
        servers(file)? == [("docs", DOCS), ("search", SEARCH)].map(|(k, v)| (k.into(), v.into())),
        "the MCP file does not hold exactly the server of the ToolUniverse and the one of its parent: {file}"
    );
    ok(
        "the Deployment has the image, the resources and the termination grace of the environment, the three numbers of the profile, and an MCP file with the servers docs (the parent's) and search (the child's)",
    );
    for resource in SHARED {
        used(place, resource)?;
    }
    ok(format!(
        "status.usedBy of all five, the parent universe included, is [{AGENT}]"
    ));
    let runs = Workload::read(place)?;
    ensure!(
        runs.deployment.is_string() && runs.pods.len() == 1,
        "{AGENT} does not run as one Deployment and one pod: {runs:?}"
    );
    Ok(runs)
}

fn carries_what_they_say(pod: &Value, image: &str) -> Result<()> {
    let container = &pod["containers"][0];
    ensure!(
        container["image"] == image,
        "the image is not the environment's"
    );
    let resources = &container["resources"];
    ensure!(
        resources["requests"] == json!({"cpu": "20m", "memory": "32Mi"})
            && resources["limits"]["memory"] == "96Mi",
        "the resources are not the environment's"
    );
    ensure!(
        pod["terminationGracePeriodSeconds"] == 17,
        "the termination grace is not the environment's"
    );
    for (key, want) in [
        ("runAsUser", json!(10123)),
        ("runAsGroup", json!(10124)),
        ("fsGroup", json!(10125)),
        ("runAsNonRoot", json!(true)),
    ] {
        ensure!(
            pod["securityContext"][key] == want,
            "{key} is not the profile's"
        );
    }
    let security = &container["securityContext"];
    ensure!(
        security["privileged"] != true && security["capabilities"]["drop"] == json!(["ALL"]),
        "the container is not unprivileged with every capability dropped"
    );
    let told: Vec<_> = container["env"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|variable| variable["name"] == "ADAM_EXTRA_MCP_FILE")
        .map(|variable| &variable["value"])
        .collect();
    ensure!(
        told == ["/etc/adam/extra-mcp/mcp.json"],
        "the container is not told where the MCP file is"
    );
    Ok(())
}

/// The ConfigMap with the MCP file that the pod mounts.
fn mcp_map(pod: &Value) -> Result<&str> {
    pod["volumes"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|volume| volume["name"] == "extra-mcp")
        .and_then(|volume| volume["configMap"]["name"].as_str())
        .context("the pod mounts no extra-mcp volume from a ConfigMap")
}

/// The names and the URLs of an MCP file, by name.
fn servers(file: &str) -> Result<Vec<(String, Value)>> {
    let file: Value = serde_json::from_str(file).context("the MCP file is not JSON")?;
    let servers = file["mcpServers"]
        .as_object()
        .context("the MCP file has no mcpServers")?;
    let mut servers: Vec<_> = servers
        .iter()
        .map(|(name, server)| (name.clone(), server["url"].clone()))
        .collect();
    servers.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(servers)
}

/// The service is blocked, and its one ConfigResolved condition says that the profile is what is missing.
fn blocked_by_the_profile(service: &Value) -> bool {
    let conditions = service["status"]["conditions"].as_array();
    let resolved: Vec<_> = conditions
        .into_iter()
        .flatten()
        .filter(|condition| condition["type"] == "ConfigResolved")
        .collect();
    let [resolved] = &resolved[..] else {
        return false;
    };
    let message = resolved["message"].as_str().unwrap_or_default();
    service["status"]["state"] == "Blocked"
        && resolved["status"] == "False"
        && message.contains("SecurityProfile")
        && message.contains(name_of(PROFILE))
}

fn without_its_profile(run: &Run, runs: &Workload) -> Result<()> {
    step(
        "7. the SecurityProfile deleted: the service is blocked and what runs is left alone; made again: it is unblocked",
    );
    let place = run.home();
    let service = format!("agentservice/{AGENT}");
    place.kubectl(&["delete", PROFILE, "--wait=true", "--timeout=60s"])?;
    let found = place.await_object(
        &service,
        secs(120),
        "to be Blocked, with ConfigResolved False naming the profile",
        blocked_by_the_profile,
    )?;
    ensure!(
        found["metadata"].get("deletionTimestamp").is_none(),
        "the AgentService is being deleted"
    );
    runs.still_runs(place, "while the service was blocked")?;
    ok(format!(
        "{AGENT} is Blocked, ConfigResolved is False and names the profile, and the first Deployment and the first pod still run"
    ));

    apply_profile(place)?;
    place.await_object(&service, secs(180), "to be Ready again", |service| {
        service["status"]["state"] == "Ready" && statuses(service, &["ConfigResolved"]) == ["True"]
    })?;
    runs.still_runs(place, "by the unblocking")?;
    used(place, PROFILE)?;
    ok(format!(
        "with the profile made again, {AGENT} is Ready on the same Deployment and pod, and the profile lists it"
    ));
    Ok(())
}

fn a_route(run: &Run, runs: &Workload) -> Result<()> {
    step(
        "8. an AgentRoute with the ingress provider makes an Ingress; deleted, it takes the Ingress with it",
    );
    let place = run.home();
    let (route, ingress) = (format!("agentroute/{ROUTE}"), format!("ingress/{ROUTE}"));
    place.ours(
        "AgentRoute",
        ROUTE,
        json!({"agentRef": {"name": AGENT}, "hostnames": [HOST], "providerRef": {"name": "web"}}),
    )?;
    let made = place.await_object(
        &route,
        secs(120),
        "to be Accepted and Programmed",
        |route| statuses(route, &["Accepted", "Programmed"]) == ["True", "True"],
    )?;
    let object = place.await_object(&ingress, secs(60), "to exist", |_| true)?;
    is_the_routes(&object, &made["metadata"]["uid"]).with_context(|| {
        format!(
            "the Ingress {ROUTE}: {} {}",
            object["metadata"], object["spec"]
        )
    })?;
    runs.still_runs(place, "by the route")?;
    ok(format!(
        "the route is Accepted and Programmed, and its Ingress sends {HOST} to the Service {AGENT}, with the provider's class and label and the route as its owner"
    ));

    place.kubectl(&["delete", &route, "--wait=true", "--timeout=60s"])?;
    gone(place, &ingress)?;
    runs.still_runs(place, "by the deletion of the route")?;
    let state = place.read(&format!("agentservice/{AGENT}"))?["status"]["state"].clone();
    ensure!(
        state == "Ready",
        "{AGENT} is {state} after its route was deleted, not Ready"
    );
    ok(format!(
        "the route deleted: the Ingress is gone, and {AGENT} is Ready with the same Deployment"
    ));
    Ok(())
}

fn is_the_routes(ingress: &Value, route_uid: &Value) -> Result<()> {
    let backends: Vec<_> = ingress["spec"]["rules"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|rule| rule["host"] == HOST)
        .flat_map(|rule| rule["http"]["paths"].as_array().into_iter().flatten())
        .map(|path| &path["backend"]["service"]["name"])
        .collect();
    ensure!(
        backends == [AGENT],
        "it does not route the hostname to the agent's Service"
    );
    ensure!(
        ingress["spec"]["ingressClassName"] == "aap-e2e-no-controller",
        "its class is not the provider's"
    );
    let owners: Vec<_> = ingress["metadata"]["ownerReferences"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|owner| owner["kind"] == "AgentRoute")
        .map(|owner| &owner["uid"])
        .collect();
    ensure!(owners == [route_uid], "the route does not own it");
    ensure!(
        ingress["metadata"]["labels"]["app.kubernetes.io/managed-by"] == "aap-route",
        "it is not the route provider's"
    );
    Ok(())
}

fn nothing_leaked(run: &Run, operator: &str) -> Result<()> {
    step("9. no secret value in the operator's log, and no panic");
    let log = run
        .operator_log(operator)?
        .with_context(|| format!("the log of {operator} was not read"))?;
    did_not_restart(run, operator)?;
    ensure!(
        !run.holds_a_secret(&log),
        "a secret value (the model's key, the A2A bearer or the ledger's URI) is in the operator's log"
    );
    ok(format!(
        "none of the three secret values is in the operator's log ({} bytes), which holds no panic, and {RELEASE} did not restart",
        log.len()
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A change of a JSON value at a path, which must then be refused.
    fn each_change_is_refused(
        good: &Value,
        changes: &[(&str, Value)],
        accepted: impl Fn(&Value) -> bool,
    ) {
        assert!(accepted(good));
        for (path, value) in changes {
            let mut changed = good.clone();
            *changed.pointer_mut(path).expect(path) = value.clone();
            assert!(!accepted(&changed), "{path}");
        }
    }

    #[test]
    fn a_pod_without_what_the_objects_say_is_refused() {
        let pod = json!({
            "terminationGracePeriodSeconds": 17,
            "securityContext": {"runAsUser": 10123, "runAsGroup": 10124, "fsGroup": 10125, "runAsNonRoot": true},
            "containers": [{
                "image": "i",
                "resources": {"requests": {"cpu": "20m", "memory": "32Mi"}, "limits": {"memory": "96Mi"}},
                "securityContext": {"privileged": false, "capabilities": {"drop": ["ALL"]}},
                "env": [{"name": "ADAM_EXTRA_MCP_FILE", "value": "/etc/adam/extra-mcp/mcp.json"}],
            }],
        });
        each_change_is_refused(
            &pod,
            &[
                ("/terminationGracePeriodSeconds", json!(30)),
                ("/securityContext/runAsUser", json!(0)),
                ("/securityContext/runAsGroup", json!(0)),
                ("/securityContext/fsGroup", json!(0)),
                ("/securityContext/runAsNonRoot", json!(false)),
                ("/containers/0/image", json!("j")),
                ("/containers/0/resources/requests/cpu", json!("1")),
                ("/containers/0/resources/limits/memory", json!("1Gi")),
                ("/containers/0/securityContext/privileged", json!(true)),
                ("/containers/0/securityContext/capabilities/drop", json!([])),
                ("/containers/0/env", json!([])),
            ],
            |pod| carries_what_they_say(pod, "i").is_ok(),
        );
    }

    #[test]
    fn a_service_blocked_by_something_else_is_not_blocked_by_the_profile() {
        let service = json!({"status": {"state": "Blocked", "conditions": [
            {"type": "ConfigResolved", "status": "False", "message": "no SecurityProfile e2e-strict"},
        ]}});
        each_change_is_refused(
            &service,
            &[
                ("/status/state", json!("Ready")),
                ("/status/conditions/0/status", json!("True")),
                (
                    "/status/conditions/0/message",
                    json!("no AgentEnvironment e2e-env"),
                ),
                ("/status/conditions/0/type", json!("Ready")),
            ],
            blocked_by_the_profile,
        );
    }

    #[test]
    fn an_ingress_of_another_route_or_service_is_refused() {
        let ingress = json!({
            "metadata": {
                "labels": {"app.kubernetes.io/managed-by": "aap-route"},
                "ownerReferences": [{"kind": "AgentRoute", "uid": "u"}],
            },
            "spec": {
                "ingressClassName": "aap-e2e-no-controller",
                "rules": [{"host": HOST, "http": {"paths": [{"backend": {"service": {"name": AGENT}}}]}}],
            },
        });
        each_change_is_refused(
            &ingress,
            &[
                ("/metadata/labels", json!({})),
                ("/metadata/ownerReferences/0/uid", json!("v")),
                ("/spec/ingressClassName", json!("nginx")),
                ("/spec/rules/0/host", json!("other")),
                (
                    "/spec/rules/0/http/paths/0/backend/service/name",
                    json!("other"),
                ),
            ],
            |ingress| is_the_routes(ingress, &json!("u")).is_ok(),
        );
    }

    #[test]
    fn the_servers_come_by_name() {
        let file = r#"{"mcpServers": {"b": {"url": "2"}, "a": {"url": "1"}}}"#;
        let want = [("a".to_string(), json!("1")), ("b".to_string(), json!("2"))];
        assert_eq!(servers(file).unwrap(), want);
        assert!(servers("{}").is_err());
    }
}
