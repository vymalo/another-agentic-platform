//! A fake API server: a `tower` service behind a real `kube::Client`, so the provider's requests are
//! the real ones and what it does with the answers is the real code. It keeps objects by path,
//! answers `GET`, lists with a label selector, server-side apply and merge patches, and `DELETE`,
//! and records every call. It is not an API server: there are no controllers (no pod ever appears
//! by itself), no validation and no garbage collection, and no field ownership (an apply replaces the
//! object). What a cluster does is the cluster test's. The one rule of a real server that it copies on
//! purpose is the pod template's two names for its account ([`mirror_service_account`]).

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::Arc;

use http::{Request, Response};
use kube::Client;
use kube::client::Body;
use serde_json::{Value, json};
use tower::service_fn;

/// The kinds the provider uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum K {
    StatefulSet,
    Deployment,
    Service,
    ConfigMap,
    Claim,
    Pod,
    NetworkPolicy,
    Budget,
    ServiceAccount,
    Quota,
    RoleBinding,
}

impl K {
    /// The path of the collection of this kind in a namespace.
    pub fn collection(self, ns: &str) -> String {
        let (prefix, plural) = match self {
            Self::StatefulSet => ("/apis/apps/v1", "statefulsets"),
            Self::Deployment => ("/apis/apps/v1", "deployments"),
            Self::Service => ("/api/v1", "services"),
            Self::ConfigMap => ("/api/v1", "configmaps"),
            Self::Claim => ("/api/v1", "persistentvolumeclaims"),
            Self::Pod => ("/api/v1", "pods"),
            Self::NetworkPolicy => ("/apis/networking.k8s.io/v1", "networkpolicies"),
            Self::Budget => ("/apis/policy/v1", "poddisruptionbudgets"),
            Self::ServiceAccount => ("/api/v1", "serviceaccounts"),
            Self::Quota => ("/api/v1", "resourcequotas"),
            Self::RoleBinding => ("/apis/rbac.authorization.k8s.io/v1", "rolebindings"),
        };
        format!("{prefix}/namespaces/{ns}/{plural}")
    }

    /// The kind a collection path is of.
    pub fn of_path(path: &str) -> Option<Self> {
        [
            Self::StatefulSet,
            Self::Deployment,
            Self::Service,
            Self::ConfigMap,
            Self::Claim,
            Self::Pod,
            Self::NetworkPolicy,
            Self::Budget,
            Self::ServiceAccount,
            Self::Quota,
            Self::RoleBinding,
        ]
        .into_iter()
        .find(|k| {
            let c = k.collection("x");
            let plural = c.rsplit('/').next().unwrap_or_default();
            path.split('/').any(|s| s == plural)
        })
    }
}

/// One request the provider made.
#[derive(Clone, Debug)]
pub struct Call {
    pub method: String,
    pub path: String,
    pub query: String,
    pub content_type: String,
    pub body: Option<Value>,
}

impl Call {
    pub fn kind(&self) -> K {
        K::of_path(&self.path).unwrap_or_else(|| panic!("unknown path {}", self.path))
    }

    /// The last path segment: the object's name, for a call on one object.
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or_default()
    }

    pub fn writes(&self) -> bool {
        matches!(self.method.as_str(), "PATCH" | "DELETE" | "PUT" | "POST")
    }
}

#[derive(Default)]
struct State {
    objects: BTreeMap<String, Value>,
    calls: Vec<Call>,
    fail_with: Option<u16>,
    next_version: u64,
    /// `(account, workload)` for every delete of a `ServiceAccount` that a workload's pod template still named.
    dangling: Vec<(String, String)>,
}

/// The fake server. Clones share one state.
#[derive(Clone, Default)]
pub struct Fake {
    state: Arc<Cell<State>>,
}

/// The state of the fake: a `watch` channel used as a cell. The fake is driven from synchronous setters and readers as well as
/// from its async handler, so no async lock can hold it; `send_modify` changes the value in place from any thread, with no
/// receiver and no wait, and no lock of std's is involved.
pub struct Cell<T>(tokio::sync::watch::Sender<T>);

impl<T> Cell<T> {
    pub fn new(value: T) -> Self {
        Self(tokio::sync::watch::Sender::new(value))
    }

