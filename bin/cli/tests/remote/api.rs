//! The real router of the Platform API over the `Memory` ports, on `127.0.0.1:0`, and the built `aapctl` run against it.
//!
//! The server lives on a runtime of its own that the `Api` owns: a test is plain synchronous code that runs a child process, and
//! the server stops when the test ends. **The child's proxy variables are removed and `NO_PROXY` is set to the loopback**: the
//! machine that wrote these tests sets `HTTPS_PROXY`, and a request to the test's own server must not go through it.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use std::time::{Duration, Instant};
use tokio::sync::watch;

use aap_forms::{AgentForm, Defaults, ModelEndpointForm, ToolServerForm, to_resources};
use aap_platform_api::{ApiState, router};
use aap_ports::memory::{MemoryAuthenticator, MemoryObjects};
use aap_ports::{
    Agent, AgentDraft, AgentEvents, AgentObjects, ETag, ObjectsError, OfferedSecret, Precondition,
    SharedDraft, SharedKind, Stored,
};
use serde_json::{Value, json};

pub const NS: &str = "another-agentic-system";

/// A bearer token that is long and unlike anything else in an answer: a test that finds any 16 characters of it in a stream has
/// found a leak.
pub const TOKEN: &str = "ey.aapctl-sentinel-9f3c71d2b84e60a5-c1d8e2f7a39b4650.sig";

/// A command stops after this long.
const CHILD_LIMIT: Duration = Duration::from_secs(60);

pub use crate::common::Out;

pub fn defaults_json() -> Value {
    json!({
        "namespace": NS,
        "store": { "cnpg": { "instances": 1, "storage": { "size": "5Gi" } } },
        "a2aBearer": { "name": "agent-a2a", "key": "AGENT_REGISTRY_AGENT_TOKEN" },
        "allowFrom": [
            { "namespaceSelector": { "matchLabels": { "kubernetes.io/metadata.name": NS } } }
        ],
        "security": { "runAsUser": 10001, "runAsGroup": 10001, "fsGroup": 10001 },
        "coder": {
            "gitAuthor": { "name": "bot", "email": "bot@users.noreply.github.com" },
            "allowedRepoHosts": ["github.com"],
            "githubApiUrl": "https://api.github.com",
            "githubMcp": { "sidecar": true, "port": 8082 }
        },
        "folder": {}
    })
}

pub fn defaults() -> Defaults {
    serde_json::from_value(defaults_json()).unwrap()
}

pub fn all_permissions() -> Vec<&'static str> {
    aap_api::permission::ALL.to_vec()
}

// ----------------------------------------------------------------------- a store that can be made to move

/// Runs `f` on what a `watch` channel holds, in place. The hooks are set by a test thread that is not async and read by the
/// store's async methods, so no async lock can hold them; `send_modify` changes the value from any thread with no receiver and
/// no wait. `f` must not touch the same channel again.
fn with<T, R>(cell: &watch::Sender<T>, f: impl FnOnce(&mut T) -> R) -> R {
    let mut out = None;
    cell.send_modify(|value| out = Some(f(value)));
    out.expect("send_modify runs its closure")
}

type Hook = Box<dyn FnOnce(&MemoryObjects) + Send + Sync>;
type EveryHook = Box<dyn FnMut(&MemoryObjects) + Send + Sync>;

/// Labels and annotations the store's answers carry that the API never wrote (a person's own label, a tool's annotation), as a
/// cluster can hold them: `MemoryObjects` has no way to plant one.
#[derive(Clone, Default)]
pub struct Extra {
    pub labels: BTreeMap<String, String>,
    pub annotations: BTreeMap<String, String>,
}

/// `MemoryObjects` that runs one armed closure right after the next read of an agent or a shared object has been answered to the
/// API, and before the API answers the client: the moment a second writer, or the operator's status write, can get in between a
/// client's read and its write.
#[derive(Clone)]
pub struct Moving {
    inner: MemoryObjects,
    hook: Arc<watch::Sender<Option<Hook>>>,
    every: Arc<watch::Sender<Option<EveryHook>>>,
    extra: Arc<watch::Sender<Extra>>,
}

impl Moving {
    fn fire(&self) {
        let hook = self.hook.send_replace(None);
        if let Some(hook) = hook {
            hook(&self.inner);
        }
        with(&self.every, |every| {
            if let Some(every) = every.as_mut() {
                every(&self.inner);
            }
        });
    }

    fn dressed(&self, mut agent: Agent) -> Agent {
        let extra = self.extra.borrow().clone();
        for stored in std::iter::once(&mut agent.service).chain(agent.config.as_mut()) {
            stored.labels.extend(extra.labels.clone());
            stored.annotations.extend(extra.annotations.clone());
        }
        agent
    }
}

