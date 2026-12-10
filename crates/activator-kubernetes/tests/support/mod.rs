//! A fake API server for `AgentService`s: a `tower` service behind a real `kube::Client`, so the adapters' requests are the real
//! ones (a `GET`, a merge `PATCH`, a list and a watch on the `agentservices` of any namespace) and what they do with the answers is
//! the real code.
//!
//! It keeps each object by namespace and name with a `resourceVersion` that every write moves, and a log of the changes, which a
//! watch reads from the version it is given (and waits a moment for the next one, then ends, as a server that has nothing to say
//! does). It is not an API server: no validation, no admission, no other kind.
//!
//! A test can make a `GET` of one object or every list fail ([`Fake::fail_get`], [`Fake::fail_list`]), and let a pretend operator
//! answer a wake ([`Fake::wakes_after`]): when the `wake-at` annotation of that object is patched, its status becomes `Ready`
//! with no sleep record after a delay.

#![allow(dead_code)] // each test file uses part of it

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http::{Request, Response};
use http_body_util::Full;
use kube::Client;
use kube::client::Body;
use serde_json::{Value, json};
use tower::service_fn;

const GROUP: &str = "/apis/agents.vymalo.com/v1alpha1";

/// One request.
#[derive(Clone, Debug)]
pub struct Call {
    pub method: String,
    pub path: String,
    pub query: String,
    pub content_type: Option<String>,
    pub body: Option<Value>,
}

type Key = (String, String);

#[derive(Default)]
struct State {
    objects: BTreeMap<Key, Value>,
    /// The changes, newest last: version, `ADDED`/`MODIFIED`/`DELETED`, the object.
    log: Vec<(u64, &'static str, Value)>,
    version: u64,
    calls: Vec<Call>,
    fail_get: BTreeMap<Key, u16>,
    fail_list: Option<u16>,
    /// A pretend operator: after this long a patched object is `Ready`.
    wakes: BTreeMap<Key, Duration>,
}

/// The state of the fake: a `watch` channel used as a cell, because the fake is driven from synchronous setters and readers as
/// well as from its async handler. `send_modify` changes the value in place from any thread, with no receiver and no wait.
struct Cell<T>(tokio::sync::watch::Sender<T>);

impl<T> Cell<T> {
    fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let mut out = None;
        self.0.send_modify(|state| out = Some(f(state)));
        out.expect("send_modify runs its closure")
    }
}

/// The fake server. Clones share one state.
#[derive(Clone)]
pub struct Fake {
    state: Arc<Cell<State>>,
    /// The latest version, for a watch that waits for the next change.
    latest: Arc<tokio::sync::watch::Sender<u64>>,
}

impl Default for Fake {
    fn default() -> Self {
        Self::new()
    }
}

/// The base of an `AgentService` object, `spec` valid for the typed read.
pub fn agent(ns: &str, name: &str) -> Value {
    json!({
        "apiVersion": "agents.vymalo.com/v1alpha1",
        "kind": "AgentService",
        "metadata": {"name": name, "namespace": ns},
        "spec": {
            "configRef": {"name": "c"},
            "interfaces": {"a2a": {"enabled": true, "bearerTokensSecretRef": {"name": "s", "key": "k"}}},
            "store": {"postgres": {"secretRef": {"name": "db", "key": "uri"}}},
            "registry": {"title": "CODER", "tags": ["x"]},
            "scaling": {"idleTimeout": "10m"},
        },
    })
}

/// An agent that is awake and `Ready`.
pub fn ready(ns: &str, name: &str) -> Value {
    let mut o = agent(ns, name);
    o["status"] = json!({"runtime": {"provider": "kubernetes", "phase": "Ready", "replicas": 1}});
    o
}

/// An agent that sleeps: scaled to zero, with its record.
pub fn sleeping(ns: &str, name: &str) -> Value {
    let mut o = agent(ns, name);
    o["status"] = json!({
        "runtime": {"provider": "kubernetes", "phase": "Sleeping", "replicas": 0},
        "sleep": {"since": "2026-12-09T08:00:00Z", "wakeAtSeen": "2026-12-09T07:00:00Z"},
    });
    o
}

