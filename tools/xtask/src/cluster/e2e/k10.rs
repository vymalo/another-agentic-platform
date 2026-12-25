//! A folder agent calls a server of the tool catalogue through a `ToolProvider` (K10), with the REAL adam-rs image and a scripted model
//! in kind.
//!
//! It shows: the catalogue's Kubernetes server runs as its example says; the operator probes it and lists its tools; the agent gets the
//! provider's URL and exactly its allow-list in the operator's `mcp.json`, and the model's URL and key by its endpoint; the model asks
//! for the tool, and what comes back is the server's answer; the deletion leaves nothing, and the provider names no agent.
//!
//! It does not prove: a real model, a tool that writes, a server over https or with a credential, or the Platform API's own probe.

use super::adam::{
    Agent, container, first_ready, from_secret, pinned_image, supported_cluster, turns, variable,
};
use super::*;

const NAMESPACE: &str = "aap-e2e-k10";
const AGENT: &str = "k10";
const MODEL: &str = "k10-model";
const SECRETS: &str = "k10-secrets";
/// The catalogue's provider, whose name is the key of its tools' prefix, and its server.
const PROVIDER: &str = "kubernetes";
const SERVER: &str = "kubernetes-mcp";
/// The one object of the example that is the cluster's: it gets a name of this test's own.
const BINDING: &str = "kubernetes-mcp-view";
const EXAMPLE: &str = "../../../../examples/toolproviders/kubernetes.yaml";
/// The namespace that the example names.
const EXAMPLE_NAMESPACE: &str = "another-agentic-system";
const TOOL: &str = "pods_list_in_namespace";

pub fn run() -> Result<()> {
    throwaway_cluster(&["kubectl", "helm"])?;
    let run = Run::new("k10-e2e", NAMESPACE)?;
    run.go(|| {
        // The one pin of the image that carries adam-agent: the agent and the model run it.
        let image = pinned_image("run-pods.yaml")?;
        supported_cluster()?;
        let bearer = prepare(&run, &image)?;
        operator(&run)?;
        probed(&run)?;
        let pod = agent(&run, &image)?;
        let agent = Agent {
            run: &run,
            pod,
            bearer: &bearer,
        };
        the_chain(&agent)?;
        // The deletion takes the pod away.
        let log = log_of(&run, AGENT, "agent files")?;
        deletion(&run)?;
        step("6. nothing secret, and no panic, anywhere");
        let model = log_of(&run, MODEL, "k10-model listening on 8080")?;
        let server = log_of(&run, SERVER, "HTTP server starting")?;
        run.holds_no_secret(&[run.only_operator_log()?, log, model, server])?;
        ok("no secret value and no panic is in an answer or in the log of the operator, the agent, the model or the tool server");
        Ok(())
    })?;
    println!("\nTool catalogue end-to-end passed");
    Ok(())
}

/// The CRDs, the Secrets, a Postgres, the scripted model and the catalogue's server. Gives the A2A bearer.
fn prepare(run: &Run, image: &str) -> Result<String> {
    step("1. the CRDs, the Secrets, a Postgres, the scripted model and the catalogue's server");
    run.ensure_namespace(NAMESPACE)?;
    platform_api::crds(run)?;
    let home = run.home();
    let bearer = run.hide(random(24)?);
    let ledger = format!("postgres://postgres:e2e-throwaway@k10-postgres.{NAMESPACE}.svc:5432/k10");
    home.secret(
        SECRETS,
        &[
            ("A2A_BEARER_TOKENS", &bearer),
            (
                "MODEL_API_KEY",
                &run.hide(format!("k10-model-key-{}", random(16)?)),
            ),
            ("DB_URI", &ledger),
        ],
    )?;
    home.script("k10-model-script", "k10-model.js")?;
    let support = run.manifest_with("k10-support.yaml", image)?;
    home.start_part(&support, "postgres")?;
    home.start_part_in(&support, "model", first_ready())?;
    catalogue(run)?;
    // From inside the namespace, before the operator probes it. A Service whose pod is Ready may have no endpoint for a moment.
    let ask = [
        "exec",
        "deployment/k10-model",
        "-c",
        "model",
        "--",
        "curl",
        "-sSf",
        "-m",
        "20",
        "http://kubernetes-mcp:8080/healthz",
    ];
    until(secs(90), POLL, "the tool server to answer /healthz", || {
        home.kubectl(&ask)
    })?;
    ok(
        "the Secrets exist, Postgres and the scripted model are ready, and the catalogue's server answers /healthz from inside the namespace",
    );
    Ok(bearer)
}

