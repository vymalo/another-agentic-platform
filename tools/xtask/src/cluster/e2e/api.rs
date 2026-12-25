//! The kind end-to-end of the Platform API (D7b2): the API, installed from the operator's chart with `api.enabled`, creates a folder agent
//! through its REST interface. The operator makes it Ready, and the API lists it, reads it, exports it, refuses what it must and deletes
//! it. A tool provider (K3b, `tools`) and `aapctl` (K9b-1, `aapctl`) go through the same API.
//!
//! The issuer of the tokens and the MCP server are programs of the workspace on this machine, which the pods reach at its address on
//! kind's network. The API is called through a port-forward, and from two pods: one that its NetworkPolicy names, one that it does not.
//!
//! What it does NOT prove: a real Keycloak (the issuer is the testkit's: RS256, a flat roles claim), the edge (TLS, a JWT check, rate
//! limits), a NetworkPolicy on a plugin that enforces none, `preStop.sleep` and a rolling update under load, a real agent image (the
//! stand-in answers /healthz), CloudNativePG, and any browser (CORS). deploy/operator/tests/e2e/README.md says what each step shows.
//!
//! It needs kubectl, helm, curl and docker (the last for this machine's address, unless `AAP_TEST_HOST_ADDR` gives it), and a kind cluster
//! that has the images: `OPERATOR_IMAGE_*` (by default `operator:smoke`), `API_IMAGE_*` (by default `api:smoke`) and the stand-in
//! (`aap-stub:ci`). `TEST_ISSUER_BIN`, `TEST_MCP_BIN` and `AAPCTL_BIN` name the three programs; one that is not named is built.
//! `AAP_E2E_CNI_MAY_IGNORE_POLICIES=1` is for a cluster whose network plugin has no NetworkPolicies: a pod that gets through is then a
//! warning.

mod aapctl;
mod tools;

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use super::client::{Issuer, Service, When};
use super::platform_api::{
    self, API, MODEL, MODEL_KEY, MODEL_SECRET, MODELER, NOBODY, PICK, READ, READER, ROLES_CLAIM,
    WRITE, WRITER, absent, is_the_dashboards, model_form, model_path, runs, until_listed_ready,
};
use super::{
    POLL, Run, condition, find, head, host_address, list, ok, random, secs, setting, stand_in,
    step, throwaway_cluster, until,
};

const NAMESPACE: &str = "aap-e2e-api";
const AUDIENCE: &str = "aap-e2e-api";
const AGENT: &str = "e2e-chat";
/// The `ExternalSecret` of api-offer.yaml, which offers the model's key.
const OFFER: &str = "e2e-agent-models-es";

pub fn run() -> Result<()> {
    step("0. what the test needs");
    let context = throwaway_cluster(&["kubectl", "helm", "curl"])?;
    let host = host_address()?;
    ok(format!(
        "kubectl's context is {context}; everything lives in {NAMESPACE}, and pods reach this machine at {host}"
    ));
    let run = Run::new("api-e2e", NAMESPACE)?;
    let aapctl = aapctl::program()?;
    run.go(|| {
        let issuer = Issuer::start(&run, &host, AUDIENCE, ROLES_CLAIM)?;
        let mcp = tools::Server::start(&run, &host)?;
        let test = || {
            let pods = pods(&run, &issuer)?;
            install(&run, &issuer, &mcp, &host)?;
            let api = Service::forward(&run, &issuer, API)?;
            let test = Test {
                run: &run,
                api,
                pods,
            };
            test.people()?;
            step("4. a model endpoint, then a folder agent, created through the API");
            let tag = platform_api::create_model(&run, &test.api)?;
            test.create()?;
            let old = test.ready()?;
            test.exports()?;
            test.events()?;
            test.the_model_in_use(&tag)?;
            test.replace(&old)?;
            test.delete()?;
            tools::run(&test, &mcp)?;
            aapctl::run(&test, &aapctl)?;
            test.policy()?;
            test.nothing_leaked()
        };
        test().inspect_err(|_| platform_api::diagnostics(&run, &issuer))
    })?;
    println!("\nPlatform API end-to-end passed");
    Ok(())
}

/// The two pods that ask from inside the cluster. A pod of an earlier run may still be there: the names are this run's.
struct Pods {
    /// The API's NetworkPolicy names this one.
    client: String,
    stranger: String,
}

