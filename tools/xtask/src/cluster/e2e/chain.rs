//! The kind end-to-end of the whole chain (D13): the Platform API creates a coder with an audience, the operator runs it and lists it in
//! its registry, and the system's orchestrator, a PINNED image of another repository, lists it for the person who holds the role and for
//! nobody else. One issuer mints the tokens of both services. An OpenTelemetry Collector, pinned too, receives the traces of the operator
//! and of the API (K5).
//!
//! **The administrator.** What `admin` sees is what the PINNED system does: its ADR 0045, decision 1.4, shows a role that holds `admin`
//! every platform agent, whatever its audience. The contract of the registry (docs/extensions/agent-registry-v1.md, the consumer's rule
//! 4) says the opposite: an administrator is held to the audience too. Which is right is an open question for the owner (§60a, the D3
//! note), and this test does not decide it. If the pin moves to a system that follows the contract, that check fails, and it is changed
//! WITH the answer, not around it.
//!
//! What it does NOT prove: a real Keycloak (the issuer is the testkit's: RS256, a flat roles claim, no e-mail; the orchestrator reads the
//! user from `sub`), the edge, a real coder (the pod is the stand-in: it answers /healthz and a card, and nobody speaks A2A to it; the
//! real coder is operator-coder-e2e's), a message sent to the agent, DPoP, the web, and a system newer than the pin.
//!
//! It needs kubectl, helm, curl and docker (the last for this machine's address, unless `AAP_TEST_HOST_ADDR` gives it), and a kind cluster
//! that has the images of api-e2e: `OPERATOR_IMAGE_*`, `API_IMAGE_*` and the stand-in, whose card the orchestrator reads. The cluster pulls
//! the orchestrator and the collector from ghcr.io and Postgres from mirror.gcr.io, by digest. `TEST_ISSUER_BIN` names the test issuer; it
//! is built when it is not set.

use anyhow::{Context, Result, ensure};
use regex_lite::Regex;
use serde_json::{Value, json};

use super::client::{Answer, Issuer, Person, Service, When};
use super::platform_api::{
    self, API, BEARER_KEY, BEARER_SECRET, MODEL, MODEL_KEY, MODEL_SECRET, NOBODY, PICK,
    ROLES_CLAIM, WRITER, absent, runs, until_listed_ready,
};
use super::{
    POLL, REGISTRY_SECRET, RELEASE, Run, find, head, host_address, list, log_of, ok, random, secs,
    setting, stand_in, step, throwaway_cluster, until,
};

const NAMESPACE: &str = "aap-e2e-chain";
const AUDIENCE: &str = "aap-e2e-chain";
const AGENT: &str = "e2e-coder";
const TITLE: &str = "E2E coder";
/// The audience of the coder.
const ROLE: &str = "agent.use:e2e-coder";
const APP_KEY: &str = "GITHUB_APP_PRIVATE_KEY";
/// The names of chain-orchestrator.yaml and otel-collector.yaml.
const ORCHESTRATOR: &str = "e2e-orchestrator";
const CONFIG: &str = "e2e-orchestrator-config";
const POSTGRES: &str = "e2e-orch-postgres";
const DATABASE_SECRET: &str = "e2e-orch-db";
const COLLECTOR: &str = "e2e-otel-collector";
const PROFILE: &str = "https://agents.vymalo.com/registry/v1";

/// The audience's value, and a role.
const ALICE: Person = ("e2e-alice", "user,agent.use:e2e-coder");
/// The role, and the audience's value of another agent.
const BOB: Person = ("e2e-bob", "user,agent.use:other");
const ADMIN: Person = ("e2e-admin", "admin");
/// The audience's value alone, which is not a grant.
const CAROL: Person = ("e2e-carol", ROLE);

