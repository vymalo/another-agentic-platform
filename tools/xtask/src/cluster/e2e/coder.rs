//! The operator, installed from its chart in kind, runs the REAL adam-rs coder image (S9).
//!
//! It shows: the CRDs, a Postgres and dummy Secrets; the operator runs as 65532 on a read-only root file system, and its account may do
//! what its Role says and nothing else; `coder.yaml` becomes Ready on the pinned image, its card answers through the Service, its A2A
//! endpoint is closed without the token, and the registry lists it; the deletion completes, and the claim stays (`Retain`).
//!
//! It does not prove: a model (its URL is never called), GitHub (a dummy token, and the GitHub MCP server is asked only for its tool
//! list, which makes no request to GitHub), a task sent to the coder, or a GitHub App.

use super::adam::{first_ready, pinned_image};
use super::*;

/// The namespace that the files of this test name.
const NAMESPACE: &str = "another-agentic-system";
const CODER: &str = "coder";
const POSTGRES: &str = "coder-postgres";
const CLAIM: &str = "pvc/work-coder-0";
const SECRETS: &str = "coder-secrets";
/// The Secrets that coder.yaml and operator.values.yaml name.
const LEDGER: &str = "coder-db-uri";
const REGISTRY: &str = "aap-registry-token";
const STRANGER: &str = "stranger";

pub fn run() -> Result<()> {
    throwaway_cluster(&["kubectl", "helm"])?;
    let run = Run::new("coder-e2e", NAMESPACE)?;
    run.go(|| {
        let bearer = prepare(&run)?;
        operator(&run)?;
        let log = {
            let card = coder(&run)?;
            let name = the_card(&run, &card, &bearer)?;
            the_registry(&run, &card, &name)?;
            // Read here: the deletion takes the pod away.
            run.home().kubectl(&["logs", "coder-0", "-c", "agent", "--tail=-1"])?
        };
        deletion(&run)?;
        run.holds_no_secret(&[run.only_operator_log()?, log])?;
        ok("no secret value is in the log of the operator, the log of the coder or an answer of the registry");
        Ok(())
    })?;
    println!("\nCoder end-to-end passed");
    Ok(())
}

/// The CRDs, a Postgres and the Secrets. Gives the A2A bearer.
fn prepare(run: &Run) -> Result<String> {
    step("1. the CRDs, a Postgres, and the coder's Secrets (dummy)");
    run.ensure_namespace(NAMESPACE)?;
    platform_api::crds(run)?;
    let home = run.home();
    home.apply_all(run.manifest("postgres.yaml")?)?;
    let bearer = run.hide(random(24)?);
    home.secret(
        LEDGER,
        &[(
            "uri",
            &format!("postgres://postgres:e2e-throwaway@{POSTGRES}.{NAMESPACE}.svc:5432/coder"),
        )],
    )?;
    home.secret(
        SECRETS,
        &[
            ("A2A_BEARER_TOKENS", &bearer),
            (
                "MODEL_API_KEY",
                &run.hide(format!("e2e-model-key-{}", random(16)?)),
            ),
            (
                "GITHUB_TOKEN",
                &run.hide(format!("e2e-github-token-{}", random(16)?)),
            ),
        ],
    )?;
    home.secret(REGISTRY, &[("token", &run.registry_token)])?;
    home.rolled_out(POSTGRES, secs(240))?;
    ok("the CRDs are Established, Postgres is ready and the Secrets exist");
    Ok(bearer)
}