impl Fake {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Cell(tokio::sync::watch::Sender::new(State::default()))),
            latest: Arc::new(tokio::sync::watch::Sender::new(0)),
        }
    }

    /// A client whose requests go to this fake.
    pub fn client(&self) -> Client {
        let fake = self.clone();
        Client::new(
            service_fn(move |req: Request<Body>| {
                let fake = fake.clone();
                async move { Ok::<_, Infallible>(fake.handle(req).await) }
            }),
            "default",
        )
    }

    fn key(object: &Value) -> Key {
        (
            object["metadata"]["namespace"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            object["metadata"]["name"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        )
    }

    /// Make or replace an object, as another writer would have; the watchers see it.
    pub fn put(&self, mut object: Value) {
        let key = Self::key(&object);
        let version = self.state.with(|s| {
            s.version += 1;
            object["metadata"]["resourceVersion"] = json!(s.version.to_string());
            object["metadata"]["uid"] = json!(format!("uid-{}-{}", key.0, key.1));
            let event = if s.objects.contains_key(&key) {
                "MODIFIED"
            } else {
                "ADDED"
            };
            s.objects.insert(key, object.clone());
            s.log.push((s.version, event, object));
            s.version
        });
        self.latest.send_replace(version);
    }

    /// Change what the object's status says, as the operator would.
    pub fn set_status(&self, ns: &str, name: &str, status: Option<Value>) {
        let mut object = self.get(ns, name).expect("the object is there");
        match status {
            Some(status) => object["status"] = status,
            None => {
                object.as_object_mut().expect("an object").remove("status");
            }
        }
        self.put(object);
    }

    /// Delete an object; the watchers see it go.
    pub fn remove(&self, ns: &str, name: &str) {
        let version = self.state.with(|s| {
            let removed = s.objects.remove(&(ns.to_owned(), name.to_owned()));
            removed.map(|object| {
                s.version += 1;
                s.log.push((s.version, "DELETED", object));
                s.version
            })
        });
        if let Some(version) = version {
            self.latest.send_replace(version);
        }
    }

    /// The object, as the server holds it.
    pub fn get(&self, ns: &str, name: &str) -> Option<Value> {
        self.state
            .with(|s| s.objects.get(&(ns.to_owned(), name.to_owned())).cloned())
    }

    /// Every request, in order.
    pub fn calls(&self) -> Vec<Call> {
        self.state.with(|s| s.calls.clone())
    }

    /// The `PATCH` requests, in order.
    pub fn patches(&self) -> Vec<Call> {
        self.calls()
            .into_iter()
            .filter(|c| c.method == "PATCH")
            .collect()
    }

    /// Answer a `GET` of this object with `code` from now on.
    pub fn fail_get(&self, ns: &str, name: &str, code: u16) {
        self.state
            .with(|s| s.fail_get.insert((ns.to_owned(), name.to_owned()), code));
    }

    /// Answer every list and watch with `code` until [`mend_list`](Self::mend_list).
    pub fn fail_list(&self, code: u16) {
        self.state.with(|s| s.fail_list = Some(code));
    }

    pub fn mend_list(&self) {
        self.state.with(|s| s.fail_list = None);
    }

    /// A pretend operator: when this object's `wake-at` is patched, it is `Ready` after `after`.
    pub fn wakes_after(&self, ns: &str, name: &str, after: Duration) {
        self.state
            .with(|s| s.wakes.insert((ns.to_owned(), name.to_owned()), after));
    }

    async fn handle(&self, req: Request<Body>) -> Response<Full<Bytes>> {
        let (parts, body) = req.into_parts();
        let bytes = body.collect_bytes().await.unwrap_or_default();
        let call = Call {
            method: parts.method.as_str().to_owned(),
            path: parts.uri.path().to_owned(),
            query: parts.uri.query().unwrap_or_default().to_owned(),
            content_type: parts
                .headers
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned),
            body: serde_json::from_slice(&bytes).ok(),
        };
        self.state.with(|s| s.calls.push(call.clone()));
        let Some(rest) = call.path.strip_prefix(GROUP) else {
            return status(404, "not a path of the fake", "NotFound");
        };
        let segments: Vec<&str> = rest.trim_start_matches('/').split('/').collect();
        let params: BTreeMap<String, String> = url::form_urlencoded::parse(call.query.as_bytes())
            .into_owned()
            .collect();
        match (call.method.as_str(), segments.as_slice()) {
            ("GET", ["namespaces", ns, "agentservices", name]) => self.read(ns, name),
            ("GET", ["namespaces", ns, "agentservices"]) => {
                if let Some(code) = self.state.with(|s| s.fail_list) {
                    return status(code, "the fake fails lists on purpose", "InternalError");
                }
                if params.get("watch").is_some_and(|w| w == "true") {
                    self.watch(ns, &params).await
                } else {
                    self.list(ns, &params)
                }
            }
            ("PATCH", ["namespaces", ns, "agentservices", name]) => self.patch(ns, name, &call),
            _ => status(405, "not served by the fake", "MethodNotAllowed"),
        }
    }

    fn read(&self, ns: &str, name: &str) -> Response<Full<Bytes>> {
        self.state.with(|s| {
            let key = (ns.to_owned(), name.to_owned());
            if let Some(code) = s.fail_get.get(&key) {
                return status(
                    *code,
                    "the fake fails this read on purpose",
                    "InternalError",
                );
            }
            match s.objects.get(&key) {
                Some(object) => respond(200, object),
                None => not_found(name),
            }
        })
    }

    fn matches(selector: Option<&String>, object: &Value) -> bool {
        match selector.and_then(|s| s.strip_prefix("metadata.name=")) {
            Some(name) => object["metadata"]["name"] == json!(name),
            None => true,
        }
    }

    fn list(&self, ns: &str, params: &BTreeMap<String, String>) -> Response<Full<Bytes>> {
        self.state.with(|s| {
            let items: Vec<&Value> = s
                .objects
                .iter()
                .filter(|((n, _), o)| n == ns && Self::matches(params.get("fieldSelector"), o))
                .map(|(_, o)| o)
                .collect();
            respond(
                200,
                &json!({
                    "apiVersion": "agents.vymalo.com/v1alpha1",
                    "kind": "AgentServiceList",
                    "metadata": {"resourceVersion": s.version.to_string()},
                    "items": items,
                }),
            )
        })
    }

    /// The changes after `resourceVersion`; none yet, and it waits for one (a moment), then ends with what it has.
    async fn watch(&self, ns: &str, params: &BTreeMap<String, String>) -> Response<Full<Bytes>> {
        let since: u64 = params
            .get("resourceVersion")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let mut changes = self.latest.subscribe();
        let _ = tokio::time::timeout(
            Duration::from_millis(200),
            changes.wait_for(|latest| *latest > since),
        )
        .await;
        let lines = self.state.with(|s| {
            s.log
                .iter()
                .filter(|(v, _, o)| {
                    *v > since
                        && o["metadata"]["namespace"] == json!(ns)
                        && Self::matches(params.get("fieldSelector"), o)
                })
                .map(|(_, kind, object)| json!({"type": kind, "object": object}).to_string())
                .collect::<Vec<_>>()
        });
        let mut body = lines.join("\n");
        body.push('\n');
        Response::builder()
            .status(200)
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(body)))
            .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())))
    }

    fn patch(&self, ns: &str, name: &str, call: &Call) -> Response<Full<Bytes>> {
        let key = (ns.to_owned(), name.to_owned());
        let (response, after) = self.state.with(|s| {
            let Some(mut object) = s.objects.get(&key).cloned() else {
                return (not_found(name), None);
            };
            let Some(patch) = call.body.clone() else {
                return (status(400, "no body", "BadRequest"), None);
            };
            merge(&mut object, &patch);
            s.version += 1;
            object["metadata"]["resourceVersion"] = json!(s.version.to_string());
            s.objects.insert(key.clone(), object.clone());
            s.log.push((s.version, "MODIFIED", object.clone()));
            let after = patch["metadata"]["annotations"]["agents.vymalo.com/wake-at"]
                .is_string()
                .then(|| s.wakes.get(&key).copied())
                .flatten();
            self.latest.send_replace(s.version);
            (respond(200, &object), after)
        });
        if let Some(after) = after {
            let fake = self.clone();
            let (ns, name) = (ns.to_owned(), name.to_owned());
            tokio::spawn(async move {
                tokio::time::sleep(after).await;
                if fake.get(&ns, &name).is_some() {
                    fake.set_status(
                        &ns,
                        &name,
                        Some(json!({"runtime": {"provider": "kubernetes", "phase": "Ready", "replicas": 1}})),
                    );
                }
            });
        }
        response
    }
}