pub fn run() -> Result<()> {
    step("0. what the test needs");
    let context = throwaway_cluster(&["kubectl", "helm", "curl"])?;
    let host = host_address()?;
    ok(format!(
        "kubectl's context is {context}; everything lives in {NAMESPACE}, and pods reach this machine at {host}"
    ));
    let run = Run::new("chain-e2e", NAMESPACE)?;
    run.go(|| {
        let issuer = Issuer::start(&run, &host, AUDIENCE, ROLES_CLAIM)?;
        let test = || {
            step("1. the CRDs, and one issuer for the API and the orchestrator");
            platform_api::crds(&run)?;
            run.start_reader()?;
            platform_api::reaches_the_issuer(&run, &issuer, &run.reader)?;
            install(&run, &issuer, &host)?;
            orchestrator(&run, &issuer)?;
            let test = Test {
                run: &run,
                api: Service::forward(&run, &issuer, API)?,
                orchestrator: Service::forward(&run, &issuer, ORCHESTRATOR)?,
            };
            test.create()?;
            let (url, card) = test.ready()?;
            test.registry(&url)?;
            test.alice(&url, &card)?;
            test.bob()?;
            test.admin()?;
            test.carol()?;
            test.delete()?;
            let traces = traces(&run)?;
            nothing_leaked(&run, &issuer, traces)
        };
        test().inspect_err(|_| {
            platform_api::diagnostics(&run, &issuer);
            for name in [ORCHESTRATOR, COLLECTOR] {
                let deployment = format!("deployment/{name}");
                let log = run
                    .home()
                    .kubectl(&["logs", &deployment, "--tail=80"])
                    .unwrap_or_else(|err| format!("{err:#}"));
                println!("::group::{name}\n{}\n::endgroup::", run.redact(&log));
            }
        })
    })?;
    println!("\nWhole-chain end-to-end passed");
    Ok(())
}

/// Where both services send their traces.
fn collector_url() -> String {
    format!("http://{COLLECTOR}.{NAMESPACE}.svc:4318/v1/traces")
}

/// Applies the objects of a file that a rule picks, and waits for the Deployment among them. Gives the image it runs.
fn roll_out(run: &Run, file: &str, name: &str, which: impl Fn(&Value) -> bool) -> Result<String> {
    let home = run.home();
    let mut image = None;
    for object in run.manifest(file)?.into_iter().filter(which) {
        if object["kind"] == "Deployment" && object["metadata"]["name"] == name {
            let containers = &object["spec"]["template"]["spec"]["containers"];
            image = containers[0]["image"].as_str().map(String::from);
        }
        home.apply(object)?;
    }
    let image = image.with_context(|| format!("{file} has no Deployment {name}"))?;
    let limit = format!("--timeout={}s", setting("ROLLOUT_TIMEOUT_SECS", "420"));
    home.kubectl(&["rollout", "status", &format!("deployment/{name}"), &limit])?;
    let pods = find(&[
        "-n",
        NAMESPACE,
        "pod",
        "-l",
        &format!("app.kubernetes.io/name={name}"),
    ])?;
    let pods = pods.unwrap_or_default();
    let pod = &pods["items"][0];
    ensure!(
        pod["spec"]["containers"][0]["image"] == *image
            && pod["status"]["containerStatuses"][0]["ready"] == true,
        "the pod of {name} is not Ready on {image}"
    );
    Ok(image)
}

