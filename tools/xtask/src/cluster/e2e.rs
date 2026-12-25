//! What the end-to-end tests in kind share: a cluster that is a throwaway one, namespaces that carry the test's own label, Secrets with
//! values that must be found nowhere else, the registry as a pod of the cluster reaches it, and the undoing of what a run made.
//!
//! Safety. A test installs and uninstalls a Helm release, applies CRDs, makes Secrets and deletes namespaces, so:
//!
//! - kubectl's current context must be a kind cluster's (`kind-<name>`); `AAP_E2E_ALLOW_ANY_CONTEXT=1` says that another cluster is a
//!   throwaway one too. This is checked before anything is made, and before the cleanup is armed.
//! - A test works only in namespaces that carry the label `aap-e2e/made-by=<test>`. One that exists without it is never used; one with
//!   it is a leftover of an earlier run and is used again. An object that exists without the label is never overwritten.
//! - The cleanup finds what to undo by that label: the namespaces, in them every object of the platform's kinds (with the operator
//!   still there to run their finalizers), the Helm release, and the labels of the nodes. The CRDs stay: they are the cluster's, as
//!   Argo CD would leave them.
//!
//! Every wait is bounded. On a failure the cluster's state is printed, without the secret values of the run.

mod adam;
pub mod api;
pub mod chain;
mod client;
pub mod coder;
pub mod cpu_guard;
pub mod k10;
pub mod leader;
pub mod meter;
pub mod metrics_server;
pub mod namespaces;
mod platform_api;
pub mod shared_kinds;
pub mod shared_postgres;
pub mod sleep;

use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::{Value, json};

use super::{Cleanup, kubectl, undo};
use crate::util::{Background, Cmd, TempDir, is_executable, root};

/// The one pin of these tests outside the repository, read from Docker Hub by the kubelet: the image of the pod that asks the registry.
pub const CURL_IMAGE: &str = "docker.io/curlimages/curl:8.22.0@sha256:58adaa4e8dca9c988bae2aba4ab3434a0bb2da16bbe3f92dec39ec7785166777";
const MADE_BY: &str = "aap-e2e/made-by";
/// The chart's fullname (fullnameOverride): the Deployment, the ServiceAccount, the Role, the Lease and the ConfigMap.
const RELEASE: &str = "aap-operator";
/// The Secret of the registry's token, which the values of each test name.
const REGISTRY_SECRET: &str = "e2e-registry-token";
/// The label of a node's type (runPods.nodeType.labelKey of the values), and the one admitted value.
const NODE_TYPE: (&str, &str) = ("aap-e2e/node-type", "standard");
/// The kinds of the platform that a test makes, in the order in which the cleanup deletes them.
const OUR_KINDS: &str = "agentroute,agentservice,agentconfig,agentenvironment,securityprofile,tooluniverse,accesspolicy,toolprovider,modelendpoint";

fn step(title: &str) {
    println!("\n== {title}");
}

fn ok(what: impl std::fmt::Display) {
    println!("ok   {what}");
}

/// A setting of a test, from its environment.
fn setting(name: &str, default: &str) -> String {
    std::env::var(name)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default.into())
}

