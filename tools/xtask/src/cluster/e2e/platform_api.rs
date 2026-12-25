//! What the end-to-ends that install the Platform API share: the values of its chart, the offer of a Secret key, the model, an agent that
//! the API made, and the API's log.

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::{Value, json};

use super::client::{Issuer, Person, Service, When};
use super::{
    POLL, Run, condition, find, gone, head, list, ok, plain, random, ready_timeout, run_kubectl,
    secs, setting, stand_in, until,
};
use crate::util::root;

pub const API: &str = "aap-operator-api";
/// The label's value of what the API makes.
pub const DASHBOARD: &str = "dashboard.agents.vymalo.com";
pub const ROLES_CLAIM: &str = "agentic_roles";
/// The Secrets have names that no deployment uses: `agent-a2a-bearer`, the chart's default, holds the real orchestrator's token.
pub const MODEL_SECRET: &str = "e2e-agent-models";
pub const MODEL_KEY: &str = "GATEWAY_API_KEY";
pub const BEARER_SECRET: &str = "e2e-a2a-bearer";
pub const BEARER_KEY: &str = "AGENT_REGISTRY_AGENT_TOKEN";
pub const MODEL: &str = "e2e-gateway";

pub const READ: &str = "platform:agents.read";
pub const WRITE: &str = "platform:agents.write";
pub const PICK: &str = "platform:secrets.pick";
pub const NOBODY: Person = ("nobody", "");
pub const READER: Person = ("reader", READ);
pub const WRITER: Person = ("writer", "platform:agents.read,platform:agents.write");
pub const MODELER: Person = ("modeler", "platform:models.write,platform:secrets.pick");

/// The namespace, the CRDs of the platform that the API writes, and the one of External Secrets.
pub fn crds(run: &Run) -> Result<()> {
    run.ensure_namespace(run.namespace)?;
    run.crds(&[
        "agentconfigs",
        "agentservices",
        "modelendpoints",
        "toolproviders",
    ])?;
    let crd = root()
        .join("crates/objects-kubernetes/tests/crds/external-secrets.io_externalsecrets.yaml");
    run_kubectl(&["apply", "--server-side", "-f", &crd.to_string_lossy()])?;
    let crd = "crd/externalsecrets.external-secrets.io";
    let established = "--for=condition=Established";
    run_kubectl(&["wait", established, "--timeout=60s", crd]).map(drop)
}

/// A pod reaches the issuer's keys, and not the port that mints tokens.
pub fn reaches_the_issuer(run: &Run, issuer: &Issuer, pod: &str) -> Result<()> {
    let answer = run.ask_from(pod, &issuer.discovery(), &[])?;
    ensure!(
        answer.is_some_and(|(status, _)| status == 200),
        "a pod cannot reach the issuer at {}: the API's pod could not fetch its keys",
        issuer.url
    );
    let host = issuer.url.rsplit_once(':').context("no port")?.0;
    let control = format!("{host}:{}/token?sub=x", issuer.control_port()?);
    ensure!(
        run.ask_from(pod, &control, &[])?.is_none(),
        "a pod reached the control port that mints tokens"
    );
    ok(format!(
        "the test issuer is {} (roles at {ROLES_CLAIM}); a pod reaches its discovery document, and not the control port that mints tokens",
        issuer.url
    ));
    Ok(())
}

/// The Secrets that a new agent reads, and the `ExternalSecret` of a file, which offers the keys of one of them. There is no External
/// Secrets Operator: nothing but the API reads the offer.
pub fn secrets(run: &Run, agent: &str, offered: &[(&str, &str)], file: &str) -> Result<()> {
    let home = run.home();
    home.secret(MODEL_SECRET, offered)?;
    let bearer = run.hide(random(24)?);
    home.secret(BEARER_SECRET, &[(BEARER_KEY, &bearer)])?;
    // The ledger of the agent, by the name that api.values.yaml gives it. The stand-in opens no connection.
    let password = random(8)?;
    let ledger = run.hide(format!(
        "postgres://e2e:{password}@postgres.invalid:5432/e2e"
    ));
    home.secret(&format!("{agent}-db-app"), &[("uri", &ledger)])?;
    // The CRD was Established a moment ago, and the discovery of the API server may need one more.
    until(secs(60), POLL, "the API server to accept an offer", || {
        run.manifest(file)?
            .into_iter()
            .try_for_each(|object| home.apply(object))
    })?;
    let mut offers = run.manifest(file)?.into_iter();
    let offer = offers
        .next()
        .with_context(|| format!("{file} holds nothing"))?;
    let name = offer["metadata"]["name"].as_str().unwrap_or_default();
    let offer = home.read(&format!("externalsecret/{name}"))?;
    let keys: Vec<_> = list(&offer["spec"]["data"])
        .filter_map(|entry| entry["secretKey"].as_str())
        .collect();
    let wanted: Vec<_> = offered.iter().map(|(key, _)| *key).collect();
    ensure!(
        offer["spec"]["target"]["name"] == MODEL_SECRET && keys == wanted,
        "{file} does not offer {wanted:?} of {MODEL_SECRET}: {}",
        offer["spec"]
    );
    ok(format!(
        "the Secrets exist, and {name} offers {wanted:?} of {MODEL_SECRET}"
    ));
    Ok(())
}