/// The catalogue's first server as its example stands, in this test's namespace.
fn catalogue(run: &Run) -> Result<()> {
    let binding = format!("{BINDING}-{NAMESPACE}");
    let text = json!(run.manifest(EXAMPLE)?)
        .to_string()
        .replace(EXAMPLE_NAMESPACE, NAMESPACE)
        .replace(BINDING, &binding);
    let objects: Vec<Value> = serde_json::from_str(&text)?;
    let (of_the_cluster, ours): (Vec<_>, Vec<_>) = objects
        .into_iter()
        .partition(|object| object["metadata"].get("namespace").is_none());
    ensure!(
        of_the_cluster
            .iter()
            .map(|object| &object["metadata"]["name"])
            .eq([&binding]),
        "the example has other objects of the cluster than its binding: {of_the_cluster:?}"
    );
    for object in of_the_cluster {
        run.apply_to_cluster(object)?;
    }
    run.home().apply_all(ours)?;
    run.home().rolled_out(SERVER, secs(300))
}

fn operator(run: &Run) -> Result<()> {
    run.install("k10.values.yaml", &[])?;
    let file = run.operator_file()?;
    let probe: Vec<_> = file
        .lines()
        .skip_while(|line| *line != "toolProbe:")
        .skip(1)
        .take_while(|line| line.starts_with(' '))
        .collect();
    ensure!(
        probe.contains(&"  enabled: true"),
        "the operator's file does not turn the tool probe on: {probe:?}"
    );
    ok("the operator is installed, with toolProbe.to naming the catalogue's pods");
    Ok(())
}

/// Whether the provider has a condition with this status and reason.
fn says(provider: &Value, kind: &str, status: &str, reason: &str) -> bool {
    list(&provider["status"]["conditions"])
        .any(|c| c["type"] == kind && c["status"] == status && c["reason"] == reason)
}

fn await_provider(run: &Run, what: &str, holds: impl Fn(&Value) -> bool) -> Result<Value> {
    run.home()
        .await_object(&format!("toolprovider/{PROVIDER}"), secs(120), what, holds)
}

fn probed(run: &Run) -> Result<()> {
    step("2. the tool probe");
    let provider = await_provider(
        run,
        "to be accepted and probed, with its tools",
        |provider| {
            let tools = &provider["status"]["probe"]["tools"];
            says(provider, "Accepted", "True", "Valid")
                && says(provider, "Reachable", "True", "Probed")
                && [TOOL, "pods_list"]
                    .iter()
                    .all(|tool| list(tools).any(|t| t == tool))
        },
    )?;
    ok(format!(
        "the provider is Accepted (Valid) and Reachable (Probed), and its status lists the {} tools of the server, {TOOL} among them",
        list(&provider["status"]["probe"]["tools"]).count()
    ));
    Ok(())
}