/// Random bytes, in hexadecimal.
fn random(bytes: usize) -> Result<String> {
    use std::io::Read;
    let mut raw = vec![0; bytes];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut source| source.read_exact(&mut raw))
        .context("read /dev/urandom")?;
    Ok(raw.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn head(text: &str, chars: usize) -> String {
    text.trim().chars().take(chars).collect()
}

/// Tries until it succeeds. The last failure is what the error shows.
fn until<T>(
    limit: Duration,
    every: Duration,
    what: &str,
    mut attempt: impl FnMut() -> Result<T>,
) -> Result<T> {
    let deadline = Instant::now() + limit;
    loop {
        match attempt() {
            Ok(value) => return Ok(value),
            Err(last) if Instant::now() >= deadline => bail!(
                "gave up after {}s waiting for: {what}. The last attempt said: {last:#}",
                limit.as_secs()
            ),
            Err(_) => std::thread::sleep(every),
        }
    }
}

const POLL: Duration = Duration::from_secs(3);

const fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// The tools a test needs, and a cluster that is a throwaway one: its context.
fn throwaway_cluster(tools: &[&str]) -> Result<String> {
    for tool in tools {
        let found = Cmd::new("sh")
            .args(["-c", "command -v \"$1\"", "sh", tool])
            .capture()?;
        ensure!(found.0 == 0, "{tool} is not installed");
    }
    let (_, context, _) = kubectl(&["config", "current-context"]).capture()?;
    let context = context.trim().to_string();
    if !context.starts_with("kind-") {
        ensure!(
            setting("AAP_E2E_ALLOW_ANY_CONTEXT", "") == "1",
            "kubectl's current context is '{context}', not a kind cluster's (kind-<name>): this test installs a Helm release, applies CRDs and deletes a namespace, so it will not run against it. AAP_E2E_ALLOW_ANY_CONTEXT=1 says that this cluster is a throwaway one"
        );
        println!(
            "::warning::kubectl's context '{context}' is not a kind cluster's: AAP_E2E_ALLOW_ANY_CONTEXT=1 says it is a throwaway one"
        );
    }
    Ok(context)
}

/// `kubectl`, which must succeed: its standard output.
fn run_kubectl(args: &[&str]) -> Result<String> {
    checked(&kubectl(args), None)
}

/// A command that must succeed, with its own words when it does not. The arguments are not shown: they may hold a secret value.
fn checked(command: &Cmd, input: Option<&str>) -> Result<String> {
    let (code, out, err) = match input {
        Some(input) => command.feed(input.as_bytes())?,
        None => command.capture()?,
    };
    if code != 0 {
        let line: Vec<_> = command
            .line()
            .split(' ')
            .take(6)
            .map(String::from)
            .collect();
        bail!(
            "`{} …` failed (exit {code}): {}",
            line[1..].join(" "),
            head(&err, 700)
        );
    }
    Ok(out)
}

/// An object, or nothing when the API server says that it is not there. Any other failure is an error: "it cannot be asked" is not
/// "it is absent".
fn find(args: &[&str]) -> Result<Option<Value>> {
    let (code, out, err) = kubectl(&[&["get"], args, &["-o", "json"]].concat()).capture()?;
    if code == 0 {
        return Ok(Some(serde_json::from_str(&out)?));
    }
    if err.contains("NotFound") {
        return Ok(None);
    }
    bail!("cannot tell whether {args:?} is there: {}", head(&err, 300))
}

/// Waits for an object of a namespace to be gone.
fn gone(place: Place<'_>, resource: &str) -> Result<()> {
    let what = format!("{resource} in {} to be gone", place.name);
    until(secs(180), POLL, &what, || {
        ensure!(place.find(resource)?.is_none(), "it is still there");
        Ok(())
    })
}

/// How often the operator's container restarted.
fn restarts(pod: &Value) -> Option<u64> {
    pod["status"]["containerStatuses"]
        .as_array()?
        .iter()
        .find(|c| c["name"] == "operator")?["restartCount"]
        .as_u64()
}

/// Whether an entry of a list of conditions, by type, is `True`.
fn condition(object: &Value, name: &str) -> bool {
    object["status"]["conditions"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|c| c["type"] == name && c["status"] == "True")
}

/// A log without the colours of a terminal.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("\u{1b}[") {
        out.push_str(&rest[..at]);
        let code = &rest[at + 2..];
        let end = code
            .find(|c: char| !c.is_ascii_digit() && c != ';')
            .unwrap_or(code.len());
        rest = code[end..].strip_prefix('m').unwrap_or(&code[end..]);
    }
    out + rest
}