fn pods(run: &Run, issuer: &Issuer) -> Result<Pods> {
    step("1. the CRDs, and what runs on this machine");
    platform_api::crds(run)?;
    let id = random(3)?;
    let pods = Pods {
        client: format!("curl-{id}"),
        stranger: format!("stranger-{id}"),
    };
    run.start_curl(&pods.client, &["aap-e2e/client=true"])?;
    run.start_curl(&pods.stranger, &[])?;
    platform_api::reaches_the_issuer(run, issuer, &pods.client)?;
    Ok(pods)
}

fn install(run: &Run, issuer: &Issuer, mcp: &tools::Server, host: &str) -> Result<()> {
    step("2. the Secrets, the offer, and the chart with the API on");
    let home = run.home();
    let key = run.hide(format!("e2e-secret-{}", random(16)?));
    platform_api::secrets(run, AGENT, &[(MODEL_KEY, &key)], "api-offer.yaml")?;
    let port = issuer.port()?;
    let mut values = platform_api::values(NAMESPACE, AUDIENCE, host, &issuer.url, port);
    // A peer turns the probe on: the operator reaches the MCP server through exactly this one.
    values["toolProbe"] = json!({"to": platform_api::peer(host), "ports": [mcp.port]});
    let values = platform_api::values_file(run, &values)?;
    run.install("api.values.yaml", &["-f", &values])?;
    let deployment = home.read(&format!("deployment/{API}"))?;
    ensure!(
        deployment["status"]["readyReplicas"] == 1,
        "the API has no Ready replica"
    );
    let component = "app.kubernetes.io/component=api";
    let pods = find(&["-n", NAMESPACE, "pod", "-l", component])?.unwrap_or_default();
    the_pod_is_locked(&pods["items"][0])?;
    ok(
        "the operator and the API are Ready; the API's pod runs as 65532 on a read-only root file system, did not restart, and has its preStop sleep",
    );
    rights(run)?;
    let policy = home.read(&format!("networkpolicy/{API}"))?;
    ensure!(
        admits(&policy, &format!("{host}/32"), port),
        "the API's NetworkPolicy has no egress rule for the issuer alone at {host}:{port}: {}",
        policy["spec"]["egress"]
    );
    ok(format!(
        "the API's NetworkPolicy has one address, {host}/32, on port {port}, for the issuer"
    ));
    Ok(())
}

fn the_pod_is_locked(pod: &Value) -> Result<()> {
    let (spec, status) = (&pod["spec"], &pod["status"]["containerStatuses"][0]);
    let container = &spec["containers"][0];
    for (what, found, want) in [
        (
            "runAsUser",
            &spec["securityContext"]["runAsUser"],
            json!(65532),
        ),
        (
            "readOnlyRootFilesystem",
            &container["securityContext"]["readOnlyRootFilesystem"],
            json!(true),
        ),
        (
            "lifecycle.preStop.sleep.seconds",
            &container["lifecycle"]["preStop"]["sleep"]["seconds"],
            json!(5),
        ),
        ("ready", &status["ready"], json!(true)),
        ("restartCount", &status["restartCount"], json!(0)),
    ] {
        ensure!(
            *found == want,
            "{what} of the API's pod is {found}, not {want}"
        );
    }
    Ok(())
}

/// Whether the egress rules name this address and no other, and one of them the port.
fn admits(policy: &Value, address: &str, port: u16) -> bool {
    let rules = || list(&policy["spec"]["egress"]);
    let addresses: Vec<_> = rules()
        .flat_map(|rule| list(&rule["to"]))
        .filter_map(|peer| peer.get("ipBlock"))
        .map(|block| &block["cidr"])
        .collect();
    addresses == [address]
        && rules()
            .flat_map(|rule| list(&rule["ports"]))
            .any(|found| found["port"] == port)
}