impl AgentObjects for Moving {
    async fn list_agents(&self) -> Result<Vec<Agent>, ObjectsError> {
        let all = self.inner.list_agents().await?;
        Ok(all.into_iter().map(|a| self.dressed(a)).collect())
    }
    async fn get_agent(&self, name: &str) -> Result<Option<Agent>, ObjectsError> {
        let answer = self
            .inner
            .get_agent(name)
            .await
            .map(|a| a.map(|a| self.dressed(a)));
        self.fire();
        answer
    }
    async fn put_agent(
        &self,
        draft: &AgentDraft,
        when: &Precondition,
    ) -> Result<Agent, ObjectsError> {
        self.inner.put_agent(draft, when).await
    }
    async fn delete_agent(&self, name: &str, when: &ETag) -> Result<(), ObjectsError> {
        self.inner.delete_agent(name, when).await
    }
    async fn list_orphans(&self) -> Result<Vec<Stored>, ObjectsError> {
        self.inner.list_orphans().await
    }
    async fn list_shared(&self, kind: SharedKind) -> Result<Vec<Stored>, ObjectsError> {
        self.inner.list_shared(kind).await
    }
    async fn get_shared(
        &self,
        kind: SharedKind,
        name: &str,
    ) -> Result<Option<Stored>, ObjectsError> {
        let answer = self.inner.get_shared(kind, name).await;
        self.fire();
        answer
    }
    async fn put_shared(
        &self,
        kind: SharedKind,
        draft: &SharedDraft,
        when: &Precondition,
    ) -> Result<Stored, ObjectsError> {
        self.inner.put_shared(kind, draft, when).await
    }
    async fn delete_shared(
        &self,
        kind: SharedKind,
        name: &str,
        when: &ETag,
    ) -> Result<(), ObjectsError> {
        self.inner.delete_shared(kind, name, when).await
    }
    async fn offered_secrets(&self) -> Result<Vec<OfferedSecret>, ObjectsError> {
        self.inner.offered_secrets().await
    }
    async fn agent_events(&self, name: &str) -> Result<AgentEvents, ObjectsError> {
        self.inner.agent_events(name).await
    }
    async fn list_revisions(&self, service: &str) -> Result<Vec<Stored>, ObjectsError> {
        self.inner.list_revisions(service).await
    }
    async fn get_revision(
        &self,
        service: &str,
        revision: &str,
    ) -> Result<Option<Stored>, ObjectsError> {
        self.inner.get_revision(service, revision).await
    }
}

// ----------------------------------------------------------------------- the harness

pub struct Api {
    rt: tokio::runtime::Runtime,
    pub url: String,
    pub objects: MemoryObjects,
    pub auth: MemoryAuthenticator,
    hook: Arc<watch::Sender<Option<Hook>>>,
    every: Arc<watch::Sender<Option<EveryHook>>>,
    extra: Arc<watch::Sender<Extra>>,
    /// How many requests the router has been asked, of anything.
    pub requests: Arc<AtomicUsize>,
    pub dir: PathBuf,
}

impl Api {
    /// A server with the keys of `model()` and `tool()` offered, and a token (`TOKEN`) that holds every permission.
    pub fn start(name: &str) -> Self {
        let dir = crate::common::scratch(name);
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let objects = MemoryObjects::in_namespace(NS);
        objects.offer("agent-models", "GATEWAY_API_KEY", "agent-models-es");
        objects.offer("agent-tools", "SEARCH_TOKEN", "agent-tools-es");
        objects.offer("a2a-secrets", "API_TOKEN", "a2a-secrets-es");
        let auth = MemoryAuthenticator::new();
        auth.grant(TOKEN, "tester", all_permissions());
        let hook = Arc::new(watch::Sender::new(None));
        let every = Arc::new(watch::Sender::new(None));
        let extra = Arc::new(watch::Sender::new(Extra::default()));
        let moving = Moving {
            inner: objects.clone(),
            hook: hook.clone(),
            every: every.clone(),
            extra: extra.clone(),
        };
        let requests = Arc::new(AtomicUsize::new(0));
        let counter = requests.clone();
        let state = ApiState::new(moving, auth.clone(), defaults()).unwrap();
        let app = router(state).layer(axum::middleware::from_fn(
            move |request: axum::extract::Request, next: axum::middleware::Next| {
                let counter = counter.clone();
                async move {
                    counter.fetch_add(1, Ordering::SeqCst);
                    next.run(request).await
                }
            },
        ));
        let listener = rt
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        rt.spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        Self {
            rt,
            url,
            objects,
            auth,
            hook,
            every,
            extra,
            requests,
            dir,
        }
    }

    /// Run `f` after **every** read the API makes of an agent or a shared object, until the test ends.
    pub fn after_every_read(&self, f: impl FnMut(&MemoryObjects) + Send + Sync + 'static) {
        self.every.send_replace(Some(Box::new(f)));
    }