/// A JSON merge patch (RFC 7386).
fn merge(target: &mut Value, patch: &Value) {
    let Value::Object(patch) = patch else {
        *target = patch.clone();
        return;
    };
    if !target.is_object() {
        *target = json!({});
    }
    let Some(target) = target.as_object_mut() else {
        return;
    };
    for (key, value) in patch {
        if value.is_null() {
            target.remove(key);
        } else {
            merge(target.entry(key.clone()).or_insert(Value::Null), value);
        }
    }
}

fn respond(code: u16, body: &Value) -> Response<Full<Bytes>> {
    Response::builder()
        .status(code)
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(
            serde_json::to_vec(body).unwrap_or_default(),
        )))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())))
}

fn status(code: u16, message: &str, reason: &str) -> Response<Full<Bytes>> {
    respond(
        code,
        &json!({"apiVersion": "v1", "kind": "Status", "status": "Failure", "metadata": {},
                "message": message, "reason": reason, "code": code}),
    )
}

/// What an API server answers for an object that is not there: a `Status` whose `details` name it.
fn not_found(name: &str) -> Response<Full<Bytes>> {
    respond(
        404,
        &json!({"apiVersion": "v1", "kind": "Status", "status": "Failure", "metadata": {},
                "message": format!("agentservices.agents.vymalo.com \"{name}\" not found"),
                "reason": "NotFound", "code": 404,
                "details": {"name": name, "group": "agents.vymalo.com", "kind": "agentservices"}}),
    )
}
