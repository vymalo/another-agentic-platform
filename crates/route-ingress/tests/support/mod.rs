//! A fake API server: a `tower` service behind a real `kube::Client`, so the provider's requests are the real ones and
//! what it does with the answers is the real code. It keeps objects by path, answers `GET`, lists, server-side apply and
//! `DELETE`, and records every call. It is not an API server: no controller, no validation, no garbage collection (an
//! owner reference is stored and never followed) and no field ownership (an apply replaces the object). What a cluster
//! does is the cluster's to show.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::Arc;

use http::{Request, Response};
use kube::Client;
use kube::client::Body;
use serde_json::{Value, json};
use tower::service_fn;

#[derive(Default)]
struct State {
    objects: BTreeMap<String, Value>,
    calls: Vec<Call>,
    fail_with: Option<u16>,
    next_version: u64,
}

/// One request the provider made.
#[derive(Clone, Debug)]
pub struct Call {
    pub method: String,
    pub path: String,
    pub body: Option<Value>,
}

impl Call {
    pub fn writes(&self) -> bool {
        matches!(self.method.as_str(), "PATCH" | "DELETE" | "PUT" | "POST")
    }
}

/// The fake server. Clones share one state.
#[derive(Clone, Default)]
pub struct Fake {
    state: Arc<Cell<State>>,
}

/// The state of the fake: a `watch` channel used as a cell (AD-081: no `std::sync` lock).
pub struct Cell<T>(tokio::sync::watch::Sender<T>);

impl<T> Cell<T> {
    pub fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let mut out = None;
        self.0.send_modify(|state| out = Some(f(state)));
        out.expect("send_modify runs its closure")
    }
}

impl<T: Default> Default for Cell<T> {
    fn default() -> Self {
        Self(tokio::sync::watch::Sender::new(T::default()))
    }
}

/// The path of an object of a kind: `ns/name`.
pub fn path(kind: &str, ns: &str, name: &str) -> String {
    let (prefix, plural) = match kind {
        "Ingress" => ("/apis/networking.k8s.io/v1", "ingresses"),
        "NetworkPolicy" => ("/apis/networking.k8s.io/v1", "networkpolicies"),
        "AgentRoute" => ("/apis/agents.vymalo.com/v1alpha1", "agentroutes"),
        other => panic!("the fake does not serve {other}"),
    };
    format!("{prefix}/namespaces/{ns}/{plural}/{name}")
}

impl Fake {
    pub fn new() -> Self {
        Self::default()
    }

    /// A client whose requests go to this fake.
    pub fn client(&self) -> Client {
        let fake = self.clone();
        let service = service_fn(move |req: Request<Body>| {
            let fake = fake.clone();
            async move { Ok::<_, Infallible>(fake.handle(req).await) }
        });
        Client::new(service, "default")
    }

    /// Put an object there, as if somebody had made it.
    pub fn put(&self, kind: &str, ns: &str, name: &str, mut object: Value) {
        object["metadata"]["name"] = json!(name);
        object["metadata"]["namespace"] = json!(ns);
        self.state.with(|s| {
            s.objects.insert(path(kind, ns, name), object);
        });
    }

    /// Take an object away, as its owner or a person would.
    pub fn remove(&self, kind: &str, ns: &str, name: &str) {
        self.state.with(|s| {
            s.objects.remove(&path(kind, ns, name));
        });
    }

    pub fn get(&self, kind: &str, ns: &str, name: &str) -> Option<Value> {
        self.state
            .with(|s| s.objects.get(&path(kind, ns, name)).cloned())
    }

    /// Every object whose path starts with the collection of `kind` in `ns`.
    pub fn names(&self, kind: &str, ns: &str) -> Vec<String> {
        let prefix = path(kind, ns, "");
        self.state.with(|s| {
            s.objects
                .keys()
                .filter_map(|p| p.strip_prefix(&prefix).map(str::to_owned))
                .collect()
        })
    }

    /// Answer every request with this HTTP status, or go back to answering.
    pub fn fail_with(&self, code: Option<u16>) {
        self.state.with(|s| s.fail_with = code);
    }

    pub fn calls(&self) -> Vec<Call> {
        self.state.with(|s| s.calls.clone())
    }

    pub fn clear_calls(&self) {
        self.state.with(|s| s.calls.clear());
    }

    /// The calls that changed something.
    pub fn writes(&self) -> Vec<Call> {
        self.calls().into_iter().filter(Call::writes).collect()
    }

    async fn handle(&self, req: Request<Body>) -> Response<Body> {
        let (parts, body) = req.into_parts();
        let bytes = body.collect_bytes().await.unwrap_or_default();
        let call = Call {
            method: parts.method.as_str().to_owned(),
            path: parts.uri.path().to_owned(),
            body: serde_json::from_slice(&bytes).ok(),
        };
        self.state.with(|s| {
            s.calls.push(call.clone());
            if let Some(code) = s.fail_with {
                return status(code, "the fake is failing on purpose", "InternalError");
            }
            let segments: Vec<&str> = call.path.split('/').collect();
            let Some(ns_at) = segments.iter().position(|seg| *seg == "namespaces") else {
                return status(404, "not a path of the fake", "NotFound");
            };
            match (call.method.as_str(), &segments[ns_at + 2..]) {
                ("GET", [_plural]) => {
                    let prefix = format!("{}/", call.path);
                    let items: Vec<&Value> = s
                        .objects
                        .iter()
                        .filter(|(p, _)| p.starts_with(&prefix))
                        .map(|(_, o)| o)
                        .collect();
                    json_response(
                        200,
                        &json!({"apiVersion": "v1", "kind": "List", "metadata": {"resourceVersion": "1"}, "items": items}),
                    )
                }
                ("GET", [_plural, _name]) => match s.objects.get(&call.path) {
                    Some(o) => json_response(200, o),
                    None => status(404, "not found", "NotFound"),
                },
                ("PATCH", [_plural, _name]) => {
                    let Some(mut object) = call.body.clone() else {
                        return status(400, "no body", "BadRequest");
                    };
                    s.next_version += 1;
                    object["metadata"]["resourceVersion"] = json!(s.next_version.to_string());
                    s.objects.insert(call.path.clone(), object.clone());
                    json_response(200, &object)
                }
                ("DELETE", [_plural, _name]) => {
                    if s.objects.remove(&call.path).is_some() {
                        json_response(
                            200,
                            &json!({"apiVersion": "v1", "kind": "Status", "status": "Success", "code": 200}),
                        )
                    } else {
                        status(404, "not found", "NotFound")
                    }
                }
                _ => status(405, "not supported by the fake", "MethodNotAllowed"),
            }
        })
    }
}

fn json_response(code: u16, body: &Value) -> Response<Body> {
    Response::builder()
        .status(code)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(body).unwrap_or_default()))
        .unwrap_or_else(|_| Response::new(Body::empty()))
}

fn status(code: u16, message: &str, reason: &str) -> Response<Body> {
    json_response(
        code,
        &json!({"apiVersion": "v1", "kind": "Status", "status": "Failure",
                "message": message, "reason": reason, "code": code}),
    )
}