    /// From now on every agent the store answers carries this label on both objects, and this annotation.
    pub fn dress_agents(&self, label: (&str, &str), annotation: (&str, &str)) {
        self.extra.send_modify(|extra| {
            extra.labels.insert(label.0.to_owned(), label.1.to_owned());
            extra
                .annotations
                .insert(annotation.0.to_owned(), annotation.1.to_owned());
        });
    }

    pub fn request_count(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }

    /// Run `f` once, after the next read the API makes of an agent or a shared object.
    pub fn after_next_read(&self, f: impl FnOnce(&MemoryObjects) + Send + Sync + 'static) {
        self.hook.send_replace(Some(Box::new(f)));
    }

    /// Await something of the store from a test.
    pub fn block<F: std::future::Future>(&self, f: F) -> F::Output {
        self.rt.block_on(f)
    }

    pub fn agent(&self, name: &str) -> Option<Agent> {
        self.block(self.objects.get_agent(name)).unwrap()
    }

    pub fn model(&self, name: &str) -> Option<Stored> {
        self.block(self.objects.get_shared(SharedKind::Model, name))
            .unwrap()
    }

    pub fn tool(&self, name: &str) -> Option<Stored> {
        self.block(self.objects.get_shared(SharedKind::ToolServer, name))
            .unwrap()
    }

    /// A token for `perms` (a name made up from them), granted on the server.
    pub fn token_with(&self, perms: &[&str]) -> String {
        // A token is a visible string without white space; the permissions are in its text only so that two differ.
        let token = format!("ey.aapctl-limited.{}", perms.join("+").replace(':', "_"));
        self.auth.grant(&token, "limited", perms.iter().copied());
        token
    }

    pub fn config(&self) -> PathBuf {
        self.dir.join("config.yaml")
    }

    /// `aapctl <args> --server <url> --config <dir>/config.yaml`, with `AAPCTL_TOKEN` set to `token`.
    pub fn ctl(&self, args: &[&str], token: Option<&str>) -> Out {
        self.ctl_in(args, token, None)
    }

    pub fn ctl_in(&self, args: &[&str], token: Option<&str>, stdin: Option<&str>) -> Out {
        let config = self.config();
        let mut full: Vec<&str> = args.to_vec();
        full.extend(["--server", &self.url, "--config", config.to_str().unwrap()]);
        run_binary(&full, token, stdin, &self.dir)
    }
}

/// Run the built `aapctl` with the proxy variables removed and `NO_PROXY` set to the loopback, a home and a config home of the test's
/// own, and a limit of one minute.
pub fn run_binary(args: &[&str], token: Option<&str>, stdin: Option<&str>, home: &Path) -> Out {
    run_binary_env(args, token, stdin, home, &[])
}

/// [`run_binary`] with more variables set in the child, after the defaults (so `("NO_PROXY", "")` takes the loopback out of the
/// proxy's exceptions, and `("HTTP_PROXY", ...)` names one).
pub fn run_binary_env(
    args: &[&str],
    token: Option<&str>,
    stdin: Option<&str>,
    home: &Path,
    env: &[(&str, &str)],
) -> Out {
    let mut command = Command::new(env!("CARGO_BIN_EXE_aapctl"));
    command.args(args);
    for var in [
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "ALL_PROXY",
        "all_proxy",
        "NO_PROXY",
        "no_proxy",
        "AAPCTL_TOKEN",
        "XDG_CONFIG_HOME",
    ] {
        command.env_remove(var);
    }
    command.env("NO_PROXY", "127.0.0.1,localhost");
    command.env("HOME", home);
    if let Some(token) = token {
        command.env("AAPCTL_TOKEN", token);
    }
    for (k, v) in env {
        command.env(k, v);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut input = child.stdin.take().unwrap();
        if let Some(text) = stdin {
            // A command that refuses before it reads its input has closed the pipe: that is its answer, not a fault of the test.
            let _ = input.write_all(text.as_bytes());
        }
    }
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let out_thread = std::thread::spawn(move || {
        let mut s = String::new();
        stdout.read_to_string(&mut s).unwrap();
        s
    });
    let err_thread = std::thread::spawn(move || {
        let mut s = String::new();
        stderr.read_to_string(&mut s).unwrap();
        s
    });
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(
            started.elapsed() < CHILD_LIMIT,
            "aapctl {args:?} did not finish in {CHILD_LIMIT:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    Out {
        code: status.code().unwrap(),
        stdout: out_thread.join().unwrap(),
        stderr: err_thread.join().unwrap(),
    }
}

// ----------------------------------------------------------------------- the documents of a file