/// What a test adds to api.values.yaml, because it knows it only when it runs.
pub fn values(namespace: &str, audience: &str, host: &str, issuer: &str, port: u16) -> Value {
    json!({
        "api": {
            "image": {
                "repository": setting("API_IMAGE_REPOSITORY", "api"),
                "tag": setting("API_IMAGE_TAG", "smoke"),
                "pullPolicy": setting("API_PULL_POLICY", "Never"),
            },
            "config": {
                "oidc": {"issuer": issuer, "audiences": [audience], "rolesClaim": ROLES_CLAIM},
                "defaults": {
                    // The Secret key that every new agent reads its bearer from.
                    "a2aBearer": {"name": BEARER_SECRET, "key": BEARER_KEY},
                    "allowFrom": [{"namespaceSelector": {
                        "matchLabels": {"kubernetes.io/metadata.name": namespace},
                    }}],
                },
            },
            "networkPolicy": {"issuer": {"to": peer(host), "ports": [port]}},
        },
    })
}

/// This machine and no other address, as a NetworkPolicy names it.
pub fn peer(host: &str) -> Value {
    json!([{"ipBlock": {"cidr": format!("{host}/32")}}])
}

/// Writes the values of a run to a file, for helm. JSON is YAML.
pub fn values_file(run: &Run, values: &Value) -> Result<String> {
    let file = run.work.path().join("values.json");
    std::fs::write(&file, values.to_string())?;
    Ok(file.to_string_lossy().into_owned())
}

pub fn model_path() -> String {
    format!("/v1/models/{MODEL}")
}

pub fn model_form() -> Value {
    json!({
        "name": MODEL,
        "title": "E2E gateway",
        "baseUrl": {"value": "http://model.invalid/v1"},
        "apiKey": {"secret": MODEL_SECRET, "key": MODEL_KEY},
        "models": ["e2e-model"],
    })
}

/// Creates the model, and gives its ETag. A person who may not pick a Secret key may not.
pub fn create_model(run: &Run, api: &Service) -> Result<String> {
    let (path, form) = (model_path(), model_form());
    let resource = format!("modelendpoint/{MODEL}");
    api.put(
        ("modeler", "platform:models.write"),
        &path,
        When::New,
        &form,
    )?
    .lacks(PICK, "a model that names a Secret key")?;
    absent(run, &resource, "a refused write created the model")?;
    let tag = api
        .put(MODELER, &path, When::New, &form)?
        .expect(201, "create the model")?
        .etag()?;
    let model = is_the_dashboards(run, &resource)?;
    ensure!(
        model["spec"]["apiKeySecretRef"] == json!({"name": MODEL_SECRET, "key": MODEL_KEY}),
        "the model does not name the Secret key"
    );
    ok(format!(
        "the model is created (201, with an ETag) by reference to {MODEL_SECRET}/{MODEL_KEY}, and not without {PICK}"
    ));
    Ok(tag)
}

pub fn absent(run: &Run, resource: &str, why: &str) -> Result<()> {
    let found = run.home().find(resource)?;
    ensure!(found.is_none(), "{why}: {resource} is there");
    Ok(())
}

/// An object that the API made.
pub fn is_the_dashboards(run: &Run, resource: &str) -> Result<Value> {
    let object = run.home().read(resource)?;
    ensure!(
        object["metadata"]["labels"]["app.kubernetes.io/managed-by"] == DASHBOARD,
        "{resource} has not the dashboard's label"
    );
    Ok(object)
}

/// Waits for an agent to be `ready`, and gives what was read of it. Blocked is the operator refusing the spec: waiting does not help. It
/// takes three looks in a row, because a pass that runs before the operator sees the config is not a refusal.
pub fn until_ready(mut read: impl FnMut() -> Result<Value>) -> Result<Value> {
    let mut blocked = 0;
    until(ready_timeout(), POLL, "the agent to be ready", || {
        let agent = match read() {
            Ok(agent) => agent,
            Err(err) => return Ok(Err(err)),
        };
        if agent["state"] == "ready" {
            return Ok(Ok(agent));
        }
        blocked = if agent["state"] == "blocked" {
            blocked + 1
        } else {
            0
        };
        if blocked == 3 {
            return Ok(Err(anyhow!("the agent is blocked: {agent}")));
        }
        bail!("it is {agent}")
    })?
}

/// The same, read in the list of the API: the row of the agent.
pub fn until_listed_ready(api: &Service, agent: &str) -> Result<Value> {
    until_ready(|| {
        let agents = api.get(READER, "/v1/agents")?.expect(200, "the list")?;
        let agents = agents.json()?;
        list(&agents["agents"])
            .find(|row| row["name"] == agent)
            .cloned()
            .context("the agent is not listed")
    })
}