/// The log of a Deployment that has one pod. One without a line that only its component writes would pass any scan, and one with a panic
/// is an error. (The panic's own message, not the word: a harmless sentence may hold it.)
fn log_of(run: &Run, deployment: &str, own: &str) -> Result<String> {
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

/// The status and the body of a GET or a POST from this machine. No answer at all is an error.
fn http(args: &[&str]) -> Result<(u16, String)> {
    let asked = Cmd::new("curl")
        .args(["-sS", "--noproxy", "*", "-m", "10", "-w", STATUS])
        .args(args);
    status_and_body(&checked(&asked, None)?).context("no status")
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

/// The local port that `kubectl port-forward` picked.
fn forwarded(log: &str) -> Option<u16> {
    log.lines()
        .find_map(|line| line.strip_prefix("Forwarding from 127.0.0.1:"))?
        .split(' ')
        .next()?
        .parse()
        .ok()
}

/// What `curl -w` adds after the body.
const STATUS: &str = "\n%{http_code}";

fn status_and_body(printed: &str) -> Option<(u16, String)> {
    let (body, status) = printed.rsplit_once('\n')?;
    let status = status.parse().ok().filter(|status| *status != 0)?;
    Some((status, body.to_string()))
}

/// The address of this machine that the pods of a kind cluster reach.
fn host_address() -> Result<String> {
    let told = setting("AAP_TEST_HOST_ADDR", "");
    if !told.is_empty() {
        return Ok(told);
    }
    let gateways = "{{range .IPAM.Config}}{{println .Gateway}}{{end}}";
    let (_, out, _) = Cmd::new("docker")
        .args(["network", "inspect", "kind", "--format", gateways])
        .capture()?;
    out.lines()
        .find(|line| line.parse::<std::net::Ipv4Addr>().is_ok())
        .map(String::from)
        .context(
            "no IPv4 address for this machine on the docker network kind: set AAP_TEST_HOST_ADDR",
        )
}

/// A program of the workspace that a test starts: the file that the variable `name` names, or one built here.
fn program(name: &str, package: &str, target: &[&str], file: &str) -> Result<PathBuf> {
    let told = setting(name, "");
    let path = if told.is_empty() {
        let build = Cmd::new("cargo").args(["build", "--locked", "-p", package]);
        let code = build.args(target).status()?;
        ensure!(code == 0, "{package} was not built: cargo exited {code}");
        let out = setting("CARGO_TARGET_DIR", "target");
        root().join(out).join("debug").join(file)
    } else {
        root().join(told)
    };
    ensure!(
        is_executable(&path),
        "{package} is not there: {}",
        path.display()
    );
    Ok(path)
}

/// The A2A bearer and the model's key of an agent.
const AGENT_SECRET: &str = "e2e-agent";
/// The URI of an agent's ledger: nothing opens it.
const LEDGER_SECRET: &str = "e2e-agent-ledger";

/// What the Secrets of an agent hold. Nothing reads the model's key, and no pod opens the ledger.
struct AgentValues {
    model_key: String,
    bearer: String,
    ledger: String,
}

/// The image that stands in for the adam-rs image.
fn stand_in() -> String {
    setting("AGENT_IMAGE", "aap-stub:ci")
}

/// One run of one test.
struct Run {
    /// The test's name: the value of its label.
    test: &'static str,
    /// The release's namespace.
    namespace: &'static str,
    /// Values that are in Secrets and must be found nowhere else: no answer, no log, no message of this run.
    secrets: RefCell<Vec<String>>,
    /// The pod that asks the registry, and its token.
    reader: String,
    registry_token: String,
    /// Every answer the registry gave.
    seen: RefCell<String>,
    /// Files of this run on this machine.
    work: TempDir,
}

impl Run {
    fn new(test: &'static str, namespace: &'static str) -> Result<Self> {
        let registry_token = random(24)?;
        Ok(Self {
            test,
            namespace,
            secrets: RefCell::new(vec![registry_token.clone()]),
            reader: format!("registry-reader-{}", random(3)?),
            registry_token,
            seen: RefCell::default(),
            work: TempDir::new(test)?,
        })
    }

    /// Remembers a value that must be found nowhere else.
    fn hide(&self, value: String) -> String {
        self.secrets.borrow_mut().push(value.clone());
        value
    }

    /// New values for the Secrets of the agents, hidden.
    fn agent_values(&self) -> Result<AgentValues> {
        Ok(AgentValues {
            model_key: self.hide(format!("e2e-model-key-{}", random(16)?)),
            bearer: self.hide(random(24)?),
            ledger: self.hide(format!(
                "postgres://e2e:{}@postgres.invalid:5432/e2e",
                random(8)?
            )),
        })
    }

    fn at<'a>(&'a self, name: &'a str) -> Place<'a> {
        Place { run: self, name }
    }

    /// The release's namespace.
    fn home(&self) -> Place<'_> {
        self.at(self.namespace)
    }

    /// The text without the secret values: a failure that found one must not print it again.
    fn redact(&self, text: &str) -> String {
        self.secrets
            .borrow()
            .iter()
            .fold(text.to_string(), |text, secret| {
                text.replace(secret.as_str(), "[a secret value]")
            })
    }

    /// Runs the test, prints the cluster's state when it fails, and undoes what it made either way.
    fn go(&self, test: impl FnOnce() -> Result<()>) -> Result<()> {
        let (label, namespace) = (self.label(), self.namespace);
        let work = self.work.path().to_path_buf();
        let _cleanup = Cleanup::new(move || {
            clean_up(&label, namespace);
            let _ = std::fs::remove_dir_all(&work);
        })?;
        test().map_err(|err| {
            self.diagnostics();
            anyhow!("{}", self.redact(&format!("{err:#}")))
        })
    }

    fn label(&self) -> String {
        format!("{MADE_BY}={}", self.test)
    }

    fn is_ours(&self, object: &Value) -> bool {
        object["metadata"]["labels"][MADE_BY] == self.test
    }

    /// The namespace exists and is this test's. Absent: it is made, with the label. With the label: a leftover of an earlier run, used
    /// again (a Terminating one is waited for). Without it: never used, whatever is in it.
    fn ensure_namespace(&self, name: &str) -> Result<()> {
        until(
            secs(180),
            POLL,
            "the namespace of an earlier run to be gone",
            || {
                let Some(found) = find(&["namespace", name])? else {
                    let made = json!({
                        "apiVersion": "v1", "kind": "Namespace",
                        "metadata": {"name": name, "labels": {MADE_BY: self.test}},
                    });
                    checked(&kubectl(&["create", "-f", "-"]), Some(&made.to_string()))?;
                    return Ok(Ok(()));
                };
                if !self.is_ours(&found) {
                    return Ok(Err(anyhow!(
                        "the namespace {name} exists and this test did not make it (no label {}): it is not used",
                        self.label()
                    )));
                }
                ensure!(
                    found["status"]["phase"] != "Terminating",
                    "{name} is still terminating"
                );
                Ok(Ok(()))
            },
        )?
    }

    /// Applies an object of the cluster, which has no namespace. The cleanup knows cluster role bindings.
    fn apply_to_cluster(&self, object: Value) -> Result<()> {
        self.put(object, &[])
    }

    /// Applies an object with this test's label, unless one is there that the test did not make.
    fn put(&self, mut object: Value, place: &[&str]) -> Result<()> {
        let kind = object["kind"].as_str().unwrap_or_default().to_lowercase();
        let name = object["metadata"]["name"].as_str().unwrap_or_default();
        let resource = format!("{kind}/{name}");
        if let Some(found) = find(&[place, &[&resource]].concat())? {
            ensure!(
                self.is_ours(&found),
                "{resource} exists and this test did not make it (no label {}): it is not overwritten",
                self.label()
            );
        }
        object["metadata"]["labels"][MADE_BY] = json!(self.test);
        checked(&kubectl(&["apply", "-f", "-"]), Some(&object.to_string()))
            .with_context(|| format!("apply {resource}"))?;
        Ok(())
    }

    /// Puts the admitted node type on every node, with this test's label beside it for the cleanup. A node that has a type which this
    /// test did not give it is somebody's.
    fn label_nodes(&self) -> Result<()> {
        let (key, value) = NODE_TYPE;
        let nodes = find(&["nodes"])?.unwrap_or_default();
        let nodes = nodes["items"]
            .as_array()
            .context("the cluster lists no nodes")?;
        for node in nodes {
            ensure!(
                self.is_ours(node) || node["metadata"]["labels"].get(key).is_none(),
                "a node already has the label {key}, and this test did not put it there: it is not overwritten"
            );
        }
        ensure!(!nodes.is_empty(), "the cluster has no node");
        let (made_by, node_type) = (self.label(), format!("{key}={value}"));
        // In one request for each node: the type never stands without the label that takes it away.
        run_kubectl(&[
            "label",
            "node",
            "--all",
            "--overwrite",
            &made_by,
            &node_type,
        ])
        .map(drop)
    }

    /// The CRDs of the platform, server-side, and those of the kinds the test uses Established.
    fn crds(&self, kinds: &[&str]) -> Result<()> {
        let crds = root().join("deploy/crds/agents.vymalo.com.yaml");
        run_kubectl(&["apply", "--server-side", "-f", &crds.to_string_lossy()])?;
        let mut wait = kubectl(&["wait", "--for=condition=Established", "--timeout=60s"]);
        for kind in kinds {
            wait = wait.arg(format!("crd/{kind}.agents.vymalo.com"));
        }
        checked(&wait, None).map(drop)
    }

    /// Installs the operator's chart with a file of `tests/e2e` and the images under test.
    fn install(&self, values: &str, more: &[&str]) -> Result<()> {
        let chart = root().join("deploy/operator");
        let code = Cmd::new("helm")
            .args(["upgrade", "--install", RELEASE])
            .arg(&chart)
            .args(["--namespace", self.namespace, "-f"])
            .arg(chart.join("tests/e2e").join(values))
            .args([
                "--set-string",
                &format!(
                    "image.repository={}",
                    setting("OPERATOR_IMAGE_REPOSITORY", "operator")
                ),
            ])
            .args([
                "--set-string",
                &format!("image.tag={}", setting("OPERATOR_IMAGE_TAG", "smoke")),
            ])
            .args([
                "--set-string",
                &format!(
                    "image.pullPolicy={}",
                    setting("OPERATOR_PULL_POLICY", "Never")
                ),
            ])
            .args(more)
            .args(["--wait", "--timeout", "300s"])
            .status()?;
        ensure!(code == 0, "the chart was not installed: helm exited {code}");
        Ok(())
    }

    /// The objects of a file of `tests/e2e`.
    fn manifest(&self, file: &str) -> Result<Vec<Value>> {
        let file = root().join("deploy/operator/tests/e2e").join(file);
        let read = kubectl(&["create", "--dry-run=client", "-o", "json", "-f"]).arg(&file);
        // One document after the other.
        serde_json::Deserializer::from_str(&checked(&read, None)?)
            .into_iter()
            .collect::<std::result::Result<_, _>>()
            .with_context(|| format!("read what kubectl makes of {}", file.display()))
    }

    /// The operator's configuration file, as the chart renders it into its ConfigMap.
    fn operator_file(&self) -> Result<String> {
        let map = self.home().read(&format!("configmap/{RELEASE}"))?;
        map["data"]["config.yaml"]
            .as_str()
            .filter(|file| !file.is_empty())
            .map(String::from)
            .with_context(|| format!("configmap/{RELEASE} holds no config.yaml"))
    }

    /// Asks the API server whether the operator's account may do each thing, under the real RBAC.
    fn may(&self, table: &[(&[&str], bool)]) -> Result<()> {
        self.account_may(RELEASE, table)
    }

    /// The same for another account of the release's namespace.
    fn account_may(&self, name: &str, table: &[(&[&str], bool)]) -> Result<()> {
        let account = format!("--as=system:serviceaccount:{}:{name}", self.namespace);
        for (what, want) in table {
            let everywhere = what.contains(&"--all-namespaces") || what.contains(&"-n");
            let place: &[&str] = if everywhere {
                &[]
            } else {
                &["-n", self.namespace]
            };
            // It exits 1 for "no", and says which.
            let (_, out, err) =
                kubectl(&[&["auth", "can-i"], *what, place, &[&account]].concat()).capture()?;
            let answer = out.trim();
            let wanted = if *want { "yes" } else { "no" };
            ensure!(
                answer == wanted,
                "may the account {name} {}? The API server says '{answer}', not {wanted}: {}",
                what.join(" "),
                head(&err, 200)
            );
        }
        Ok(())
    }

    /// `kubectl port-forward` to a port of an object in the release's namespace, and the local port. It does not use the pod network,
    /// so no NetworkPolicy judges it.
    fn forward(&self, target: &str, port: u16) -> Result<(Background, u16)> {
        let log = target.replace('/', "-") + ".log";
        let forward = kubectl(&["-n", self.namespace, "port-forward", target])
            .arg(format!(":{port}"))
            .background(&self.work.path().join(log))?;
        let local = until(secs(30), secs(1), "kubectl port-forward to start", || {
            let log = forward.printed()?;
            forwarded(&log).with_context(|| format!("it said: {log}"))
        })?;
        Ok((forward, local))
    }

    /// The names of the operator's pods that are Ready.
    fn ready_pods(&self) -> Result<Vec<String>> {
        let selector = format!("app.kubernetes.io/name={RELEASE}");
        let pods = find(&["-n", self.namespace, "pod", "-l", &selector])?.unwrap_or_default();
        Ok(pods["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|pod| condition(pod, "Ready"))
            .filter_map(|pod| pod["metadata"]["name"].as_str().map(String::from))
            .collect())
    }

    // ---- the registry, as a pod of the cluster reaches it ----

    /// The pod the registry's NetworkPolicy admits.
    fn start_reader(&self) -> Result<()> {
        self.start_curl(&self.reader, &["aap-e2e/registry-reader=true"])
    }

    /// A pod that asks from inside the cluster, with labels of its own; it returns when the pod is Ready.
    fn start_curl(&self, name: &str, labels: &[&str]) -> Result<()> {
        let labels = [&[&*self.label()], labels].concat().join(",");
        self.home().kubectl(&[
            "run",
            name,
            &format!("--image={CURL_IMAGE}"),
            &format!("--labels={labels}"),
            "--restart=Never",
            "--command",
            "--",
            "sleep",
            "3600",
        ])?;
        let pod = format!("pod/{name}");
        self.home()
            .kubectl(&["wait", &pod, "--for=condition=Ready", "--timeout=180s"])
            .map(drop)
    }

    fn registry_url(&self) -> String {
        format!(
            "http://{RELEASE}-registry.{}.svc:8080/registry/v1/agents",
            self.namespace
        )
    }

    /// The status and the body of a GET of the registry's reader, or nothing when there was no answer at all.
    fn request(&self, url: &str, headers: &[&str]) -> Result<Option<(u16, String)>> {
        self.ask_from(&self.reader, url, headers)
    }

    /// The same from another pod. A pod that could not be asked is an error, and not "no answer".
    fn ask_from(&self, pod: &str, url: &str, headers: &[&str]) -> Result<Option<(u16, String)>> {
        let headers = headers.iter().flat_map(|header| ["-H", header]);
        self.curl_from(pod, &headers.chain([url]).collect::<Vec<_>>())
    }

    /// The same with any arguments of curl.
    fn curl_from(&self, pod: &str, args: &[&str]) -> Result<Option<(u16, String)>> {
        let curl = [
            "-n",
            self.namespace,
            "exec",
            pod,
            "--",
            "curl",
            "-s",
            "-m",
            "10",
            "-w",
            STATUS,
        ];
        let (_, out, err) = kubectl(&[&curl, args].concat()).capture()?;
        ensure!(
            out.contains('\n'),
            "the pod {pod} could not be asked: {}",
            head(&err, 300)
        );
        Ok(status_and_body(&out))
    }

    /// Waits until the registry answers a request with no token, and says how. `helm --wait` returns when the pods are Ready, not when
    /// kube-proxy and the network plugin know the Service and the policy.
    fn registry_without_a_token(&self) -> Result<u16> {
        let url = self.registry_url();
        until(secs(60), secs(1), "the registry to answer", || {
            let answer = self.request(&url, &[])?;
            answer.map(|(status, _)| status).context("no answer")
        })
    }

    /// The document of the registry at an address, asked with the token.
    fn registry_at(&self, url: &str) -> Result<Value> {
        let token = format!("Authorization: Bearer {}", self.registry_token);
        let (status, body) = self
            .request(url, &[&token, "Accept: application/linkset+json"])?
            .with_context(|| format!("the registry at {url} did not answer"))?;
        ensure!(status == 200, "GET {url} with the token is {status}");
        let document = serde_json::from_str(&body)
            .with_context(|| format!("GET {url} is not JSON: {}", head(&body, 300)))?;
        self.seen.borrow_mut().push_str(&body);
        Ok(document)
    }

    /// The registry at an address lists exactly these services, in this order (it sorts by namespace, then name).
    fn lists_at(&self, url: &str, services: &[&str]) -> Result<Value> {
        let document = self.registry_at(url)?;
        let listed: Vec<_> = items(&document)
            .map(|item| item["service"][0].as_str().unwrap_or_default())
            .collect();
        ensure!(
            listed == services,
            "the registry at {url} lists {listed:?}, want {services:?}"
        );
        Ok(document)
    }

    /// The registry of one pod, by its own address and not through the Service, lists exactly these.
    fn pod_lists(&self, pod: &str, services: &[&str]) -> Result<()> {
        let found = self.home().read(&format!("pod/{pod}"))?;
        let ip = found["status"]["podIP"]
            .as_str()
            .with_context(|| format!("the pod {pod} has no IP"))?;
        self.lists_at(&format!("http://{ip}:8080/registry/v1/agents"), services)
            .map(drop)
    }

    // ---- the end ----

    /// The log of an operator's pod, or nothing when the pod is gone. A log that is empty or is not the operator's is an error, and so
    /// is a panic. (The panic's own message, not the word: a harmless sentence may hold it.)
    fn operator_log(&self, pod: &str) -> Result<Option<String>> {
        const OWN: &str = "the caches are synced";
        let (code, log, err) =
            kubectl(&["-n", self.namespace, "logs", pod, "--tail=-1"]).capture()?;
        if code != 0 {
            return Ok(None);
        }
        let log = plain(&log);
        ensure!(
            !log.is_empty(),
            "the log of {pod} is empty: {}",
            head(&err, 300)
        );
        ensure!(
            log.contains(OWN),
            "the log of {pod} does not hold '{OWN}', which the operator logs when its caches have listed the cluster: it is not the operator's, or it did not start"
        );
        ensure!(
            !log.contains("panicked at"),
            "the log of {pod} holds a panic ('panicked at')"
        );
        Ok(Some(log))
    }

    /// The log of the operator that has one replica.
    fn only_operator_log(&self) -> Result<String> {
        let pods = self.ready_pods()?;
        let pod = pods.first().context("the operator has no Ready pod")?;
        self.operator_log(pod)?
            .with_context(|| format!("the log of {pod} was not read"))
    }

    fn holds_a_secret(&self, text: &str) -> bool {
        self.secrets
            .borrow()
            .iter()
            .any(|secret| text.contains(secret))
    }

    /// No secret value of the run is in these texts, nor in an answer of the registry.
    fn holds_no_secret(&self, logs: &[String]) -> Result<()> {
        let seen = self.seen.borrow();
        ensure!(
            !seen.is_empty(),
            "no registry answer was recorded: a scan of nothing would pass"
        );
        for text in logs.iter().chain([&*seen]) {
            ensure!(
                !self.holds_a_secret(text),
                "a secret value of this run is in a log or in an answer of the registry"
            );
        }
        Ok(())
    }

    /// What the cluster says, for whoever reads the failure.
    fn diagnostics(&self) {
        let show = |title: &str, args: &[&str], last: usize| {
            println!("--- {title}");
            let (out, err) = match kubectl(&[&["-n", self.namespace], args].concat()).capture() {
                Ok((_, out, err)) => (out, err),
                Err(err) => (String::new(), format!("{err:#}")),
            };
            let text = self.redact(&format!("{out}{err}"));
            let lines: Vec<_> = text.lines().filter(|line| !holds_a_login(line)).collect();
            println!("{}", lines[lines.len().saturating_sub(last)..].join("\n"));
        };
        println!("::group::what the cluster says");
        show(
            self.namespace,
            &[
                "get",
                "agentservices,agentconfigs,deployments,statefulsets,services,configmaps,pods,networkpolicies,roles,rolebindings,serviceaccounts,poddisruptionbudgets,leases",
            ],
            200,
        );
        show("the leases", &["get", "leases", "-o", "yaml"], 60);
        show("the services", &["get", "agentservice", "-o", "yaml"], 80);
        show(
            "the events",
            &["get", "events", "--sort-by=.lastTimestamp"],
            60,
        );
        println!("::endgroup::\n::group::the operator's logs");
        let selector = format!("app.kubernetes.io/name={RELEASE}");
        show(
            "the operator",
            &["logs", "-l", &selector, "--prefix", "--tail=120"],
            400,
        );
        println!("::endgroup::");
    }
}

/// One namespace of a run.
#[derive(Clone, Copy)]
struct Place<'a> {
    run: &'a Run,
    name: &'a str,
}

impl Place<'_> {
    /// `kubectl` in the release's namespace, which must succeed.
    fn kubectl(&self, args: &[&str]) -> Result<String> {
        run_kubectl(&[&["-n", self.name], args].concat())
    }

    fn find(&self, resource: &str) -> Result<Option<Value>> {
        find(&["-n", self.name, resource])
    }

    /// An object that must be there.
    fn read(&self, resource: &str) -> Result<Value> {
        self.find(resource)?
            .with_context(|| format!("{} has no {resource}", self.name))
    }

    /// Applies an object with this test's label, unless one is there that the test did not make.
    fn apply(&self, mut object: Value) -> Result<()> {
        object["metadata"]["namespace"] = json!(self.name);
        self.run.put(object, &["-n", self.name])
    }

    /// Makes a Secret and reads it back: a scan for a value that no Secret holds would prove nothing.
    fn secret(&self, name: &str, entries: &[(&str, &str)]) -> Result<()> {
        let data: serde_json::Map<_, _> = entries
            .iter()
            .map(|(key, value)| ((*key).to_string(), json!(value)))
            .collect();
        self.apply(json!({
            "apiVersion": "v1", "kind": "Secret", "metadata": {"name": name}, "stringData": data,
        }))?;
        for (key, value) in entries {
            let template = format!("go-template={{{{index .data {key:?} | base64decode}}}}");
            let held = self.kubectl(&["get", "secret", name, "-o", &template])?;
            ensure!(
                held == *value,
                "{key} of the Secret {name} is not this run's"
            );
        }
        Ok(())
    }

    /// Waits until the AgentService is Ready with its four conditions True and its pod is Ready, or is in a state that waiting does not
    /// improve. Says how long it took.
    fn await_ready(&self, name: &str) -> Result<Duration> {
        self.await_ready_in(name, ready_timeout("300"))
    }

    fn await_ready_in(&self, name: &str, limit: Duration) -> Result<Duration> {
        let start = Instant::now();
        let resource = format!("agentservice/{name}");
        let selector = format!("app.kubernetes.io/instance={name}");
        let mut blocked = 0;
        let service = loop {
            let service = self.read(&resource)?;
            let state = service["status"]["state"].as_str().unwrap_or("none");
            if state == "Ready" {
                break service;
            }
            ensure!(
                start.elapsed() < limit,
                "{name} is not Ready after {}s (state: {state})",
                limit.as_secs()
            );
            // Blocked is the operator refusing the spec or a missing object: waiting does not help. Three looks in a row, so that the
            // first pass that runs before its AgentConfig is visible is not taken for a refusal.
            blocked = if state == "Blocked" { blocked + 1 } else { 0 };
            ensure!(
                blocked < 3,
                "{name} is Blocked: {}",
                service["status"]["conditions"]
            );
            println!("     {}s: {name} is {state}", start.elapsed().as_secs());
            std::thread::sleep(secs(5));
        };
        self.kubectl(&[
            "wait",
            "pod",
            "-l",
            &selector,
            "--for=condition=Ready",
            "--timeout=180s",
        ])?;
        for name in ["ConfigResolved", "StoreReady", "RuntimeReady", "Ready"] {
            ensure!(
                condition(&service, name),
                "condition {name} of {resource} is not True"
            );
        }
        Ok(start.elapsed())
    }

    /// Applies the Secrets that an agent of these tests names.
    fn agent_secrets(&self, values: &AgentValues) -> Result<()> {
        self.secret(
            AGENT_SECRET,
            &[
                ("A2A_BEARER_TOKENS", &values.bearer),
                ("MODEL_API_KEY", &values.model_key),
            ],
        )?;
        self.secret(LEDGER_SECRET, &[("uri", &values.ledger)])
    }

    /// Waits until an object is what it has to be, and gives it.
    fn await_object(
        &self,
        resource: &str,
        limit: Duration,
        what: &str,
        holds: impl Fn(&Value) -> bool,
    ) -> Result<Value> {
        until(limit, POLL, &format!("{resource} {what}"), || {
            let object = self.read(resource)?;
            ensure!(holds(&object), "its status is {}", object["status"]);
            Ok(object)
        })
    }

    /// Applies an AgentService: one worker, its bearer and its ledger from the Secrets above, readable from the release's namespace.
    fn service(&self, name: &str, title: &str, about: &str, tag: &str) -> Result<()> {
        self.ours(
            "AgentService",
            name,
            self.service_spec(name, title, about, tag),
        )
    }

    fn service_spec(&self, name: &str, title: &str, about: &str, tag: &str) -> Value {
        json!({
                "description": about,
                "configRef": {"name": name},
                "interfaces": {"a2a": {
                    "enabled": true,
                    "bearerTokensSecretRef": {"name": AGENT_SECRET, "key": "A2A_BEARER_TOKENS"},
                }},
                "scaling": {"topology": "combined", "workers": 1},
                "store": {"postgres": {"secretRef": {"name": LEDGER_SECRET, "key": "uri"}}},
                "access": {"allowFrom": [{"namespaceSelector": {
                    "matchLabels": {"kubernetes.io/metadata.name": self.run.namespace},
                }}]},
                "registry": {"title": title, "tags": ["e2e", tag]},
        })
    }

    /// Applies an object of a kind of the platform.
    fn ours(&self, kind: &str, name: &str, spec: Value) -> Result<()> {
        self.apply(json!({
            "apiVersion": "agents.vymalo.com/v1alpha1",
            "kind": kind,
            "metadata": {"name": name},
            "spec": spec,
        }))
    }

    /// Applies the AgentConfig of a harness, with the little that the stand-in needs.
    fn config(&self, name: &str, mut spec: Value) -> Result<()> {
        spec["environment"]["resources"] = json!({
            "requests": {"cpu": "10m", "memory": "32Mi"},
            "limits": {"memory": "64Mi"},
        });
        self.ours("AgentConfig", name, spec)
    }

    /// Applies a folder agent on the stand-in image: its AgentService and its AgentConfig. Every secret is a reference.
    fn folder_agent(&self, name: &str, title: &str, about: &str, tag: &str) -> Result<()> {
        self.service(name, title, about, tag)?;
        let mut spec = folder(name, title, about);
        spec["environment"] = json!({"image": {"ref": stand_in()}});
        self.config(name, spec)
    }
}