/// What the Role allows, asked of the API server as the API's account: crates/objects-kubernetes/tests/rbac.yaml.
fn rights(run: &Run) -> Result<()> {
    const SERVICES: &str = "agentservices.agents.vymalo.com";
    const OFFERS: &str = "externalsecrets.external-secrets.io";
    run.account_may(
        API,
        &[
            (&["create", SERVICES], true),
            (&["get", SERVICES], true),
            (&["list", SERVICES], true),
            (&["patch", SERVICES], true),
            (&["delete", SERVICES], true),
            (&["create", "agentconfigs.agents.vymalo.com"], true),
            (&["patch", "modelendpoints.agents.vymalo.com"], true),
            (&["delete", "toolproviders.agents.vymalo.com"], true),
            (&["list", OFFERS], true),
            (&["get", "secrets"], false),
            (&["list", "secrets"], false),
            (&["create", "secrets"], false),
            (&["get", OFFERS], false),
            (&["watch", SERVICES], false),
            (&["update", SERVICES], false),
            (&["patch", SERVICES, "--subresource=status"], false),
            (&["patch", SERVICES, "--subresource=finalizers"], false),
            (&["create", "deployments.apps"], false),
            (&["create", "statefulsets.apps"], false),
            (&["create", "pods"], false),
            (&["delete", "pods"], false),
            (&["create", "networkpolicies.networking.k8s.io"], false),
            (&["create", "clusterroles.rbac.authorization.k8s.io"], false),
            (&["list", SERVICES, "-n", "kube-system"], false),
            (&["list", SERVICES, "--all-namespaces"], false),
        ],
    )?;
    ok(format!(
        "the API's account has the Role's rights and none on Secrets, none on workloads, none outside {NAMESPACE}"
    ));
    Ok(())
}

fn agent_path() -> String {
    format!("/v1/agents/{AGENT}")
}

/// The form of the folder agent.
fn agent_form(title: &str) -> Value {
    let instructions = format!(
        "---\nname: {AGENT}\ndescription: A stand-in.\ncard:\n  name: {AGENT}\n---\nYou are {AGENT}.\n"
    );
    json!({
        "name": AGENT,
        "title": title,
        "description": "An agent made through the Platform API in the kind end-to-end.",
        "tags": ["e2e"],
        "model": {"endpoint": MODEL, "model": "e2e-model"},
        "image": stand_in(),
        "audience": [format!("agent.use:{AGENT}")],
        "agent": {"kind": "folder", "files": {"instructions.md": instructions}},
    })
}

struct Test<'a> {
    run: &'a Run,
    api: Service<'a>,
    pods: Pods,
}