fn operator(run: &Run) -> Result<()> {
    step("2. the operator chart, with the image of this job");
    run.install("operator.values.yaml", &[])?;
    let deployment = run.home().read(&format!("deployment/{RELEASE}"))?;
    ensure!(
        deployment["spec"]["replicas"] == 1 && deployment["status"]["readyReplicas"] == 1,
        "the operator has not one replica that is ready: {}",
        deployment["status"]
    );
    let pods = run.ready_pods()?;
    let pod = pods.first().context("the operator has no Ready pod")?;
    let spec = run.home().read(&format!("pod/{pod}"))?["spec"].take();
    ensure!(
        spec["securityContext"]["runAsUser"] == 65532,
        "the operator's pod does not run as 65532"
    );
    ensure!(
        spec["containers"][0]["securityContext"]["readOnlyRootFilesystem"] == true,
        "the operator's root file system is not read-only"
    );
    ok("the operator is Ready, one replica, as 65532 on a read-only root file system");

    run.may(&[
        (&["create", "statefulsets"], true),
        (&["delete", "deployments"], true),
        (&["patch", "agentservices"], true),
        (&["patch", "agentservices", "--subresource=status"], true),
        (&["watch", "pods"], true),
        (&["create", "networkpolicies"], true),
        (&["create", "persistentvolumeclaims"], true),
        (&["get", "modelendpoints"], true),
        (&["list", "modelendpoints"], true),
        (&["watch", "modelendpoints"], true),
        (&["get", "toolproviders"], true),
        (&["list", "toolproviders"], true),
        (&["watch", "toolproviders"], true),
        (&["get", "secrets"], false),
        (&["list", "secrets"], false),
        (&["create", "secrets"], false),
        (
            &["update", "agentservices", "--subresource=finalizers"],
            false,
        ),
        (
            &["patch", "agentservices", "--subresource=finalizers"],
            false,
        ),
        (&["create", "clusterroles"], false),
        (&["delete", "pods"], false),
        (&["create", "pods"], false),
        (&["patch", "modelendpoints"], false),
        (&["create", "modelendpoints"], false),
        (&["delete", "modelendpoints"], false),
        (&["patch", "toolproviders"], false),
        (&["create", "toolproviders"], false),
        (&["delete", "toolproviders"], false),
        (&["list", "agentservices", "--all-namespaces"], false),
        (&["list", "pods", "-n", "kube-system"], false),
    ])?;
    // CloudNativePG is not installed here, so its rule is read from the Role: `kubectl auth can-i` does not know the kind.
    let role = run.home().read(&format!("role/{RELEASE}"))?;
    let clusters = list(&role["rules"]).find(|rule| rule["resources"] == json!(["clusters"]));
    ensure!(
        clusters.is_some_and(
            |rule| rule["verbs"] == json!(["get", "list", "patch", "create", "delete"])
        ),
        "the Role has no rule for CloudNativePG clusters (get, list, patch, create, delete)"
    );
    ok("the account has the Role's rights, none on Secrets, and none outside its namespace");
    Ok(())
}

/// The coder, from its file. Gives the address of its card.
fn coder(run: &Run) -> Result<String> {
    step("3. the coder of coder.yaml, on the real image");
    let image = pinned_image("coder.yaml")?;
    let home = run.home();
    home.apply_all(run.manifest("coder.yaml")?)?;
    let took = home.await_ready_in(CODER, first_ready())?;
    let set = home.read(&format!("statefulset/{CODER}"))?;
    let pod = &set["spec"]["template"]["spec"];
    ensure!(
        pod["containers"][0]["image"] == image,
        "the pod does not run the image of coder.yaml, {image}, but {}",
        pod["containers"][0]["image"]
    );
    ensure!(
        pod["initContainers"][0]["name"] == "github-mcp",
        "the pod has no GitHub MCP sidecar"
    );
    let service = home.read(&format!("agentservice/{CODER}"))?;
    let card = format!("http://{CODER}.{NAMESPACE}.svc:8080/.well-known/agent-card.json");
    ensure!(
        service["status"]["endpoints"]["agentCard"] == card,
        "status.endpoints is {}",
        service["status"]["endpoints"]
    );
    ok(format!(
        "the coder is Ready after {}s on {image}, with its GitHub MCP sidecar, its four conditions True and its card at {card}",
        took.as_secs()
    ));
    Ok(card)
}

/// The card and the A2A endpoint, through the Service, from a pod. Gives the name on the card.
fn the_card(run: &Run, card: &str, bearer: &str) -> Result<String> {
    // The registry's NetworkPolicy names the first pod and not the second.
    run.start_curl(&run.reader, &["aap-e2e/client=true"])?;
    run.start_curl(STRANGER, &[])?;
    let served = read_card(run, card)?;
    // The name is the harness's, so the coder is known by its skill.
    let name = served["name"].as_str().unwrap_or_default().to_string();
    ensure!(!name.is_empty(), "the card has no name: {served}");
    ensure!(
        list(&served["skills"]).any(|skill| skill["id"] == "coding-task"),
        "the card lists no skill coding-task: {}",
        served["skills"]
    );
    let health = format!("http://{CODER}.{NAMESPACE}.svc:8080/healthz");
    let (status, _) = run
        .request(&health, &[])?
        .context("/healthz did not answer")?;
    ensure!(status == 200, "GET /healthz is {status}");

    let service = run.home().read(&format!("agentservice/{CODER}"))?;
    let endpoint = service["status"]["endpoints"]["a2a"]
        .as_str()
        .context("status.endpoints names no A2A endpoint")?;
    let post = |token: Option<&str>| -> Result<u16> {
        let header = token.map(|token| format!("Authorization: Bearer {token}"));
        let mut args = vec![
            "-X",
            "POST",
            "-H",
            "Content-Type: application/json",
            "-d",
            "{}",
        ];
        args.extend(header.iter().flat_map(|header| ["-H", header]));
        args.push(endpoint);
        let answer = run.curl_from(&run.reader, &args)?;
        Ok(answer.context("the A2A endpoint did not answer")?.0)
    };
    for token in [None, Some("wrong")] {
        let status = post(token)?;
        ensure!(
            status == 401,
            "a POST with the token {token:?} is {status}, not 401"
        );
    }
    let opened = post(Some(bearer))?;
    ensure!(
        !matches!(opened, 401 | 403),
        "the token of {SECRETS} was refused ({opened}): the Secret did not reach the pod"
    );
    ok(format!(
        "through the Service the card names itself ({name}) and lists coding-task; the A2A endpoint is 401 with no token and with a wrong one, and the token of the Secret opens it ({opened})"
    ));
    Ok(name)
}