/// The agent: a folder, the model by its endpoint, the server by its provider. Gives its pod.
fn agent(run: &Run, image: &str) -> Result<String> {
    step("3. the agent: a folder, the model by endpoint, the server by providerRef");
    let home = run.home();
    home.apply_all(run.manifest_with("k10.yaml", image)?)?;
    home.await_ready_in(AGENT, first_ready())?;
    let pods = home.kubectl(&[
        "get",
        "pod",
        "-l",
        "app.kubernetes.io/instance=k10",
        "-o",
        "json",
    ])?;
    let mut pods: Value = serde_json::from_str(&pods)?;
    let pod = pods["items"][0].take();
    let name = pod["metadata"]["name"].as_str().context("k10 has no pod")?;
    let agent = container(&pod["spec"], "agent")?;
    ensure!(
        agent["image"] == image,
        "k10 runs {}, not {image}",
        agent["image"]
    );
    for (variable_name, value) in [
        ("ADAM_EXTRA_MCP_FILE", "/etc/adam/extra-mcp/mcp.json"),
        ("ADAM_AGENT_DIR", "/etc/adam/agent"),
        // The catalogue's server is plain http.
        ("MCP_ALLOW_INSECURE", "true"),
        ("MODEL_BASE_URL", "http://k10-model:8080/v1"),
        ("MODEL", MODEL),
    ] {
        let found = &variable(agent, variable_name)["value"];
        ensure!(
            found == value,
            "the agent's {variable_name} is {found}, not {value}"
        );
    }
    from_secret(agent, "MODEL_API_KEY", SECRETS, "MODEL_API_KEY")?;
    from_secret(agent, "A2A_BEARER_TOKENS", SECRETS, "A2A_BEARER_TOKENS")?;
    from_secret(agent, "DATABASE_URL", SECRETS, "DB_URI")?;

    let provider = home.read(&format!("toolprovider/{PROVIDER}"))?;
    let extra = mounted(run, &pod, "extra-mcp")?;
    let extra: Value = serde_json::from_str(extra["mcp.json"].as_str().context("no mcp.json")?)?;
    let tools = holds_the_allow_list(
        &extra["mcpServers"][PROVIDER],
        &provider["spec"]["mcp"]["tools"],
    )?;
    let folder = mounted(run, &pod, "agent-folder")?;
    ensure!(
        folder["instructions.md"]
            .as_str()
            .is_some_and(|text| text.starts_with("---\nname: k10\n")),
        "the folder in the pod is not the config's files: {folder}"
    );
    await_provider(run, "to name its agent, which is ready", |provider| {
        says(provider, "InUse", "True", "Referenced")
            && says(provider, "AgentsReady", "True", "AllReady")
            && provider["status"]["usedBy"] == json!([AGENT])
    })?;
    ok(format!(
        "k10 is Ready on {image}; its pod has the folder, the endpoint's URL and no secret value; mcp.json holds the provider's URL and exactly its {tools} tools, sorted; the provider names k10 (InUse, AgentsReady)"
    ));
    Ok(name.into())
}

/// The data of the ConfigMap that a pod mounts as this volume.
fn mounted(run: &Run, pod: &Value, volume: &str) -> Result<Value> {
    let map = list(&pod["spec"]["volumes"])
        .find(|v| v["name"] == volume)
        .and_then(|v| v["configMap"]["name"].as_str())
        .with_context(|| format!("the pod mounts no ConfigMap as {volume}"))?;
    Ok(run.home().read(&format!("configmap/{map}"))?["data"].take())
}

/// The server's entry of the operator's `mcp.json` has the provider's URL and its allow-list, sorted. (No `optional`: the catalogue's
/// provider is required.) Gives the number of tools.
fn holds_the_allow_list(server: &Value, allowed: &Value) -> Result<usize> {
    let mut want: Vec<_> = list(allowed).filter_map(Value::as_str).collect();
    want.sort_unstable();
    ensure!(
        want.contains(&TOOL),
        "the provider does not allow {TOOL}: {allowed}"
    );
    ensure!(
        server["type"] == "http"
            && server["url"] == format!("http://{SERVER}.{NAMESPACE}.svc:8080/mcp")
            && server["tools"] == json!(want)
            && server.get("optional").is_none(),
        "the operator's mcp.json does not hold the provider's URL and its allow-list: {server}"
    );
    Ok(want.len())
}