impl Test<'_> {
    /// The title that the cluster has for the agent.
    fn is_titled(&self, title: &str, what: &str) -> Result<()> {
        let agent = self.run.home().read(&format!("agentservice/{AGENT}"))?;
        let found = &agent["spec"]["registry"]["title"];
        ensure!(found == title, "{what}: the agent's title is {found}");
        Ok(())
    }

    fn people(&self) -> Result<()> {
        step("3. the API, through a port-forward, with tokens of the issuer");
        let api = &self.api;
        let me = "/v1/me";
        let none = api.call(None, "GET", me, When::Unsaid, None)?;
        ensure!(
            none.header("www-authenticate").is_some(),
            "a 401 carries no WWW-Authenticate"
        );
        none.problem(401, "missing-token", "no token")?;
        api.call(Some("not-a-token"), "GET", me, When::Unsaid, None)?
            .problem(401, "invalid-token", "a token that is not one")?;
        for (person, want) in [(NOBODY, json!([])), (READER, json!([READ]))] {
            let found = api.get(person, me)?.expect(200, me)?.json()?;
            ensure!(
                found["permissions"] == want,
                "{me} of {} says {found}",
                person.0
            );
        }
        api.get(NOBODY, "/v1/agents")?
            .lacks(READ, "the list with no permission")?;
        let info = api.get(READER, "/v1/info")?.expect(200, "/v1/info")?;
        let info = info.json()?;
        ensure!(
            info["namespace"] == NAMESPACE && info["offerLabel"] == "agents.vymalo.com/offer",
            "/v1/info says {info}"
        );
        self.lists_nothing("the cluster has agents that the test did not make")?;
        let keys = "/v1/secret-keys";
        api.get(READER, keys)?
            .lacks(PICK, "the offered keys without the permission")?;
        let offered = api.get(("picker", PICK), keys)?.expect(200, keys)?.json()?;
        let ours = list(&offered["keys"])
            .filter(|key| {
                key["secret"] == MODEL_SECRET
                    && key["key"] == MODEL_KEY
                    && key["externalSecret"] == OFFER
            })
            .count();
        ensure!(
            ours == 1,
            "the ExternalSecret's key is not offered: {offered}"
        );
        ok(
            "401 without a valid token, 403 naming the permission, /v1/me and /v1/info; the key of the ExternalSecret is offered, with no right on Secrets",
        );
        Ok(())
    }

    fn lists_nothing(&self, otherwise: &str) -> Result<()> {
        let agents = self
            .api
            .get(READER, "/v1/agents")?
            .expect(200, "the list")?;
        let agents = agents.json()?;
        ensure!(agents["agents"] == json!([]), "{otherwise}: {agents}");
        Ok(())
    }

    fn create(&self) -> Result<()> {
        let (api, path) = (&self.api, agent_path());
        let form = agent_form("E2E chat");
        let resource = format!("agentservice/{AGENT}");
        api.put(WRITER, &path, When::Unsaid, &form)?.problem(
            428,
            "precondition-required",
            "a write with no precondition",
        )?;
        api.put(READER, &path, When::New, &form)?
            .lacks(WRITE, "a write by a reader")?;
        let mut elsewhere = form.clone();
        elsewhere["image"] = json!("evil.example/agent:1");
        let refused = api.put(WRITER, &path, When::New, &elsewhere)?.problem(
            422,
            "validation",
            "an image of a foreign registry",
        )?;
        ensure!(
            list(&refused["errors"])
                .filter(|error| error["field"] == "image")
                .count()
                == 1,
            "the 422 does not name the field image: {refused}"
        );
        absent(self.run, &resource, "a refused write created the agent")?;
        ok(format!(
            "no precondition is 428, a reader is 403 naming {WRITE}, an image from evil.example is 422 on the field image: nothing was written"
        ));

        let made = api
            .put(WRITER, &path, When::New, &form)?
            .expect(201, "create the agent")?;
        made.etag()?;
        ensure!(
            made.header("location") == Some(&*path),
            "the Location is {:?}",
            made.header("location")
        );
        ensure!(
            made.json()?["managedBy"] == "dashboard",
            "the created agent is not the dashboard's"
        );
        is_the_dashboards(self.run, &resource)?;
        let service = find(&["-n", NAMESPACE, &resource, "--show-managed-fields"])?;
        let service = service.context("the AgentService is not there")?;
        ensure!(
            list(&service["metadata"]["managedFields"])
                .any(|field| field["manager"] == "agents.vymalo.com/dashboard"),
            "the API's field manager owns nothing of the AgentService"
        );
        let config = is_the_dashboards(self.run, &format!("agentconfig/{AGENT}"))?;
        ensure!(
            config["spec"]["model"]["endpointRef"]["name"] == MODEL
                && config["spec"]["environment"]["image"]["ref"] == stand_in(),
            "the AgentConfig does not name the model by reference, or does not pin the image: {}",
            config["spec"]
        );
        api.put(WRITER, &path, When::New, &form)?.problem(
            409,
            "already-exists",
            "a second create",
        )?;
        ok(
            "the agent is created (201, Location, ETag) under the dashboard's field manager and label, the model by reference; a second create is 409",
        );
        Ok(())
    }

    /// Waits for the agent, and gives an ETag that the operator or a write makes old.
    fn ready(&self) -> Result<String> {
        step("5. the operator makes it Ready, and the API lists and reads it");
        let row = until_listed_ready(&self.api, AGENT)?;
        for (field, want) in [
            ("kind", json!("folder")),
            ("managedBy", json!("dashboard")),
            ("title", json!("E2E chat")),
            ("deleting", json!(false)),
            ("suspend", json!(false)),
            ("tags", json!(["e2e"])),
            ("audience", json!([format!("agent.use:{AGENT}")])),
        ] {
            ensure!(row[field] == want, "{field} is not {want} in {row}");
        }
        ensure!(
            row["configDigest"].is_string(),
            "the row has no configDigest: {row}"
        );
        let conditions = ["ConfigResolved", "StoreReady", "RuntimeReady", "Ready"];
        runs(self.run, AGENT, &conditions, &self.pods.client)?;
        ok(
            "the agent is listed as ready, and the cluster agrees: four conditions True, its Deployment Available on the stand-in, its card answered through the Service",
        );

        let (agent, tag) = self.api.now(READER, &agent_path())?;
        let form = &agent["representation"]["form"]["form"];
        ensure!(
            agent["name"] == AGENT
                && agent["state"] == "ready"
                && form["title"] == "E2E chat"
                && form["model"]["endpoint"] == MODEL
                && agent["status"]["state"] == "Ready"
                && agent.get("configStatus").is_some(),
            "the detail is not the agent: {agent}"
        );
        Ok(tag)
    }

    /// The YAML, and the OpenAPI document.
    fn exports(&self) -> Result<()> {
        let api = &self.api;
        let yaml = api
            .get(READER, &format!("{}/yaml", agent_path()))?
            .expect(200, "the YAML")?;
        ensure!(
            yaml.header("content-type") == Some("application/yaml"),
            "the YAML's content type is {:?}",
            yaml.header("content-type")
        );
        for want in ["kind: AgentConfig", "kind: AgentService", MODEL] {
            ensure!(yaml.body.contains(want), "the YAML does not hold '{want}'");
        }
        for lack in ["status:", "managedFields", "resourceVersion"] {
            ensure!(!yaml.body.contains(lack), "the YAML holds '{lack}'");
        }
        ensure!(
            !self.run.holds_a_secret(&yaml.body),
            "the YAML holds a secret value"
        );
        let path = "/v1/openapi.json";
        let document = api.get(READER, path)?.expect(200, path)?.json()?;
        ensure!(
            document["openapi"] == "3.1.0"
                && document["paths"]["/v1/agents/{name}/events"]["get"]["x-permission"] == READ,
            "the OpenAPI document does not describe the events"
        );
        api.get(NOBODY, path)?.lacks(READ, "the OpenAPI document")?;
        ok(
            "the detail holds the form and the status; the YAML has both objects and neither a status nor a managed field nor a value; the OpenAPI document is served",
        );
        Ok(())
    }

    /// The Events of the agent's objects (K8). A rollout always leaves some, and the API server writes one a moment after the object
    /// changes.
    fn events(&self) -> Result<()> {
        let (api, path) = (&self.api, format!("{}/events", agent_path()));
        until(secs(60), POLL, "the events of the agent", || {
            let found = api.get(READER, &path)?.expect(200, "the events")?.json()?;
            are_events_of(AGENT, &found).with_context(|| head(&found.to_string(), 1500))
        })?;
        api.get(NOBODY, &path)?.lacks(READ, "the events")?;
        api.get(READER, "/v1/agents/no-such-agent-e2e/events")?
            .problem(404, "not-found", "the events of an agent that is not there")?;
        ok(
            "the events of the agent's objects are an array, newest first, each about this agent; 403 without the permission, 404 for another name",
        );
        Ok(())
    }

    /// The model while the agent names it: its status (K2), its ETag, and a delete that is refused.
    fn the_model_in_use(&self, tag: &str) -> Result<()> {
        let (api, path) = (&self.api, model_path());
        let model = until(
            secs(60),
            POLL,
            "the model's status to name the agent",
            || {
                let model = api.get(READER, &path)?.expect(200, "read the model")?;
                let model = model.json()?;
                ensure!(
                    model["usedBy"] == json!([AGENT])
                        && model["status"]["usedBy"] == json!([AGENT])
                        && condition(&model, "AgentsReady"),
                    "it is {model}"
                );
                Ok(model)
            },
        )?;
        for (name, reason) in [("Accepted", "Valid"), ("InUse", "Referenced")] {
            ensure!(
                condition(&model, name)
                    && list(&model["status"]["conditions"])
                        .any(|c| c["type"] == name && c["reason"] == reason),
                "the model is not {name} for the reason {reason}: {}",
                model["status"]
            );
        }
        ensure!(
            !self.run.holds_a_secret(&model.to_string()),
            "the model's answer holds a secret value"
        );
        ok(
            "the model's status, written by the operator, names the agent as its only user, is Accepted, InUse and AgentsReady, and holds no value",
        );
        // The ETag of a shared object is its generation and its uid: the operator wrote the status since, and it is still good.
        let tag = api
            .put(MODELER, &path, When::Is(tag), &model_form())?
            .expect(200, "replace the model with the ETag of its create")?
            .etag()?;
        let refused = api.delete(MODELER, &path, When::Is(&tag))?.problem(
            409,
            "referenced",
            "a delete of the model the agent names",
        )?;
        ensure!(
            refused["agentCount"] == 1 && refused.get("agents").is_none(),
            "the 409 does not count the agent, or names it to a person who may not read agents: {refused}"
        );
        self.run.home().read(&format!("modelendpoint/{MODEL}"))?;
        ok(
            "the ETag of the create still replaces the model (200); its delete is 409 while the agent names it, and names the agent only to a reader",
        );
        Ok(())
    }

    fn replace(&self, old: &str) -> Result<()> {
        step("6. a replace and a delete, with their preconditions");
        const RENAMED: &str = "E2E chat, renamed";
        let (api, path) = (&self.api, agent_path());
        let form = agent_form(RENAMED);
        let answer = api
            .with_the_tag(READER, &path, |tag| api.put(WRITER, &path, tag, &form))?
            .expect(200, "the replace")?;
        answer.etag()?;
        ensure!(
            answer.json()?["representation"]["form"]["form"]["title"] == RENAMED,
            "the replace did not rename the agent"
        );
        self.is_titled(RENAMED, "the replace")?;
        api.put(WRITER, &path, When::Is(old), &agent_form("E2E chat, stale"))?
            .problem(412, "stale", "a replace with an old ETag")?;
        self.is_titled(RENAMED, "a stale replace")?;
        api.delete(WRITER, &path, When::Unsaid)?.problem(
            428,
            "precondition-required",
            "a delete with no If-Match",
        )?;
        api.delete(WRITER, &path, When::Is(old))?.problem(
            412,
            "stale",
            "a delete with an old ETag",
        )?;
        self.is_titled(RENAMED, "a refused delete")?;
        ok(
            "a replace with the current ETag is 200, with an old one 412; a delete with none is 428 and with an old one 412: nothing changed",
        );
        Ok(())
    }

    fn delete(&self) -> Result<()> {
        let (api, path) = (&self.api, agent_path());
        let status = platform_api::delete_agent(self.run, api, AGENT)?;
        api.get(READER, &path)?
            .problem(404, "not-found", "the deleted agent")?;
        self.lists_nothing("the deleted agent is still listed")?;
        ok(format!(
            "the delete is {status}; the agent, its Deployment, Service and pod are gone, the list is empty and the agent is 404"
        ));

        let (model, tag) = api.now(READER, &model_path())?;
        ensure!(
            model["usedBy"] == json!([]),
            "the model is still used by {}",
            model["usedBy"]
        );
        api.delete(MODELER, &model_path(), When::Is(&tag))?
            .expect(204, "delete the model, now that no agent names it")?;
        absent(
            self.run,
            &format!("modelendpoint/{MODEL}"),
            "after its delete",
        )?;
        ok("no agent names the model any more: its delete is 204");
        Ok(())
    }

    fn policy(&self) -> Result<()> {
        step("7. the NetworkPolicy, and nothing secret anywhere");
        let (run, issuer) = (self.run, self.api.issuer);
        let token = issuer.token(run, ("pod-client", READ))?;
        let token = format!("Authorization: Bearer {token}");
        let me = |pod: &str| {
            run.ask_from(
                pod,
                &format!("http://{API}.{NAMESPACE}.svc:8080/v1/me"),
                &[&token],
            )
        };
        let (status, body) = me(&self.pods.client)?
            .context("a pod that the API's NetworkPolicy names cannot reach the API")?;
        run.seen.borrow_mut().push_str(&body);
        let person: Value = serde_json::from_str(&body).unwrap_or_default();
        ensure!(
            status == 200 && person["permissions"] == json!([READ]),
            "the API answered a pod {status} {body}"
        );
        // The issuer is the control: with a network that does not work at all, a refusal proves nothing.
        ensure!(
            run.ask_from(&self.pods.stranger, &issuer.discovery(), &[])?
                .is_some_and(|(status, _)| status == 200),
            "the pod that the policy does not name cannot reach the issuer either: it proves nothing about the policy"
        );
        match me(&self.pods.stranger)? {
            None => ok(
                "a pod that the API's NetworkPolicy names reaches the API; one that it does not name reaches the issuer and not the API",
            ),
            // A 401 or a 5xx is the API answering: the request got through.
            Some((status, _)) => {
                ensure!(
                    setting("AAP_E2E_CNI_MAY_IGNORE_POLICIES", "") == "1",
                    "a pod that the API's NetworkPolicy does not name was answered {status}: the policy is not enforced here, or does not select the API. AAP_E2E_CNI_MAY_IGNORE_POLICIES=1 accepts a cluster whose network plugin has no NetworkPolicies"
                );
                println!(
                    "::warning::a pod that the API's NetworkPolicy does not name was answered {status}: this cluster enforces none, and AAP_E2E_CNI_MAY_IGNORE_POLICIES=1 says that this is expected"
                );
            }
        }
        Ok(())
    }

    /// No secret value and no token of the run is in an answer or in a log.
    fn nothing_leaked(&self) -> Result<()> {
        let logs = [
            platform_api::api_log(self.run)?,
            self.run.only_operator_log()?,
        ];
        self.run.holds_no_secret(&logs)?;
        ok(format!(
            "no secret value and no token of this run is in an answer ({} bytes read), in the API's log or in the operator's; neither log holds a panic",
            self.run.seen.borrow().len()
        ));
        Ok(())
    }
}