fn read_card(run: &Run, url: &str) -> Result<Value> {
    let (status, body) = run
        .request(url, &[])?
        .with_context(|| format!("{url} did not answer"))?;
    ensure!(status == 200, "GET {url} is {status}");
    serde_json::from_str(&body).with_context(|| format!("{url} is not JSON: {}", head(&body, 300)))
}

fn the_registry(run: &Run, card: &str, name: &str) -> Result<()> {
    let url = run.registry_url();
    let status = run.registry_without_a_token()?;
    ensure!(
        status == 401,
        "the registry answers a request with no token with {status}"
    );
    let document = run.registry_at(&url)?;
    let entry = json!([{
        "href": card, "type": "application/json", "service": [CODER], "title": "Coder", "tags": ["coding", "git"],
    }]);
    ensure!(
        document["linkset"][0]["item"] == entry,
        "the registry does not list the coder as expected: {document}"
    );
    let service = run.home().read(&format!("agentservice/{CODER}"))?;
    ensure!(
        list(&service["status"]["conditions"])
            .any(|c| c["type"] == "Listed" && c["reason"] == "Listed"),
        "the service does not say that it is Listed"
    );
    let served = read_card(run, card)?;
    ensure!(
        served["name"] == name,
        "the card that it lists is not the coder's: {served}"
    );
    ok(
        "the registry lists the coder (service, title, tags, card) to the holder of the token, and answers 401 without it",
    );

    let token = format!("Authorization: Bearer {}", run.registry_token);
    match run.ask_from(STRANGER, &url, &[&token])? {
        // What this test proves is the operator's, and not the network plugin's.
        Some((200, _)) => println!(
            "::warning::a pod that the registry's NetworkPolicy does not name read the registry: this cluster does not enforce NetworkPolicies, so the policy is not proven here"
        ),
        other => ok(format!(
            "a pod that the registry's NetworkPolicy does not name cannot read it ({})",
            other.map_or("no answer".into(), |(status, _)| status.to_string())
        )),
    }
    Ok(())
}

fn deletion(run: &Run) -> Result<()> {
    step("4. the deletion: the finalizer completes, the claim stays (deletionPolicy Retain)");
    let home = run.home();
    home.read(CLAIM)?;
    home.kubectl(&[
        "delete",
        "agentservice",
        CODER,
        "--wait=true",
        "--timeout=300s",
    ])?;
    for object in ["statefulset/coder", "service/coder", "pod/coder-0"] {
        gone(home, object)?;
    }
    let claim = home.read(CLAIM)?;
    ensure!(
        claim["metadata"]["ownerReferences"].is_null()
            && claim["metadata"]["deletionTimestamp"].is_null(),
        "the claim that stays has an owner, or is being deleted: {}",
        claim["metadata"]
    );
    home.read(&format!("agentconfig/{CODER}"))?;
    run.lists_at(&run.registry_url(), &[])?;
    ok(format!(
        "the service, its StatefulSet, its Service and its pod are gone; {CLAIM} stays with no owner, and so does the AgentConfig; the registry lists nothing"
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::adam::names;
    use super::*;

    #[test]
    fn the_files_name_what_the_test_makes() {
        let secret = |name: &str| format!("name: {name}");
        let namespace = format!("namespace: {NAMESPACE}");
        names(
            "coder.yaml",
            &[
                &namespace,
                &secret(SECRETS),
                &secret(LEDGER),
                "key: uri",
                "key: A2A_BEARER_TOKENS",
                "key: MODEL_API_KEY",
                "key: GITHUB_TOKEN",
            ],
        );
        names(
            "postgres.yaml",
            &[&namespace, &secret(POSTGRES), "value: coder"],
        );
        names("operator.values.yaml", &[&secret(REGISTRY), "key: token"]);
    }
}