fn install(run: &Run, issuer: &Issuer, host: &str) -> Result<()> {
    step("2. the operator with the API and the registry on, and the orchestrator");
    let home = run.home();
    let model = run.hide(format!("e2e-secret-{}", random(16)?));
    let app = run.hide(format!("e2e-app-key-{}", random(16)?));
    let offered = [(MODEL_KEY, &*model), (APP_KEY, &*app)];
    platform_api::secrets(run, AGENT, &offered, "chain-offer.yaml")?;
    home.secret(REGISTRY_SECRET, &[("token", &run.registry_token)])?;
    // Before the operator and the API, so that they find it when they start sending.
    let image = roll_out(run, "otel-collector.yaml", COLLECTOR, |_| true)?;
    ok(format!(
        "the collector runs {image}, with an OTLP/HTTP receiver and the debug exporter"
    ));

    let mut values = platform_api::values(NAMESPACE, AUDIENCE, host, &issuer.url, issuer.port()?);
    let traces = json!({
        "enabled": true,
        "endpoint": collector_url(),
        "resourceAttributes": {"deployment.environment.name": "e2e"},
        // Its pods alone: the chart refuses a rule without peers.
        "to": [{"podSelector": {"matchLabels": {"app.kubernetes.io/name": COLLECTOR}}}],
    });
    values["api"]["otel"] = traces.clone();
    values["otel"] = traces;
    let values = platform_api::values_file(run, &values)?;
    let chart = crate::util::root().join("deploy/operator/tests/e2e/chain.values.yaml");
    let more = ["-f", &chart.to_string_lossy(), "-f", &values];
    run.install("api.values.yaml", &more)?;
    let api = home.read(&format!("deployment/{API}"))?;
    ensure!(
        api["status"]["readyReplicas"] == 1,
        "the API has no Ready replica"
    );
    let registry = home.read(&format!("service/{RELEASE}-registry"))?;
    ensure!(
        registry["spec"]["ports"][0]["port"] == 8080,
        "the operator's registry has no Service on 8080"
    );
    let operator = home.read(&format!("deployment/{RELEASE}"))?;
    ensure!(
        mounted(&operator) == [REGISTRY_SECRET],
        "the operator mounts the Secrets {:?}, not {REGISTRY_SECRET}",
        mounted(&operator)
    );
    for name in [RELEASE, API] {
        let map = home.read(&format!("configmap/{name}"))?;
        let file = map["data"]["config.yaml"].as_str().unwrap_or_default();
        let sent = file
            .lines()
            .filter_map(|line| line.trim().strip_prefix("endpoint: "))
            .filter(|url| url.trim_matches('"') == collector_url())
            .count();
        ensure!(
            sent == 1,
            "the file of {name} does not send its traces to the collector"
        );
    }
    ok(format!(
        "the operator and the API are Ready; the operator serves its registry with the token of {REGISTRY_SECRET}, and both send their traces to the collector"
    ));
    Ok(())
}

/// The Secrets that the pod of a Deployment mounts.
fn mounted(deployment: &Value) -> Vec<&str> {
    list(&deployment["spec"]["template"]["spec"]["volumes"])
        .filter_map(|volume| volume["secret"]["secretName"].as_str())
        .collect()
}

/// The orchestrator's configuration. The operator's registry is its one source of agents. Two roles may read and use every agent
/// (`agents: ["*"]`), so which agent a person sees is the audience's, and nothing else's. `defaultRole: null`: a person none of whose
/// roles is named is refused, whatever their roles claim holds. `maxAgeSecs: 1`: a change of the registry reaches it within the second.
fn config(issuer: &str) -> Value {
    let permissions = [
        "agent.read",
        "agent.invoke",
        "thread.read",
        "thread.write",
        "artifact.read",
    ];
    let role = |more: &[&str]| {
        let permissions = [&permissions, more].concat();
        json!({"permissions": permissions, "scope": "own", "agents": ["*"]})
    };
    json!({
        "version": 1,
        "server": {"environment": "development", "surfaces": ["agui"]},
        "database": {"url": {"env": "DATABASE_URL"}},
        "agents": {"registry": {
            "url": format!("http://{RELEASE}-registry.{NAMESPACE}.svc:8080/registry/v1/agents"),
            "token": {"file": "/run/secrets/registry/token"},
            "agentToken": {"file": format!("/run/secrets/agent/{BEARER_KEY}")},
            "maxAgeSecs": 1,
        }},
        "auth": {
            "mode": "jwt",
            "jwt": {
                "issuer": issuer,
                "audiences": [AUDIENCE],
                "userClaim": "sub",
                "rolesClaim": ROLES_CLAIM,
            },
            "defaultRole": null,
            "roles": {"user": role(&[]), "admin": role(&["admin"])},
        },
    })
}