/// Whether an answer holds events of the agent: newest first, at most 100, each about an object of the agent, and one about the agent's
/// own object.
fn are_events_of(agent: &str, answer: &Value) -> Result<()> {
    ensure!(answer["incomplete"].is_boolean(), "`incomplete` is missing");
    let events: Vec<_> = list(&answer["events"]).collect();
    ensure!(
        (1..=100).contains(&events.len()),
        "it holds {} events",
        events.len()
    );
    for event in &events {
        let text = |key: &str| event[key].as_str().unwrap_or_default();
        let object = event["object"]["name"].as_str().unwrap_or_default();
        let of_the_agent = object
            .strip_prefix(agent)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'));
        ensure!(of_the_agent, "an event is about {object}");
        ensure!(
            ["Normal", "Warning"].contains(&text("type"))
                && ["uid", "name"].contains(&text("by"))
                && event["count"].as_u64() >= Some(1)
                && event["message"].is_string()
                && text("message").chars().count() <= 1024
                && !text("message").contains(char::is_control)
                && is_a_time(text("lastSeen")),
            "an event is not one: {event}"
        );
    }
    ensure!(
        events
            .iter()
            .any(|event| event["by"] == "uid" || event["object"]["name"] == agent),
        "no event is about the agent's own object"
    );
    ensure!(
        events.is_sorted_by(|a, b| a["lastSeen"].as_str() >= b["lastSeen"].as_str()),
        "they are not newest first"
    );
    Ok(())
}

