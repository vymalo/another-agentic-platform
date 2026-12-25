//! The values of the end-to-end tests in kind (`tests/e2e/`): that the chart renders them, and renders them as each script depends on,
//! so that a change that breaks them fails here and not in a cluster. The scripts and the manifests they apply are read as text: what a
//! check can hold of them without a cluster. Run pods and the pod-minute meter have files of their own.

use anyhow::{Context, Result};

use super::Report;
use super::helm::{Doc, Helm, Render};
use crate::cluster::e2e::CURL_IMAGE;
use crate::util::{Cmd, root};

const OPERATOR: &str = "aap-operator";
const API_NAME: &str = "aap-operator-api";
const API_VALUES: &str = "tests/e2e/api.values.yaml";
/// The images each script loads into kind: never pulled.
pub const IMAGE: [&str; 3] = [
    "image.repository=operator",
    "image.tag=smoke",
    "image.pullPolicy=Never",
];
const API_IMAGE: [&str; 3] = [
    "api.image.repository=api",
    "api.image.tag=smoke",
    "api.image.pullPolicy=Never",
];

/// A file of `tests/e2e`, as text.
pub fn text(helm: &Helm, file: &str) -> Result<Doc> {
    helm.read(&format!("tests/e2e/{file}")).map(Doc)
}

fn workflow() -> Result<Doc> {
    let path = root().join(".github/workflows/operator-image.yml");
    std::fs::read_to_string(&path)
        .map(Doc)
        .with_context(|| format!("read {}", path.display()))
}

/// One job of the workflow, blank lines and all.
fn job(workflow: &Doc, name: &str) -> Doc {
    let start = format!("  {name}:");
    Doc(workflow
        .0
        .lines()
        .skip_while(|l| *l != "jobs:")
        .skip_while(|l| *l != start)
        .skip(1)
        .take_while(|l| l.is_empty() || l.starts_with("   "))
        .flat_map(|l| [l, "\n"])
        .collect())
}