/// Whether a line holds a connection string with a password: one that the operator made may not be known to the run yet.
fn holds_a_login(line: &str) -> bool {
    line.split("://").skip(1).any(|rest| {
        let authority = rest.split(['/', ' ']).next().unwrap_or_default();
        authority
            .split_once('@')
            .is_some_and(|(user, _)| user.contains(':'))
    })
}

/// The harness and the model of a folder agent: the spec of its AgentConfig without the environment.
fn folder(name: &str, title: &str, about: &str) -> Value {
    let instructions = format!(
        "---\nname: {name}\ndescription: {about}\ncard:\n  name: {title}\n---\nYou are {title}.\n"
    );
    json!({
        "harness": {"type": "adam-rs", "adam": {
            "binary": "adam-agent",
            "agent": {"folder": {"files": {"instructions.md": instructions}}},
        }},
        "model": {
            "model": "e2e-model",
            "baseUrl": {"value": "https://model.invalid/v1"},
            "apiKeySecretRef": {"name": AGENT_SECRET, "key": "MODEL_API_KEY"},
        },
    })
}

/// The entries of a registry's document.
fn items(document: &Value) -> impl Iterator<Item = &Value> {
    document["linkset"][0]["item"]
        .as_array()
        .into_iter()
        .flatten()
}