/// `2026-12-25T04:00:00Z`.
fn is_a_time(text: &str) -> bool {
    text.len() == 20
        && text
            .bytes()
            .zip(*b"0000-00-00T00:00:00Z")
            .all(|(found, form)| {
                if form == b'0' {
                    found.is_ascii_digit()
                } else {
                    found == form
                }
            })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_values_open_one_address_and_one_port_for_the_issuer() {
        let values = platform_api::values(NAMESPACE, AUDIENCE, "10.0.0.1", "http://h:41", 41);
        let host = json!([{"ipBlock": {"cidr": "10.0.0.1/32"}}]);
        let issuer = &values["api"]["networkPolicy"]["issuer"];
        assert_eq!(*issuer, json!({"to": host, "ports": [41]}));
        let policy = |to: Value| json!({"spec": {"egress": [{"to": to, "ports": [{"port": 41}]}]}});
        assert!(admits(&policy(host.clone()), "10.0.0.1/32", 41));
        assert!(!admits(&policy(host), "10.0.0.1/32", 42));
        assert!(!admits(&policy(json!([{}])), "10.0.0.1/32", 41));
    }

    #[test]
    fn events_of_another_agent_or_in_another_order_are_refused() {
        let event = |object: &str, by: &str, second: u8| {
            json!({
                "type": "Normal", "by": by, "object": {"name": object}, "count": 1, "message": "m",
                "lastSeen": format!("2026-12-25T04:00:0{second}Z"),
            })
        };
        let holds = |events: &[Value]| {
            are_events_of("a", &json!({"incomplete": false, "events": events})).is_ok()
        };
        let (new, old) = (event("a", "name", 2), event("a-1", "name", 1));
        assert!(holds(&[new.clone(), old.clone()]));
        assert!(!holds(&[old.clone(), new.clone()]));
        assert!(!holds(&[]));
        assert!(
            !holds(std::slice::from_ref(&old)),
            "none is the agent's own"
        );
        assert!(!holds(&[new.clone(), event("ab", "uid", 1)]));
        let mut bad = new;
        bad["message"] = json!("a\nb");
        assert!(!holds(&[bad]));
        assert!(!is_a_time("2026-12-25 04:00:00Z"));
    }
}