/// The cluster agrees that the agent runs: its conditions, its Deployment on the stand-in, and its card, which a pod reads through the
/// Service. Gives the address of the card and the card.
pub fn runs(run: &Run, agent: &str, conditions: &[&str], pod: &str) -> Result<(String, Value)> {
    let home = run.home();
    let service = home.read(&format!("agentservice/{agent}"))?;
    let status = &service["status"];
    for name in conditions {
        ensure!(condition(&service, name), "condition {name} is not True");
    }
    ensure!(status["state"] == "Ready", "the AgentService is {status}");
    let deployment = home.read(&format!("deployment/{agent}"))?;
    ensure!(
        deployment["status"]["availableReplicas"] == 1
            && deployment["spec"]["template"]["spec"]["containers"][0]["image"] == stand_in(),
        "the agent's Deployment is not Available on the stand-in"
    );
    let url = format!(
        "http://{agent}.{}.svc:8080/.well-known/agent-card.json",
        run.namespace
    );
    ensure!(
        status["endpoints"]["agentCard"] == *url,
        "status.endpoints is {}",
        status["endpoints"]
    );
    let (code, card) = run
        .ask_from(pod, &url, &[])?
        .with_context(|| format!("{url} does not answer a pod"))?;
    ensure!(code == 200, "GET {url} from a pod is {code}");
    let card = serde_json::from_str(&card).context("the agent's card is not JSON")?;
    Ok((url, card))
}

/// Deletes an agent through the API and waits for everything of it to go. Gives the status of the answer.
pub fn delete_agent(run: &Run, api: &Service, agent: &str) -> Result<u16> {
    let path = format!("/v1/agents/{agent}");
    let answer = api.with_the_tag(READER, &path, |tag| api.delete(WRITER, &path, tag))?;
    // 204: the API saw the service go within its 5 s, and deleted the config after it. 202: the operator's finalizer took longer, and the
    // config stays behind as an orphan (D5).
    let status = answer.status;
    if status != 204 {
        let body = answer.expect(202, "the delete")?.json()?;
        ensure!(
            body["name"] == agent && body["deleting"] == true,
            "the 202 does not say that the agent is being deleted: {body}"
        );
    }
    is_gone(run, agent, status == 204)?;
    Ok(status)
}

/// Waits for everything of an agent to go. The config is removed here when the delete may leave it behind.
pub fn is_gone(run: &Run, agent: &str, with_its_config: bool) -> Result<()> {
    let home = run.home();
    gone(home, &format!("agentservice/{agent}"))?;
    let config = format!("agentconfig/{agent}");
    if with_its_config {
        gone(home, &config)?;
    } else if home.find(&config)?.is_some() {
        println!(
            "::warning::the operator's finalizer took longer than the API waits for it (5 s), so {config} stays behind as an orphan (D5): the test removes it"
        );
        home.kubectl(&["delete", &config, "--ignore-not-found", "--timeout=60s"])?;
    }
    gone(home, &format!("deployment/{agent}"))?;
    gone(home, &format!("service/{agent}"))?;
    let instance = format!("app.kubernetes.io/instance={agent}");
    until(secs(120), POLL, "the pod of the agent to be gone", || {
        let pods = find(&["-n", run.namespace, "pod", "-l", &instance])?;
        let pods = pods.context("no list of pods")?;
        ensure!(pods["items"] == json!([]), "it is still there");
        Ok(())
    })
}

/// The log of a Deployment that has one pod. One without a line that only its component writes would pass any scan, and one with a panic
/// is an error. (The panic's own message, not the word: a harmless sentence may hold it.)
pub fn log_of(run: &Run, deployment: &str, own: &str) -> Result<String> {
    let name = format!("deployment/{deployment}");
    let log = plain(&run.home().kubectl(&["logs", &name, "--tail=-1"])?);
    ensure!(
        log.contains(own),
        "the log of {deployment} does not hold '{own}', so it is not the log of that component, or it did not start: {}",
        head(&log, 600)
    );
    ensure!(
        !log.contains("panicked at"),
        "the log of {deployment} holds a panic ('panicked at')"
    );
    Ok(log)
}

/// The API's log, which has a line for each request.
pub fn api_log(run: &Run) -> Result<String> {
    log_of(run, API, r#""route":"/v1/agents""#)
}

/// For whoever reads a failure: what the issuer said, and the API's log.
pub fn diagnostics(run: &Run, issuer: &Issuer) {
    let log = api_log(run).unwrap_or_else(|err| format!("{err:#}"));
    for (title, text) in [
        ("the test issuer", issuer.printed()),
        ("the API's log", log),
    ] {
        println!("::group::{title}\n{}\n::endgroup::", run.redact(&text));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_that_is_wrong_ends_the_wait() {
        let failed = until_ready(|| Err(anyhow!("no answer")));
        assert!(failed.unwrap_err().to_string().contains("no answer"));
        let ready = until_ready(|| Ok(json!({"state": "ready"})));
        assert_eq!(ready.unwrap()["state"], "ready");
    }
}