fn the_chain(agent: &Agent) -> Result<()> {
    step("4. the chain: the model asks for the catalogue's tool, and the tool's answer comes back");
    let pod = &agent.pod;
    let id = agent.send(&format!(
        "List the pods of [ns:{NAMESPACE}] and tell me whether [pod:{pod}] is among them."
    ))?;
    let task = agent.ended(&id)?;
    task.is("COMPLETED")?;
    let want = format!("K10-PROBE {NAMESPACE} found {pod}");
    ensure!(
        task.answer.trim_end() == want,
        "the agent's answer is '{}', not '{want}': the tool's answer did not reach the model, or did not hold the pod",
        task.answer
    );
    let journal = agent.journal(MODEL)?;
    let asked: Vec<_> = turns(&journal, |_| true)
        .into_iter()
        .filter(|step| *step >= 1)
        .collect();
    ensure!(
        asked == [1, 2],
        "the model was asked the turns {asked:?}, not 1 and 2"
    );
    let last = journal
        .iter()
        .find(|entry| entry["step"] == 2)
        .context("no second turn")?;
    let results: Vec<_> = list(&last["results"]).filter_map(Value::as_str).collect();
    ensure!(
        matches!(results[..], [one] if one.contains(pod.as_str()) && one.contains(NAMESPACE)),
        "the model's one tool result is not the server's answer: {results:?}"
    );
    ok(format!(
        "the agent answered '{want}'; the model was asked twice, and its one tool result holds the pod's name and the namespace"
    ));
    Ok(())
}

fn deletion(run: &Run) -> Result<()> {
    step("5. the deletion: the service, its workload and the provider's fleet");
    let home = run.home();
    let delete = |object: &str| home.kubectl(&["delete", object, "--wait=true", "--timeout=180s"]);
    delete("agentservice/k10")?;
    let kinds = "configmaps,serviceaccounts,services,deployments,networkpolicies,persistentvolumeclaims,pods";
    until(secs(120), POLL, "the agent's objects to go", || {
        let left = home.kubectl(&[
            "get",
            kinds,
            "-l",
            "app.kubernetes.io/instance=k10",
            "-o",
            "name",
        ])?;
        ensure!(left.trim().is_empty(), "still there: {left}");
        Ok(())
    })?;
    await_provider(run, "to name no agent", |provider| {
        says(provider, "InUse", "False", "Unreferenced")
            && provider["status"]["usedBy"] == json!([])
    })?;
    for object in [
        "toolprovider/kubernetes",
        "agentconfig/k10",
        "modelendpoint/k10-model",
    ] {
        delete(object)?;
        ensure!(home.find(object)?.is_none(), "{object} is still there");
    }
    ok(
        "the service went with its workload and left no object; the provider said InUse False with no agent; the provider, the config and the endpoint are deleted",
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::adam::names;
    use super::*;

    #[test]
    fn the_files_name_what_the_test_makes() {
        let name = |name: &str| format!("name: {name}");
        names(
            "k10.yaml",
            &[
                &name(AGENT),
                &name(MODEL),
                &name(SECRETS),
                &name(PROVIDER),
                "key: A2A_BEARER_TOKENS",
                "key: MODEL_API_KEY",
                "key: DB_URI",
            ],
        );
        names(
            "k10-support.yaml",
            &[
                &name(MODEL),
                &name("k10-postgres"),
                &name("k10-model-script"),
            ],
        );
        names(
            EXAMPLE,
            &[
                &name(BINDING),
                &name(SERVER),
                &format!("namespace: {EXAMPLE_NAMESPACE}"),
            ],
        );
    }

    #[test]
    fn the_allow_list_is_the_providers_sorted_and_whole() {
        let allowed = json!([TOOL, "a"]);
        let server = |tools: Value| json!({"type": "http", "url": format!("http://{SERVER}.{NAMESPACE}.svc:8080/mcp"), "tools": tools});
        assert_eq!(
            holds_the_allow_list(&server(json!(["a", TOOL])), &allowed).unwrap(),
            2
        );
        assert!(holds_the_allow_list(&server(json!([TOOL, "a"])), &allowed).is_err());
        assert!(holds_the_allow_list(&server(json!(["a", "b", TOOL])), &allowed).is_err());
        let mut optional = server(json!(["a", TOOL]));
        optional["optional"] = json!(false);
        assert!(holds_the_allow_list(&optional, &allowed).is_err());
    }
}