/// How long an agent, or the operator's replicas, may take to be Ready: what the environment says, or these seconds.
fn ready_timeout(default: &str) -> Duration {
    secs(
        setting("READY_TIMEOUT_SECS", default)
            .parse()
            .unwrap_or(300),
    )
}

/// Undoes what a run made, in the order that lets the operator, which is still there, run the finalizers of the agents.
fn clean_up(label: &str, release_namespace: &str) {
    let list = |args: &[&str]| -> Vec<String> {
        let (_, out, _) = kubectl(&[args, &["-o", "name"]].concat())
            .capture()
            .unwrap_or_default();
        out.lines().map(String::from).collect()
    };
    let names = |args: &[&str]| list(&[args, &["-l", label]].concat());
    let namespaces = names(&["get", "namespace"]);
    let short = |name: &str| name.trim_start_matches("namespace/").to_string();
    for namespace in namespaces.iter().map(|n| short(n)) {
        // All of them: the Platform API makes objects without the test's label. No CRDs, no objects: the run stopped before them.
        let _ = kubectl(&[
            "-n",
            &namespace,
            "delete",
            OUR_KINDS,
            "--all",
            "--ignore-not-found",
            "--wait=true",
            "--timeout=120s",
        ])
        .capture();
        // A finalizer that did not run (the operator was not there) must not keep the object, nor the namespace, for the next run.
        for left in list(&["-n", &namespace, "get", OUR_KINDS]) {
            let patch = r#"{"metadata":{"finalizers":null}}"#;
            undo(&kubectl(&[
                "-n",
                &namespace,
                "patch",
                &left,
                "--type=merge",
                "-p",
                patch,
            ]));
        }
    }
    if namespaces.iter().any(|n| short(n) == release_namespace) {
        undo(&Cmd::new("helm").args([
            "uninstall",
            RELEASE,
            "--namespace",
            release_namespace,
            "--ignore-not-found",
            "--timeout",
            "120s",
        ]));
    }
    for binding in names(&["get", "clusterrolebinding"]) {
        undo(&kubectl(&["delete", &binding, "--ignore-not-found"]));
    }
    if !names(&["get", "apiservice"]).is_empty() {
        metrics_server::remove(label);
    }
    if !names(&["get", "node"]).is_empty() {
        let (made_by, node_type) = (format!("{MADE_BY}-"), format!("{}-", NODE_TYPE.0));
        undo(&kubectl(&[
            "label", "node", "-l", label, &made_by, &node_type,
        ]));
    }
    for namespace in &namespaces {
        undo(&kubectl(&[
            "delete",
            namespace,
            "--ignore-not-found",
            "--wait=false",
        ]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_loses_its_colours_and_nothing_else() {
        assert_eq!(
            plain("\u{1b}[2m12:00\u{1b}[0m \u{1b}[1;32mINFO\u{1b}[0m [x] m"),
            "12:00 INFO [x] m"
        );
        assert_eq!(plain("no colour"), "no colour");
    }

    #[test]
    fn the_forwarded_port_is_read_from_what_kubectl_printed() {
        let log = "Forwarding from 127.0.0.1:43 -> 9090\nForwarding from [::1]:43 -> 9090\n";
        assert_eq!(forwarded(log), Some(43));
        assert_eq!(forwarded("error: no such pod\n"), None);
    }

    #[test]
    fn a_secret_value_is_not_shown() {
        let run = Run::new("t", "n").unwrap();
        run.hide("s3cret".into());
        assert_eq!(run.redact("a\nkey=s3cret\nb"), "a\nkey=[a secret value]\nb");
        assert!(
            !run.redact(&run.registry_token)
                .contains(&run.registry_token)
        );
    }

    #[test]
    fn a_line_with_a_password_in_a_url_is_known() {
        assert!(holds_a_login("x postgresql://a:b@h:5432/d y"));
        assert!(!holds_a_login("http://h:8080/a@b and me@h"));
    }

    #[test]
    fn a_leak_in_a_log_or_an_answer_is_found_and_a_scan_of_nothing_is_refused() {
        let run = Run::new("t", "n").unwrap();
        run.hide("s3cret".into());
        assert!(run.holds_no_secret(&["log".into()]).is_err());
        run.seen.borrow_mut().push_str("{}");
        assert!(run.holds_no_secret(&["log".into()]).is_ok());
        assert!(run.holds_no_secret(&["a s3cret".into()]).is_err());
        run.seen.borrow_mut().push_str("s3cret");
        assert!(run.holds_no_secret(&["log".into()]).is_err());
    }

    #[test]
    fn waiting_ends_with_the_last_reason() {
        let mut left = 2;
        let two = until(secs(5), Duration::ZERO, "x", || {
            left -= 1;
            ensure!(left == 0, "not yet");
            Ok(left)
        });
        assert_eq!(two.unwrap(), 0);
        let never = until(Duration::ZERO, Duration::ZERO, "x", || -> Result<()> {
            bail!("why")
        });
        assert!(never.unwrap_err().to_string().contains("why"));
    }
}