fn orchestrator(run: &Run, issuer: &Issuer) -> Result<()> {
    const FILE: &str = "chain-orchestrator.yaml";
    let home = run.home();
    // The password is in the manifest too: a throwaway one.
    let database = format!(
        "postgres://postgres:e2e-throwaway@{POSTGRES}.{NAMESPACE}.svc:5432/orch?sslmode=disable"
    );
    home.secret(DATABASE_SECRET, &[("DATABASE_URL", &database)])?;
    // JSON is YAML.
    home.apply(json!({
        "apiVersion": "v1", "kind": "ConfigMap", "metadata": {"name": CONFIG},
        "data": {"config.yaml": config(&issuer.url).to_string()},
    }))?;
    // It needs its database to start.
    let part = |name: &'static str| {
        move |object: &Value| object["metadata"]["labels"]["aap-e2e/part"] == name
    };
    roll_out(run, FILE, POSTGRES, part("postgres"))?;
    let image = roll_out(run, FILE, ORCHESTRATOR, part("orchestrator"))?;
    ensure!(
        is_the_pin(&image),
        "the orchestrator's image is not sha-<7 hex>@sha256:<64 hex>: {image}"
    );
    let deployment = home.read(&format!("deployment/{ORCHESTRATOR}"))?;
    ensure!(
        mounted(&deployment) == [REGISTRY_SECRET, BEARER_SECRET],
        "{FILE} mounts the Secrets {:?}",
        mounted(&deployment)
    );
    ok(format!(
        "the orchestrator runs {image} and is Ready: its configuration was accepted, its migrations ran, and it fetched the issuer's keys"
    ));
    Ok(())
}

/// A tag alone moves: the pin has the digest too.
fn is_the_pin(image: &str) -> bool {
    let hex = |text: &str, length| {
        text.len() == length && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    };
    image
        .strip_prefix("ghcr.io/vymalo/another-agentic-system/orchestrator:sha-")
        .and_then(|rest| rest.split_once("@sha256:"))
        .is_some_and(|(tag, digest)| hex(tag, 7) && hex(digest, 64))
}

/// The coder: the stand-in image as `adam-agent`, a GitHub App by reference to the offered key, and the audience. The defaults of
/// chain.values.yaml give it the rest.
fn coder_form() -> Value {
    json!({
        "name": AGENT,
        "title": TITLE,
        "description": "A coder made through the Platform API in the end-to-end of the whole chain.",
        "tags": ["e2e"],
        "model": {"endpoint": MODEL, "model": "e2e-coder-model"},
        "image": stand_in(),
        "audience": [ROLE],
        "agent": {"kind": "coder", "github": {
            "appId": "Iv1.e2e0000000000000",
            "privateKey": {"secret": MODEL_SECRET, "key": APP_KEY},
            "owners": ["e2e-owner"],
        }},
    })
}

/// Whether a document is the registry of an empty fleet: one linkset context with the profile, and no item. `{}`, an empty linkset, a
/// context of another version and an error are not: that they list nothing proves nothing.
fn is_empty_registry(document: &Value) -> bool {
    let contexts: Vec<_> = list(&document["linkset"]).collect();
    let [context] = contexts[..] else {
        return false;
    };
    list(&context["profile"]).any(|profile| profile["href"] == PROFILE)
        && context.get("item").is_none_or(|items| *items == json!([]))
}

struct Test<'a> {
    run: &'a Run,
    api: Service<'a>,
    orchestrator: Service<'a>,
}