pub fn model_form(name: &str) -> ModelEndpointForm {
    serde_json::from_value(json!({
        "name": name,
        "title": "Gateway",
        "baseUrl": { "value": "https://gateway.example.com/v1" },
        "apiKey": { "secret": "agent-models", "key": "GATEWAY_API_KEY" },
        "models": ["chat-model", "coding-model"]
    }))
    .unwrap()
}

pub fn tool_form(name: &str) -> ToolServerForm {
    serde_json::from_value(json!({
        "name": name,
        "title": "Docs",
        "url": "https://docs.example.com/mcp",
        "optional": true
    }))
    .unwrap()
}

pub fn folder_form(name: &str, title: &str) -> AgentForm {
    folder_form_with(name, title, &[])
}

pub fn folder_form_with(name: &str, title: &str, tools: &[&str]) -> AgentForm {
    serde_json::from_value(json!({
        "name": name,
        "title": title,
        "tags": ["chat"],
        "toolServers": tools,
        "model": { "endpoint": "gateway", "model": "chat-model" },
        "audience": ["*"],
        "agent": { "kind": "folder", "files": { "instructions.md": "---\nname: chat\n---\nYour name is Chat.\n" } }
    }))
    .unwrap()
}

pub fn model_doc(name: &str) -> Value {
    serde_json::to_value(model_form(name).to_resource(NS)).unwrap()
}

pub fn tool_doc(name: &str) -> Value {
    serde_json::to_value(tool_form(name).to_resource(NS)).unwrap()
}

/// The two objects of a folder agent as the dashboard would write them with the deployment's defaults, which are what a create
/// by the API writes.
pub fn agent_docs(name: &str, title: &str) -> Vec<Value> {
    agent_docs_with(name, title, &[])
}

/// The two objects of an image that serves A2A itself (K11b, AD-054), as the API writes them with the
/// deployment's defaults: no model, its own image, and a variable of each kind.
pub fn a2a_docs(name: &str) -> Vec<Value> {
    let form: AgentForm = serde_json::from_value(json!({
        "name": name,
        "title": "A2A",
        "tags": ["a2a"],
        "agent": {
            "kind": "a2a",
            "image": "ghcr.io/example/a2a:sha-1234567",
            "env": [
                { "name": "LOG_LEVEL", "value": "info" },
                { "name": "API_TOKEN", "secret": { "secret": "a2a-secrets", "key": "API_TOKEN" } }
            ]
        }
    }))
    .unwrap();
    let deployment = defaults().deployment_for(form.kind(), name);
    let resources = to_resources(&form, &deployment, NS);
    vec![
        serde_json::to_value(&resources.config).unwrap(),
        serde_json::to_value(&resources.service).unwrap(),
    ]
}

pub fn agent_docs_with(name: &str, title: &str, tools: &[&str]) -> Vec<Value> {
    let form = folder_form_with(name, title, tools);
    let deployment = defaults().deployment_for(form.kind(), name);
    let resources = to_resources(&form, &deployment, NS);
    vec![
        serde_json::to_value(&resources.config).unwrap(),
        serde_json::to_value(&resources.service).unwrap(),
    ]
}

/// A file of these documents in the test's directory.
pub fn file(dir: &Path, name: &str, docs: &[Value]) -> PathBuf {
    let path = dir.join(name);
    crate::common::write_docs(&path, docs);
    path
}

/// Put the model `gateway` and the agent `chat` there, through the API's own ports, the way an earlier apply would have.
pub fn seed_gateway_and_chat(api: &Api, title: &str) {
    let d = model_form("gateway").draft();
    api.block(
        api.objects
            .put_shared(SharedKind::Model, &d, &Precondition::DoesNotExist),
    )
    .unwrap();
    let form = folder_form("chat", title);
    let deployment = defaults().deployment_for(form.kind(), "chat");
    let draft = to_resources(&form, &deployment, NS).draft();
    api.block(api.objects.put_agent(&draft, &Precondition::DoesNotExist))
        .unwrap();
}

/// Drive a future that is ready at once (every call of `MemoryObjects` is: it holds a `std` mutex and awaits nothing) from code that
/// is already inside a runtime and cannot block on it, such as an armed hook.
pub fn now<F: std::future::Future>(f: F) -> F::Output {
    use std::task::{Context, Poll, Waker};
    let mut f = std::pin::pin!(f);
    match f.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(v) => v,
        Poll::Pending => panic!("the in-memory store awaited something"),
    }
}

/// `{key: value}` of a table's rows: the first column is the key (tests read rows by their name).
pub fn rows(table: &str) -> BTreeMap<String, Vec<String>> {
    let mut lines = table.lines();
    let _header = lines.next();
    lines
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let cols: Vec<String> = l.split_whitespace().map(str::to_owned).collect();
            (cols[0].clone(), cols)
        })
        .collect()
}