/// The jobs a job of the workflow waits for.
fn needs(workflow: &Doc, name: &str) -> Vec<String> {
    job(workflow, name)
        .0
        .lines()
        .find_map(|l| l.strip_prefix("    needs: "))
        .map(|list| {
            list.trim_matches(['[', ']'])
                .split(',')
                .map(|job| job.trim().to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// The files of deploy/ and .github/ that hold a text, from the repository's root.
pub fn holders(text: &str) -> Result<Vec<String>> {
    let found = Cmd::new("grep")
        .args(["-rlF", "--", text, "deploy", ".github"])
        .dir(root())
        .output()?;
    let mut files: Vec<_> = found.lines().map(String::from).collect();
    files.sort_unstable();
    Ok(files)
}

/// The digest of the one image of `repository` in a manifest: a tag AND a digest, on one line, and in no other file.
fn pinned_once(manifest: &Doc, repository: &str, tag: &str) -> Result<bool> {
    let images: Vec<_> = manifest
        .0
        .lines()
        .filter_map(|l| l.trim_start().strip_prefix("image: "))
        .filter(|image| image.starts_with(&format!("{repository}:")))
        .collect();
    let [image] = images[..] else {
        return Ok(false);
    };
    let form = format!(
        "^{}:{tag}@sha256:[0-9a-f]{{64}}$",
        repository.replace('.', r"\.")
    );
    if !Doc(image.into()).has(&[&form]) {
        return Ok(false);
    }
    let digest = image.split_once('@').map_or("", |(_, digest)| digest);
    Ok(manifest.0.matches(digest).count() == 1 && holders(digest)?.len() == 1)
}

pub fn run(helm: &Helm, report: &mut Report) -> Result<()> {
    curl(helm, report)?;
    api(helm, report)?;
    catalogue(helm, report)?;
    let chain = chain_render(helm)?;
    chain_values(&chain, report);
    chain_files(helm, report)?;
    chain_traces(helm, &chain, report)?;
    cpu_guard(helm, report)
}

fn curl(helm: &Helm, t: &mut Report) -> Result<()> {
    let mut pins = vec![format!("curl_image='{CURL_IMAGE}'")];
    for entry in std::fs::read_dir(helm.chart().join("tests/e2e"))? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "sh") {
            let script = std::fs::read_to_string(&path)?;
            pins.extend(
                script
                    .lines()
                    .filter(|l| l.starts_with("curl_image="))
                    .map(String::from),
            );
        }
    }
    pins.sort_unstable();
    pins.dedup();
    t.check(
        "the end-to-end tests pull one curl image, by digest",
        matches!(&pins[..], [pin] if Doc(pin.clone()).has(&["@sha256:[0-9a-f]{64}"])),
    );
    Ok(())
}

/// What the scripts of the API and of the whole chain add when they run: the images, the issuer on the runner and the one egress rule
/// that reaches it, the namespace of the agents (its own) and the Secret of the A2A bearer (its own).
fn api_values(namespace: &str) -> Vec<String> {
    let mut values: Vec<String> = [&IMAGE[..], &API_IMAGE]
        .concat()
        .iter()
        .map(|v| (*v).into())
        .collect();
    values.extend(
        [
            "api.config.oidc.issuer=http://172.18.0.1:40000",
            "api.config.oidc.rolesClaim=agentic_roles",
            "api.config.defaults.a2aBearer.name=e2e-a2a-bearer",
            "api.config.defaults.a2aBearer.key=AGENT_REGISTRY_AGENT_TOKEN",
            r#"json:api.networkPolicy.issuer.to=[{"ipBlock":{"cidr":"172.18.0.1/32"}}]"#,
            "json:api.networkPolicy.issuer.ports=[40000]",
        ]
        .map(String::from),
    );
    values.push(format!("api.config.oidc.audiences[0]={namespace}"));
    values.push(format!(
        r#"json:api.config.defaults.allowFrom=[{{"namespaceSelector":{{"matchLabels":{{"kubernetes.io/metadata.name":"{namespace}"}}}}}}]"#
    ));
    values
}

fn render(helm: &Helm, namespace: &str, files: &[&str], values: &[String]) -> Result<Render> {
    let words: Vec<_> = files
        .iter()
        .copied()
        .chain(values.iter().map(String::as_str))
        .collect();
    helm.render_in(namespace, &words)
}

fn api(helm: &Helm, t: &mut Report) -> Result<()> {
    let mut values = api_values("aap-e2e-api");
    values.extend(
        [
            r#"json:toolProbe.to=[{"ipBlock":{"cidr":"172.18.0.1/32"}}]"#,
            "json:toolProbe.ports=[40123]",
        ]
        .map(String::from),
    );
    let r = render(helm, "aap-e2e-api", &[API_VALUES], &values)?;
    let file = r.doc("ConfigMap", API_NAME);
    t.check(
        "e2e: the values of the API end-to-end render",
        r.has(&["kind: Deployment"]),
    );
    t.check(
        "e2e: both images are the ones loaded into kind, never pulled",
        r.doc("Deployment", API_NAME)
            .has(&[r#"image: "api:smoke""#, "imagePullPolicy: Never"])
            && r.doc("Deployment", OPERATOR)
                .has(&[r#"image: "operator:smoke""#, "imagePullPolicy: Never"]),
    );
    t.check(
        "e2e: the ledger of an agent is a Secret named from it, and there is no CloudNativePG store",
        file.has(&["secretRef:", r"\{name\}-db-app", "key: uri"]) && file.lacks(&["cnpg"]),
    );
    t.check(
        "e2e: the registries an agent may pin its image from are docker.io, the stand-in's",
        file.has(&["allowedImageRegistries:", r"^      - docker\.io$"]),
    );
    t.check(
        "e2e: the issuer is the runner's address, and the policy's third egress rule reaches exactly it",
        file.has(&["issuer: http://172.18.0.1:40000"])
            && r.egress(API_NAME)
                .get(2)
                .is_some_and(|rule| rule.has(&["cidr: 172.18.0.1/32", "port: 40000$"])),
    );
    t.check(
        "e2e: the operator probes the stub MCP server on the runner (K3b): the chart turns it on and its policy reaches exactly that address and port",
        r.doc("ConfigMap", OPERATOR).has(&[
            "^    toolProbe:$",
            "^      enabled: true$",
            "^      timeoutSecs: 5$",
        ]) && r.egress(OPERATOR).get(2).is_some_and(|rule| {
            rule.has(&["cidr: 172.18.0.1/32", "port: 40123$", "^      to:"])
        }),
    );
    t.check(
        "e2e: the policy admits the pods labelled aap-e2e/client and no other",
        r.doc("NetworkPolicy", API_NAME)
            .has(&[r#"aap-e2e/client: "true""#]),
    );
    t.check(
        "e2e: no registry, no ExternalSecret and no Ingress are rendered",
        r.lacks("aap-operator-registry|^kind: (ExternalSecret|Ingress)$"),
    );
    // The script refuses a cluster that is not kind's, a namespace and a Secret it did not make: nothing the chart renders for it may
    // name the namespace or the A2A bearer's Secret of a real deployment.
    t.check(
        "e2e: the agents live in the namespace aap-e2e-api and read the bearer from e2e-a2a-bearer; neither the real namespace nor agent-a2a-bearer is named",
        file.has(&[
            "^      namespace: aap-e2e-api$",
            "kubernetes.io/metadata.name: aap-e2e-api$",
            "^      a2aBearer:$",
            "^        name: e2e-a2a-bearer$",
            "^        key: AGENT_REGISTRY_AGENT_TOKEN$",
        ]) && r.doc("Role", API_NAME).has(&["^  namespace: aap-e2e-api$"])
            && r.lacks("another-agentic-system|agent-a2a-bearer"),
    );
    api_script(helm, t)
}

fn api_script(helm: &Helm, t: &mut Report) -> Result<()> {
    let script = text(helm, "api-e2e.sh")?;
    // The values the script writes: from `toolProbe:` to the end of its here-document.
    let probe: String = script
        .0
        .lines()
        .skip_while(|l| *l != "toolProbe:")
        .take_while(|l| *l != "EOF")
        .flat_map(|l| [l, "\n"])
        .collect();
    t.check(
        "e2e: step 6a builds and starts the stub MCP server, gives toolProbe the host's /32 and the stub's port, and makes the two providers",
        Doc(probe).says(&["cidr: $host_addr/32", "ports: [$mcp_port]"])
            && script.says(&[
                "aap-tool-probe --example test-mcp",
                "tool-servers/e2e-mcp",
                "tool-servers/e2e-mcp-header",
            ]),
    );
    // The token only in the environment of the command (never an argument: `ps` shows it), and every byte aapctl says is read in the
    // step that looks for the tokens and the secret. The workflow's job builds the binary.
    let step = |name: &str| {
        script
            .0
            .lines()
            .position(|l| l.starts_with(&format!("step \"{name}. ")))
    };
    let build = "cargo build --locked -p aap-cli";
    t.check(
        "api-e2e: step 6b (aapctl) is before step 7, passes its token in the environment and never as an argument, and its output is read in step 7",
        matches!((step("6b"), step("7")), (Some(aapctl), Some(read)) if aapctl < read)
            && script.says(&[
                r#"AAPCTL_TOKEN="$art""#,
                r#"cat "$work/ctl.out" "$work/ctl.err" >> "$work/seen""#,
                build,
            ])
            && script.lacks(&["--token( |=)"])
            && workflow()?.says(&[build, "AAPCTL_BIN: "]),
    );
    Ok(())
}

/// The tool catalogue, as k10-e2e.sh installs it.
fn catalogue(helm: &Helm, t: &mut Report) -> Result<()> {
    let values = IMAGE.map(String::from);
    let r = render(helm, "aap-e2e-k10", &["tests/e2e/k10.values.yaml"], &values)?;
    t.check(
        "k10: the values of the tool catalogue end-to-end render",
        r.has(&["kind: Deployment"]),
    );
    t.check(
        "k10: the operator probes the catalogue's pods (K3b): the chart turns it on, and its policy reaches those pods on 8080 and DNS",
        r.doc("ConfigMap", OPERATOR).has(&[
            "^    toolProbe:$",
            "^      enabled: true$",
            "^      timeoutSecs: 5$",
        ]) && matches!(&r.egress(OPERATOR)[..], [_, dns, tools, ..]
            if dns.has(&["port: 53$", "k8s-app: kube-dns"])
                && tools.has(&[
                    r#"agents.vymalo.com/tool-catalogue: "true""#,
                    "port: 8080$",
                    "^      to:",
                ])),
    );
    let script = text(helm, "k10-e2e.sh")?;
    t.check(
        "k10: the script's namespace and label are the ones the values name, and it renders the catalogue's example (its namespace and the binding's name)",
        script.lines(&["ns=${AAP_E2E_NAMESPACE:-aap-e2e-k10}", "made_by=k10-e2e"])
            && script.says(&[
                "examples/toolproviders/kubernetes.yaml",
                "s#name: kubernetes-mcp-view#name: $crb#",
            ]),
    );
    Ok(())
}

/// The whole chain: the API's values, the operator's registry and the coder's defaults, in a namespace of its own, with the traces of
/// both services to the script's own collector.
fn chain_render(helm: &Helm) -> Result<Render> {
    let mut values = api_values("aap-e2e-chain");
    for otel in ["otel", "api.otel"] {
        values.extend([
            format!("{otel}.enabled=true"),
            format!("{otel}.endpoint=http://e2e-otel-collector.aap-e2e-chain.svc:4318/v1/traces"),
            format!(r"{otel}.resourceAttributes.deployment\.environment\.name=e2e"),
            format!(
                r#"json:{otel}.to=[{{"podSelector":{{"matchLabels":{{"app.kubernetes.io/name":"e2e-otel-collector"}}}}}}]"#
            ),
        ]);
    }
    let files = [API_VALUES, "tests/e2e/chain.values.yaml"];
    render(helm, "aap-e2e-chain", &files, &values)
}

fn chain_values(r: &Render, t: &mut Report) {
    let operator = r.doc("ConfigMap", OPERATOR);
    let api = r.doc("ConfigMap", API_NAME);
    let policy = r.doc("NetworkPolicy", OPERATOR);
    t.check(
        "chain: the values of the whole-chain end-to-end render, with the API on",
        r.doc("Deployment", API_NAME).exists(),
    );
    // The orchestrator reads the same Secret as a file.
    t.check(
        "chain: the operator serves the registry (Service on 8080) with the token of the Secret e2e-registry-token, key token",
        r.doc("Service", "aap-operator-registry").has(&["port: 8080"])
            && operator.has(&["^        file: /var/run/secrets/aap/registry/token$"])
            && r.doc("Deployment", OPERATOR)
                .has(&["secretName: e2e-registry-token", "- key: token"]),
    );
    t.check(
        "chain: the operator's policy admits the pods labelled aap-e2e/registry-reader on 8080 and not the API end-to-end's clients",
        policy.has(&[r#"aap-e2e/registry-reader: "true""#, "port: 8080"])
            && policy.lacks(&["aap-e2e/client"]),
    );
    // So the pod is the stand-in running `adam-agent` and a Deployment: a work volume per replica would make it a StatefulSet with a
    // claim to wait for.
    t.check(
        "chain: a new coder gets an author, the hosts and the API URL of chain.values.yaml, no GitHub MCP sidecar and no work volume",
        api.has(&[
            "^      coder:$",
            "^        allowedRepoHosts:$",
            r"^        - github\.com$",
            "email: e2e-coder@example.invalid",
            "githubApiUrl: https://api.github.com",
            "^          sidecar: false$",
        ]) && api.lacks(&["workVolume"]),
    );
    t.check(
        "chain: the agents live in the namespace aap-e2e-chain, read the bearer from e2e-a2a-bearer, and the tokens' audience is aap-e2e-chain; neither the real namespace nor the other end-to-end's is named",
        api.has(&[
            "^      namespace: aap-e2e-chain$",
            "kubernetes.io/metadata.name: aap-e2e-chain$",
            "^      - aap-e2e-chain$",
            "^        name: e2e-a2a-bearer$",
            "^        key: AGENT_REGISTRY_AGENT_TOKEN$",
            "issuer: http://172.18.0.1:40000$",
        ]) && r.doc("Role", API_NAME).has(&["^  namespace: aap-e2e-chain$"])
            && r.lacks("another-agentic-system|agent-a2a-bearer|aap-e2e-api"),
    );
    t.check(
        "chain: the ledger of a coder is a Secret named from it, there is no CloudNativePG store, and the stand-in's registry (docker.io) is the one an image may come from",
        api.has(&[r"\{name\}-db-app", "key: uri", r"^      - docker\.io$"]) && api.lacks(&["cnpg"]),
    );
}

fn chain_files(helm: &Helm, t: &mut Report) -> Result<()> {
    let manifest = text(helm, "chain-orchestrator.yaml")?;
    let offer = text(helm, "chain-offer.yaml")?;
    let script = text(helm, "chain-e2e.sh")?;
    t.check(
        "chain: the orchestrator is pinned by tag and digest in chain-orchestrator.yaml, on one line and nowhere else of that file, and Postgres by digest; the orchestrator's digest is in no other file of deploy/ or .github/",
        pinned_once(
            &manifest,
            "ghcr.io/vymalo/another-agentic-system/orchestrator",
            "sha-[0-9a-f]{7}",
        )? && manifest.has(&[
            r"^ +image: mirror\.gcr\.io/library/postgres:[0-9][^@ ]*@sha256:[0-9a-f]{64}$",
        ]),
    );
    t.check(
        "chain: the orchestrator's pod has the label the registry's policy admits and mounts the Secrets and ConfigMap the script makes; no manifest names a namespace",
        manifest.has(&[
            r#"^        aap-e2e/registry-reader: "true"$"#,
            "secretName: e2e-registry-token$",
            "secretName: e2e-a2a-bearer$",
            "name: e2e-orchestrator-config$",
            "name: e2e-orch-db$",
            "^    aap-e2e/part: postgres$",
            "^    aap-e2e/part: orchestrator$",
        ]) && [&manifest, &offer].iter().all(|m| m.lacks(&["^  namespace:"])),
    );
    t.check(
        "chain: the offer is labelled for the forms and for the script and offers the two keys of e2e-agent-models",
        offer.has(&[
            r#"^    agents.vymalo.com/offer: "true"$"#,
            "^    aap-e2e/made-by: chain-e2e$",
            "^    name: e2e-agent-models$",
            "secretKey: GATEWAY_API_KEY$",
            "secretKey: GITHUB_APP_PRIVATE_KEY$",
        ]),
    );
    t.check(
        "chain: the script's namespace, label, audience and Secrets are the ones the values and the manifests name",
        script.lines(&[
            "ns=${AAP_E2E_NAMESPACE:-aap-e2e-chain}",
            "made_by=chain-e2e",
            "audience=aap-e2e-chain",
            "models_secret=e2e-agent-models",
            "registry_secret=e2e-registry-token",
            "bearer_secret=e2e-a2a-bearer",
        ]),
    );
    Ok(())
}

/// The traces step (K5): what the values render is what the script reads back, and the collector's log is in the scan for the secrets
/// and the tokens.
fn chain_traces(helm: &Helm, r: &Render, t: &mut Report) -> Result<()> {
    let to_collector = |name: &str, rule: usize| {
        r.egress(name).get(rule).is_some_and(|rule| {
            rule.has(&["port: 4318", "app.kubernetes.io/name: e2e-otel-collector"])
        })
    };
    t.check(
        "chain: both services are told to send their traces to e2e-otel-collector (otel.* and api.otel.*), and each policy has an egress rule to its pods on 4318",
        r.doc("ConfigMap", OPERATOR).has(&[
            r#"^        endpoint: "http://e2e-otel-collector\.aap-e2e-chain\.svc:4318/v1/traces"$"#,
            "deployment.environment.name: e2e",
        ]) && r.doc("ConfigMap", API_NAME).has(&[
            "^      otlp:$",
            r"^        endpoint: http://e2e-otel-collector\.aap-e2e-chain\.svc:4318/v1/traces$",
            "deployment.environment.name: e2e",
        ]) && to_collector(OPERATOR, 2)
            && to_collector(API_NAME, 3),
    );
    let manifest = text(helm, "otel-collector.yaml")?;
    let script = text(helm, "chain-e2e.sh")?;
    t.check(
        "chain: the collector is pinned by tag and digest in otel-collector.yaml, on one line and in no other file of deploy/ or .github/; it receives OTLP/HTTP on 4318 and writes what it gets to its log, which step 7 scans for the secrets and the tokens",
        pinned_once(
            &manifest,
            "ghcr.io/open-telemetry/opentelemetry-collector-releases/opentelemetry-collector",
            r"[0-9]+\.[0-9]+\.[0-9]+",
        )? && manifest.lines(&[
            "            endpoint: 0.0.0.0:4318",
            "        verbosity: detailed",
            "  name: e2e-otel-collector-config",
        ]) && manifest.count("^    aap-e2e/made-by: chain-e2e$") == 3
            && manifest.lacks(&["^  namespace:"])
            && script.lines(&["collector=e2e-otel-collector"])
            && script.has(&[r#"^read_log "\$collector" otel.log "#])
            && script.count(r#""\$work/otel.log" "\$work/seen""#) == 2,
    );
    // The span of the delete is a request for one agent, named by the template.
    t.check(
        "chain: step 6b requires a span named DELETE /v1/agents/{name} (it is no longer skipped when there is none) and step 7 fails if the collector's log holds the subject of a person the run minted a token for",
        script.says(&[
            r"'Name +: DELETE /v1/agents/\{name\}' 'http\.route: Str\(/v1/agents/\{name\}\)'",
            r#"die "no span of the delete of one agent is named by its route template"#,
            r#"printf '%s\n' "$1" >> "$work/subjects""#,
            r#"if grep -qF -f "$work/subjects" "$work/otel.log"; then"#,
            r#"[ -s "$work/subjects" ] || die"#,
        ]) && !script.says(&[r#"grep -Eq 'Name +: GET /v1/agents/' "$work/otel.log" &&"#]),
    );
    Ok(())
}

/// The CPU guard's two end-to-ends: one gates the push; the other, with the real coder, pulls 3 GB, so it is in the workflow's gate and
/// not in the push's needs.
fn cpu_guard(helm: &Helm, t: &mut Report) -> Result<()> {
    let workflow = workflow()?;
    let push = needs(&workflow, "push");
    let waits = |jobs: &[String], job: &str| jobs.iter().any(|j| j == job);
    t.check(
        "the job cpuguard-e2e is in the needs of the job push (it gates the image push)",
        waits(&push, "cpuguard-e2e"),
    );
    let guard = text(helm, "cpuguard-e2e.sh")?;
    t.check(
        "cpuguard-e2e pins the image of metrics-server by digest",
        guard.count("^ms_digest=sha256:[0-9a-f]{64}$") == 1
            && guard.lines(&["ms_image=registry.k8s.io/metrics-server/metrics-server:v0.9.1"])
            && guard.says(&["image: $ms_image@$ms_digest"]),
    );
    let coder = text(helm, "cpuguard-coder-e2e.sh")?;
    let metrics_server = |script: &Doc| -> Vec<String> {
        let mut pin: Vec<_> = script
            .0
            .lines()
            .filter(|l| {
                ["ms_url=", "ms_sha256=", "ms_image=", "ms_digest="]
                    .iter()
                    .any(|key| l.starts_with(key))
            })
            .map(String::from)
            .collect();
        pin.sort_unstable();
        pin
    };
    t.check(
        "cpuguard-coder-e2e: its own job in the gate and not in the push, the same metrics-server pin, the chart's guard values and the numbers it asserts",
        !push.is_empty()
            && !waits(&push, "cpuguard-coder-e2e")
            && waits(&needs(&workflow, "gate"), "cpuguard-coder-e2e")
            && job(&workflow, "cpuguard-coder-e2e")
                .says(&["run: sh deploy/operator/tests/e2e/cpuguard-coder-e2e.sh"])
            && metrics_server(&guard).len() == 4
            && metrics_server(&guard) == metrics_server(&coder)
            && coder.says(&[
                r#"-f "$here/run-pods.values.yaml" -f "$here/cpuguard.values.yaml""#,
                "--set runPods.idleSecs=0",
            ])
            && coder.has(&["^quiet_secs=60 ", "^sustained_secs=120 "])
            && text(helm, "cpuguard.values.yaml")?
                .lines(&["    quietSecs: 60", "    sustainedSecs: 120"]),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_needs_of_a_job_are_its_own() {
        let workflow =
            Doc("on:\n  push:\n    x: y\njobs:\n  a:\n    runs-on: x\n\n  push:\n    x: y\n\n    needs: [a, b-c]\n  gate:\n    needs: a\n".into());
        assert_eq!(needs(&workflow, "push"), ["a", "b-c"]);
        assert_eq!(needs(&workflow, "gate"), ["a"]);
        assert!(needs(&workflow, "a").is_empty());
    }
}