impl Test<'_> {
    fn create(&self) -> Result<()> {
        step("3. the Platform API creates a model and a coder with an audience");
        let (api, orchestrator) = (&self.api, &self.orchestrator);
        let open = |path: &str| orchestrator.call(None, "GET", path, When::Unsaid, None);
        open("/readyz")?.expect(200, "the orchestrator's /readyz")?;
        open("/api/agents")?.expect(401, "the orchestrator's agents with no token")?;
        api.get(NOBODY, "/v1/me")?
            .expect(200, "the API with a token that holds nothing")?;
        platform_api::create_model(self.run, api)?;
        let (path, form) = (format!("/v1/agents/{AGENT}"), coder_form());
        api.put(WRITER, &path, When::New, &form)?
            .lacks(PICK, "a coder that names a Secret key")?;
        for kind in ["agentservice", "agentconfig"] {
            absent(self.run, &format!("{kind}/{AGENT}"), "a refused write")?;
        }
        let picker = ("writer", &*format!("{},{PICK}", WRITER.1));
        let made = api
            .put(picker, &path, When::New, &form)?
            .expect(201, "create the coder")?;
        made.etag()?;
        ensure!(
            made.json()?["managedBy"] == "dashboard",
            "the coder is not the dashboard's"
        );
        let home = self.run.home();
        let service = home.read(&format!("agentservice/{AGENT}"))?;
        ensure!(
            service["spec"]["access"]["audience"] == json!([ROLE]),
            "the AgentService's access is {}",
            service["spec"]["access"]
        );
        let config = home.read(&format!("agentconfig/{AGENT}"))?;
        ensure!(
            config["spec"]["harness"]["adam"]["binary"] == "adam-agent"
                && config["spec"]["environment"]["image"]["ref"] == stand_in(),
            "the AgentConfig is not a coder on the stand-in: {}",
            config["spec"]
        );
        ok(format!(
            "the coder is created (403 without {PICK}, then 201), and its AgentService carries the audience {ROLE}; the orchestrator refuses a request with no token"
        ));
        Ok(())
    }

    /// Waits for the coder, and gives its card's address and the card.
    fn ready(&self) -> Result<(String, Value)> {
        let row = until_listed_ready(&self.api, AGENT)?;
        ensure!(
            row["kind"] == "coder"
                && row["managedBy"] == "dashboard"
                && row["audience"] == json!([ROLE]),
            "the row is not the coder with its audience: {row}"
        );
        let conditions = [
            "ConfigResolved",
            "StoreReady",
            "RuntimeReady",
            "Ready",
            "Listed",
        ];
        let (url, card) = runs(self.run, AGENT, &conditions, &self.run.reader)?;
        ensure!(
            card["name"] == "stub"
                && card["version"].is_string()
                && card["description"].is_string()
                && list(&card["supportedInterfaces"]).next().is_some(),
            "the stand-in's card is not one the orchestrator can read: {card}"
        );
        ok(
            "the coder is Ready and Listed, its Deployment is Available on the stand-in, and its card is a full A2A 1.0 card",
        );
        Ok((url, card))
    }

    fn registry(&self, card: &str) -> Result<()> {
        step("4. the operator's registry lists it with its audience");
        let status = self.run.registry_without_a_token()?;
        ensure!(status == 401, "the registry without a token is {status}");
        let document = self.run.registry_at(&self.run.registry_url())?;
        let wanted = json!([{
            "href": card, "type": "application/json", "service": [AGENT], "title": TITLE,
            "tags": ["e2e"], "audience": [ROLE],
        }]);
        ensure!(
            document["linkset"][0]["item"] == wanted,
            "the registry does not list the coder: {document}"
        );
        ok(format!(
            "it is 401 with no token, and with the token it lists {AGENT} with its title, its card's address and its audience"
        ));
        Ok(())
    }

    fn ask(&self, person: Person, path: &str, status: u16) -> Result<Answer> {
        self.orchestrator
            .get(person, path)?
            .expect(status, &format!("{path} of {}", person.0))
    }

    fn capabilities(&self, person: Person, agent: &str, status: u16) -> Result<String> {
        let path = format!("/agui/agents/{agent}/capabilities");
        Ok(self.ask(person, &path, status)?.body)
    }

    /// The agents that the orchestrator lists to a person.
    fn listed(&self, person: Person) -> Result<Vec<Value>> {
        let agents = self.ask(person, "/api/agents", 200)?.json()?;
        serde_json::from_value(agents).context("the list is not an array")
    }

    /// Waits for the orchestrator to list exactly these agents to a person. It reads the registry at most once a second.
    fn until_listed(&self, person: Person, wanted: &[&str]) -> Result<Vec<Value>> {
        let what = format!("the orchestrator to list {wanted:?} to {}", person.0);
        until(secs(120), POLL, &what, || {
            let agents = self.listed(person)?;
            let ids: Vec<_> = agents
                .iter()
                .map(|a| a["id"].as_str().unwrap_or_default())
                .collect();
            ensure!(ids == wanted, "it lists {ids:?}");
            Ok(agents)
        })
    }

    /// The orchestrator could read the registry: an empty list is then the audience, or a fleet without agents.
    fn the_registry_is_read(&self, person: Person) -> Result<()> {
        let found = self.ask(person, "/api/registry", 200)?.json()?;
        let platform: Vec<_> = list(&found["sources"])
            .filter(|source| source["name"] == "platform")
            .collect();
        ensure!(
            platform == [&json!({"name": "platform", "status": "ok"})],
            "the platform's registry is not ok for {}: {found}",
            person.0
        );
        Ok(())
    }

    /// What /api/me says, but for the person.
    fn me(&self, person: Person) -> Result<Value> {
        let mut me = self.ask(person, "/api/me", 200)?.json()?;
        let fields = me.as_object_mut().context("/api/me is not an object")?;
        for own in ["user", "email", "name"] {
            fields.remove(own);
        }
        Ok(me)
    }

    fn alice(&self, card_url: &str, card: &Value) -> Result<()> {
        step("5. the orchestrator, asked by four people with tokens of the one issuer");
        let agents = self.until_listed(ALICE, &[AGENT])?;
        let entry = &agents[0];
        ensure!(
            entry["source"] == "registry"
                && entry["cardUrl"] == card_url
                && entry["description"] == card["description"]
                && entry["tags"] == json!(["e2e"]),
            "the entry is not the registry's coder with the description of its card: {entry}"
        );
        let document: Value = serde_json::from_str(&self.capabilities(ALICE, AGENT, 200)?)
            .context("the capabilities are not JSON")?;
        ensure!(document.is_object(), "the capabilities are {document}");
        let me = self.me(ALICE)?;
        ensure!(
            me["roles"] == json!(["user"]),
            "a value of the audience is not a role of auth.roles: {me}"
        );
        ok(format!(
            "alice ({}) is listed exactly {AGENT}, from the registry, with the description of its card, and reads its capabilities; her one role is user",
            ALICE.1
        ));
        Ok(())
    }

    fn bob(&self) -> Result<()> {
        let agents = self.listed(BOB)?;
        ensure!(agents.is_empty(), "bob is listed {agents:?}");
        self.the_registry_is_read(BOB)?;
        let (alice, bob) = (self.me(ALICE)?, self.me(BOB)?);
        ensure!(
            alice == bob,
            "/api/me says the audience: it is {alice} for alice and {bob} for bob"
        );
        let hidden = self.capabilities(BOB, AGENT, 404)?;
        let nowhere = format!("e2e-nowhere-{}", random(3)?);
        let missing = self.capabilities(BOB, &nowhere, 404)?;
        ensure!(
            hidden == missing,
            "bob can tell {AGENT} from an agent that does not exist: {hidden} against {missing}"
        );
        ok(format!(
            "bob ({}) is listed nothing though the registry is ok, /api/me is alice's but for the person, and the capabilities are the 404 of an agent that does not exist, byte for byte",
            BOB.1
        ));
        Ok(())
    }

    /// The system as pinned: see "The administrator" at the top.
    fn admin(&self) -> Result<()> {
        self.until_listed(ADMIN, &[AGENT]).context(
            "the pinned system shows an administrator every platform agent (its ADR 0045, decision 1.4)",
        )?;
        self.capabilities(ADMIN, AGENT, 200)?;
        ok(format!(
            "admin is listed {AGENT} and reads its capabilities (the pinned system's decision 1.4, which the registry's contract does not share: an open question)"
        ));
        Ok(())
    }

    fn carol(&self) -> Result<()> {
        let refused = self.ask(CAROL, "/api/agents", 403)?.json()?;
        ensure!(
            refused["code"] == "no_access",
            "carol's 403 is not no_access: {refused}"
        );
        self.capabilities(CAROL, AGENT, 403)?;
        let me = self.me(CAROL)?;
        ensure!(
            me["roles"] == json!([]) && me["permissions"] == json!([]),
            "carol holds something: {me}"
        );
        ok(format!(
            "carol (only {ROLE}) is 403 no_access and holds no role and no permission: the audience admits, it never grants"
        ));
        Ok(())
    }

    fn delete(&self) -> Result<()> {
        step("6. the coder is deleted through the API, and nobody lists it any more");
        let status = platform_api::delete_agent(self.run, &self.api, AGENT)?;
        let document = self.run.registry_at(&self.run.registry_url())?;
        ensure!(
            is_empty_registry(&document),
            "the registry is not the document of an empty fleet: {document}"
        );
        ok(format!(
            "the delete is {status}; the coder and its pod are gone, and the registry is the document of an empty fleet"
        ));
        self.until_listed(ADMIN, &[])?;
        self.the_registry_is_read(ADMIN)?;
        let agents = self.listed(ALICE)?;
        ensure!(agents.is_empty(), "alice is still listed {agents:?}");
        self.capabilities(ALICE, AGENT, 404)?;
        ok(
            "the orchestrator lists nothing to the administrator or to alice, its registry is ok, and the capabilities are 404",
        );
        Ok(())
    }
}