    /// Runs `f` on the state and gives back what it returns. Never held across an await.
    pub fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let mut out = None;
        self.0.send_modify(|state| out = Some(f(state)));
        out.expect("send_modify runs its closure")
    }
}

impl<T: Default> Default for Cell<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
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

    /// Put an object there, as if it had been made by someone.
    pub fn put(&self, kind: K, ns: &str, name: &str, mut object: Value) {
        object["metadata"]["name"] = json!(name);
        object["metadata"]["namespace"] = json!(ns);
        self.state.with(|s| {
            s.next_version += 1;
            let version = s.next_version;
            object["metadata"]["resourceVersion"] = json!(version.to_string());
            object["metadata"]["generation"] = json!(1);
            s.objects
                .insert(format!("{}/{name}", kind.collection(ns)), object);
        })
    }

    pub fn get(&self, kind: K, ns: &str, name: &str) -> Option<Value> {
        self.state.with(|s| {
            s.objects
                .get(&format!("{}/{name}", kind.collection(ns)))
                .cloned()
        })
    }

    /// Every object of a kind in a namespace, by name.
    pub fn all(&self, kind: K, ns: &str) -> Vec<(String, Value)> {
        let prefix = format!("{}/", kind.collection(ns));
        self.state.with(|s| {
            s.objects
                .iter()
                .filter_map(|(p, o)| Some((p.strip_prefix(&prefix)?.to_owned(), o.clone())))
                .collect()
        })
    }

    /// Set the status of an object, as its controller would.
    pub fn set_status(&self, kind: K, ns: &str, name: &str, status: Value) {
        self.state.with(|s| {
            let key = format!("{}/{name}", kind.collection(ns));
            if let Some(o) = s.objects.get_mut(&key) {
                o["status"] = status;
            }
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

    /// `(account, workload)` for each `ServiceAccount` that was deleted while the pod template of a StatefulSet or
    /// Deployment still named it: the pod its controller makes next is refused ("serviceaccount not found"), and the
    /// workload stays at 0 pods until somebody takes the name out.
    #[allow(dead_code)] // only tests/run_pods_api.rs asks
    pub fn accounts_deleted_while_named(&self) -> Vec<(String, String)> {
        self.state.with(|s| s.dangling.clone())
    }

    /// The calls that change something.
    pub fn writes(&self) -> Vec<Call> {
        self.calls().into_iter().filter(Call::writes).collect()
    }

    async fn handle(&self, req: Request<Body>) -> Response<Body> {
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
                .unwrap_or_default()
                .to_owned(),
            body: serde_json::from_slice(&bytes).ok(),
        };
        self.state.with(|s| {
        s.calls.push(call.clone());
        if let Some(code) = s.fail_with {
            return status(code, "the fake is failing on purpose", "InternalError");
        }
        let segments: Vec<&str> = call.path.split('/').collect();
        let Some(ns_at) = segments.iter().position(|s| *s == "namespaces") else {
            return status(404, "not a path of the fake", "NotFound");
        };
        let rest = &segments[ns_at + 2..];
        match (call.method.as_str(), rest) {
            ("GET", [_plural]) => {
                let prefix = format!("{}/", call.path);
                let selector = selector(&call.query);
                let items: Vec<&Value> = s
                    .objects
                    .iter()
                    .filter(|(p, o)| p.starts_with(&prefix) && matches(o, &selector))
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
                let Some(patch) = call.body.clone() else {
                    return status(400, "no body", "BadRequest");
                };
                s.next_version += 1;
                let version = s.next_version.to_string();
                let existing = s.objects.get(&call.path).cloned();
                let merged = if call.content_type.contains("apply-patch") {
                    let mut object = patch;
                    if let Some(old) = &existing {
                        // What the server keeps across an apply: its status and bookkeeping.
                        if let Some(v) = old.get("status") {
                            object["status"] = v.clone();
                        }
                        object["metadata"]["generation"] = old["metadata"]["generation"].clone();
                        object["metadata"]["uid"] = old["metadata"]["uid"].clone();
                        // And what the apply does not own: the deprecated name of a pod template's account (see
                        // `mirror_service_account`). A merge patch starts from the live object, so it has it.
                        if let Some(live) = old.pointer("/spec/template/spec/serviceAccount")
                            && let Some(pod) = object.pointer_mut("/spec/template/spec")
                            && pod.get("serviceAccount").is_none()
                        {
                            pod["serviceAccount"] = live.clone();
                        }
                    } else {
                        object["metadata"]["generation"] = json!(1);
                        object["metadata"]["uid"] = json!(format!("uid-{version}"));
                    }
                    object
                } else {
                    let Some(mut old) = existing else {
                        return status(404, "not found", "NotFound");
                    };
                    merge(&mut old, &patch);
                    old
                };
                let mut merged = merged;
                if matches!(K::of_path(&call.path), Some(K::StatefulSet | K::Deployment)) {
                    mirror_service_account(&mut merged);
                }
                merged["metadata"]["resourceVersion"] = json!(version);
                s.objects.insert(call.path.clone(), merged.clone());
                json_response(200, &merged)
            }
            ("DELETE", [_plural, name]) => {
                if K::of_path(&call.path) == Some(K::ServiceAccount) {
                    let named: Vec<(String, String)> = s
                        .objects
                        .iter()
                        .filter(|(p, o)| {
                            matches!(K::of_path(p), Some(K::StatefulSet | K::Deployment))
                                && o.pointer("/spec/template/spec/serviceAccountName")
                                    == Some(&json!(name))
                        })
                        .map(|(p, _)| {
                            (
                                (*name).to_owned(),
                                p.rsplit('/').next().unwrap_or_default().to_owned(),
                            )
                        })
                        .collect();
                    s.dangling.extend(named);
                }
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

/// The two names a pod template has for its account, as a real API server keeps them. `serviceAccountName` and the
/// deprecated `serviceAccount` are one value on write: conversion fills the first from the second when the first is
/// empty, and the second from the first. So an apply that leaves `serviceAccountName` out of a template whose live
/// object has the account **keeps both** (server-side apply releases the field it owned, and the deprecated one was never
/// owned), and a merge patch that nulls only `serviceAccountName` changes nothing; nulling both takes the account out.
/// *Verified 2026-10-27* on a bare kube-apiserver v1.35.8, StatefulSet and Deployment: `kubectl apply --server-side`
/// of the template without the field left `serviceAccountName: acct` and `serviceAccount: acct`; `patch --type=merge`
/// with only `serviceAccountName: null` answered "no change"; with both null the two fields were gone and a later apply
/// without them kept them gone.
fn mirror_service_account(object: &mut Value) {
    let Some(pod) = object.pointer_mut("/spec/template/spec") else {
        return;
    };
    let text = |v: Option<&Value>| {
        v.and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
    };
    let effective = text(pod.get("serviceAccountName")).or_else(|| text(pod.get("serviceAccount")));
    if let Some(map) = pod.as_object_mut() {
        match effective {
            Some(name) => {
                map.insert("serviceAccountName".to_owned(), json!(name));
                map.insert("serviceAccount".to_owned(), json!(name));
            }
            None => {
                map.remove("serviceAccountName");
                map.remove("serviceAccount");
            }
        }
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

/// The `labelSelector` of a query: `a=b,c=d`, percent-encoded.
fn selector(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .find_map(|p| p.strip_prefix("labelSelector="))
        .map(percent_decode)
        .map(|v| {
            v.split(',')
                .filter_map(|kv| kv.split_once('='))
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect()
        })
        .unwrap_or_default()
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| char::from(b).to_digit(16);
        match (
            bytes[i],
            bytes.get(i + 1).copied().and_then(hex),
            bytes.get(i + 2).copied().and_then(hex),
        ) {
            (b'%', Some(hi), Some(lo)) => {
                out.push(u8::try_from(hi * 16 + lo).unwrap_or(b'?'));
                i += 3;
            }
            (b'+', ..) => {
                out.push(b' ');
                i += 1;
            }
            (b, ..) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn matches(object: &Value, selector: &[(String, String)]) -> bool {
    selector
        .iter()
        .all(|(k, v)| object["metadata"]["labels"][k] == json!(v))
}

/// JSON merge patch (RFC 7386).
fn merge(target: &mut Value, patch: &Value) {
    match patch {
        Value::Object(p) => {
            if !target.is_object() {
                *target = json!({});
            }
            for (k, v) in p {
                if v.is_null() {
                    target.as_object_mut().map(|m| m.remove(k));
                } else {
                    merge(&mut target[k.as_str()], v);
                }
            }
        }
        other => *target = other.clone(),
    }
}