/// What the collector's log must hold: the `debug` exporter writes the attributes of each resource and each span, one to a line.
const SPANS: [&str; 10] = [
    "ResourceSpans #0",
    r"service\.name: Str\(aap-api\)",
    r"service\.name: Str\(aap-operator\)",
    r"k8s\.namespace\.name: Str\(aap-e2e-chain\)",
    "Name +: GET /v1/agents",
    r"http\.route: Str\(/v1/agents\)",
    // Step 6 deleted one agent: the span is named by the template of its route.
    r"Name +: DELETE /v1/agents/\{name\}",
    r"http\.route: Str\(/v1/agents/\{name\}\)",
    "Name +: reconcile agentservice",
    r"aap\.controller: Str\(agentservice\)",
];

/// Whether the log holds a span of each kind.
fn holds_the_spans(log: &str) -> Result<()> {
    for pattern in SPANS {
        ensure!(
            Regex::new(pattern)?.is_match(log),
            "the collector has not received: {pattern}"
        );
    }
    Ok(())
}

/// No span holds the path of a request where its template belongs, in the route or in the name.
fn names_no_path(log: &str) -> Result<()> {
    let name = Regex::new("Name +: (.*)")?;
    ensure!(
        !log.contains(&format!("Str(/v1/agents/{AGENT})")),
        "a span holds the path of a request, not the template of its route"
    );
    for found in name.captures_iter(log) {
        let named = &found[1];
        let other = named
            .split_once("/v1/agents/")
            .is_some_and(|(_, rest)| !rest.starts_with("{name}"));
        ensure!(
            !named.contains(AGENT) && !other,
            "a span is named by the path of a request: {named}"
        );
    }
    Ok(())
}

/// The collector's log, when it has a span of each service.
fn traces(run: &Run) -> Result<String> {
    step("6b. the traces: the collector's log holds a span of the operator and of the API");
    // Both services send every 5 s.
    let log = until(secs(90), POLL, "a span of each service", || {
        let log = log_of(run, COLLECTOR, "ResourceSpans #0")?;
        holds_the_spans(&log)?;
        Ok(log)
    })?;
    names_no_path(&log)?;
    ok(
        "the collector received spans of the operator (reconcile agentservice) and of the API (GET /v1/agents, DELETE /v1/agents/{name}), each named by its template",
    );
    Ok(log)
}

/// No secret value and no token is in an answer or in a log. The collector's log holds every attribute of every span, and no person is in
/// it. (The API's own log names the subject, by design.)
fn nothing_leaked(run: &Run, issuer: &Issuer, traces: String) -> Result<()> {
    step("7. nothing secret anywhere");
    let people = issuer.people();
    ensure!(
        !people.is_empty(),
        "no token was minted: nothing to look for"
    );
    if let Some(line) = traces
        .lines()
        .find(|line| people.iter().any(|person| line.contains(person)))
    {
        anyhow::bail!(
            "a person is in the collector's log: {}",
            head(&run.redact(line), 300)
        );
    }
    let migrated = r#""message":"database migrations applied""#;
    let system = log_of(run, ORCHESTRATOR, migrated)?;
    ensure!(
        system.lines().any(|line| line.starts_with('{')),
        "the orchestrator's log is not JSON lines"
    );
    let logs = [
        platform_api::api_log(run)?,
        run.only_operator_log()?,
        system,
        traces,
    ];
    run.holds_no_secret(&logs)?;
    ok(format!(
        "no secret value and no token of this run is in an answer ({} bytes read) or in the log of the API, the operator, the orchestrator or the collector, and no person is in a span",
        run.seen.borrow().len()
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_manifests_and_the_pin_agree_with_the_names_here() {
        let read = |file: &str| {
            let folder = crate::util::root().join("deploy/operator/tests/e2e");
            std::fs::read_to_string(folder.join(file)).unwrap()
        };
        let manifest = read("chain-orchestrator.yaml");
        for name in [
            ORCHESTRATOR,
            CONFIG,
            POSTGRES,
            DATABASE_SECRET,
            REGISTRY_SECRET,
            BEARER_SECRET,
        ] {
            assert!(manifest.contains(&format!("ame: {name}\n")), "{name}");
        }
        assert!(read("otel-collector.yaml").contains(&format!("ame: {COLLECTOR}\n")));
        let digest = "a".repeat(64);
        let image = |tag: &str| {
            format!("ghcr.io/vymalo/another-agentic-system/orchestrator:{tag}@sha256:{digest}")
        };
        assert!(is_the_pin(&image("sha-0123abc")));
        assert!(!is_the_pin(&image("sha-0123abcd")));
        assert!(!is_the_pin(&image("0.1.0")));
    }

    #[test]
    fn only_the_document_of_an_empty_fleet_is_an_empty_registry() {
        let context = json!({"anchor": "x", "profile": [{"href": PROFILE}]});
        assert!(is_empty_registry(&json!({"linkset": [context]})));
        let mut other = context.clone();
        other["item"] = json!([]);
        assert!(is_empty_registry(&json!({"linkset": [other]})));
        other["item"] = json!([{}]);
        for not in [
            json!({}),
            json!({"linkset": []}),
            json!({"linkset": [{}]}),
            json!({"linkset": [context, context]}),
            json!({"linkset": [other]}),
        ] {
            assert!(!is_empty_registry(&not), "{not}");
        }
    }

    #[test]
    fn a_span_named_by_a_path_is_found() {
        let log = |line: &str| format!("    Name           : GET /v1/agents\n{line}\n");
        assert!(names_no_path(&log("    Name : DELETE /v1/agents/{name}")).is_ok());
        assert!(names_no_path(&log("    Name : DELETE /v1/agents/{name}/yaml")).is_ok());
        for path in [
            "    Name : DELETE /v1/agents/e2e-coder",
            "    Name : GET /v1/agents/other",
            "    Name : reconcile e2e-coder",
            "     -> http.route: Str(/v1/agents/e2e-coder)",
        ] {
            assert!(names_no_path(&log(path)).is_err(), "{path}");
        }
        assert!(holds_the_spans(&log("")).is_err());
    }
}
