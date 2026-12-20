//! A fake API server for the Cluster of CloudNativePG: a `tower` service behind a real `kube::Client`,
//! so the provisioner's requests are the real ones. It answers the discovery of
//! `postgresql.cnpg.io/v1` (or `404` when CloudNativePG is "not installed"), `GET`, server-side apply,
//! merge patches and `DELETE` of one Cluster, and records every call. It is not an API server: there
//! is no CloudNativePG controller (no status ever appears by itself), no validation and no garbage
//! collection. What a cluster does is `tests/cluster.rs`'s.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::Arc;

use http::{Request, Response};
use kube::Client;
use kube::client::Body;
use serde_json::{Value, json};
use tower::service_fn;

/// One request the provisioner made.
#[derive(Clone, Debug)]
pub struct Call {
    pub method: String,
    pub path: String,
    pub query: String,
    pub content_type: String,
    pub body: Option<Value>,
}

impl Call {
    pub fn writes(&self) -> bool {
        matches!(self.method.as_str(), "PATCH" | "DELETE" | "PUT" | "POST")
    }
}

struct State {
    installed: bool,
    serves_clusters: bool,
    objects: BTreeMap<String, Value>,
    calls: Vec<Call>,
    fail_with: Option<u16>,
    next_version: u64,
    /// Merge patches that name a `resourceVersion` still to refuse: another writer got there first.
    conflicts: u32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            installed: true,
            serves_clusters: true,
            objects: BTreeMap::new(),
            calls: Vec::new(),
            fail_with: None,
            next_version: 0,
            conflicts: 0,
        }
    }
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

const PREFIX: &str = "/apis/postgresql.cnpg.io/v1";

fn path(ns: &str, name: &str) -> String {
    format!("{PREFIX}/namespaces/{ns}/clusters/{name}")
}

fn database_path(ns: &str, name: &str) -> String {
    format!("{PREFIX}/namespaces/{ns}/databases/{name}")
}

impl Fake {
    /// Put a Database there, as if someone had made it (`generation` 1, `cluster` as its `spec.cluster.name`). `applied`:
    /// whether CloudNativePG has applied it.
    pub fn put_database(&self, ns: &str, name: &str, cluster: &str, applied: bool) {
        let mut object = json!({
            "metadata": {"name": name, "namespace": ns, "generation": 1},
            "spec": {"cluster": {"name": cluster}, "name": name},
        });
        if applied {
            object["status"] = json!({"applied": true, "observedGeneration": 1});
        }
        self.state.with(|s| {
            s.objects.insert(database_path(ns, name), object);
        });
    }

    /// Put a Database there exactly as given (labels and annotations included).
    pub fn put_database_object(&self, ns: &str, name: &str, object: Value) {
        self.state.with(|s| {
            s.objects.insert(database_path(ns, name), object);
        });
    }

    /// A `Database` whose `spec` names no Cluster.
    pub fn put_database_without_cluster(&self, ns: &str, name: &str) {
        let object = json!({
            "metadata": {"name": name, "namespace": ns, "generation": 1},
            "spec": {"name": name},
            "status": {"applied": true, "observedGeneration": 1},
        });
        self.state.with(|s| {
            s.objects.insert(database_path(ns, name), object);
        });
    }

    pub fn new() -> Self {
        Self::default()
    }

    /// The Secret `name` of `ns`, as created (`stringData`, as sent: the fake keeps the plain text).
    pub fn secret(&self, ns: &str, name: &str) -> Option<Value> {
        self.state.with(|s| {
            s.objects
                .get(&format!("/api/v1/namespaces/{ns}/secrets/{name}"))
                .cloned()
        })
    }

    /// Say CloudNativePG applied the Database `name` of `ns`, whoever made it.
    pub fn set_database_applied(&self, ns: &str, name: &str) {
        self.state.with(|s| {
            if let Some(o) = s.objects.get_mut(&database_path(ns, name)) {
                o["metadata"]["generation"] = json!(1);
                o["status"] = json!({"applied": true, "observedGeneration": 1});
            }
        });
    }

    /// The Database `name` of `ns`.
    pub fn database(&self, ns: &str, name: &str) -> Option<Value> {
        self.state
            .with(|s| s.objects.get(&database_path(ns, name)).cloned())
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

    /// Whether the API group exists (CloudNativePG is installed).
    pub fn set_installed(&self, installed: bool) {
        self.state.with(|s| s.installed = installed);
    }

    /// Whether the API group lists `clusters` among its resources (a group can exist without them).
    pub fn set_serves_clusters(&self, serves: bool) {
        self.state.with(|s| s.serves_clusters = serves);
    }

    /// Put a Cluster there, as if someone had made it.
    pub fn put(&self, ns: &str, name: &str, mut object: Value) {
        object["metadata"]["name"] = json!(name);
        object["metadata"]["namespace"] = json!(ns);
        self.state.with(|s| {
            s.next_version += 1;
            object["metadata"]["resourceVersion"] = json!(s.next_version.to_string());
            s.objects.insert(path(ns, name), object);
        })
    }

    pub fn get(&self, ns: &str, name: &str) -> Option<Value> {
        self.state.with(|s| s.objects.get(&path(ns, name)).cloned())
    }

    /// Set the status of a Cluster, as CloudNativePG would.
    pub fn set_status(&self, ns: &str, name: &str, status: Value) {
        self.state.with(|s| {
            if let Some(o) = s.objects.get_mut(&path(ns, name)) {
                o["status"] = status;
            }
        });
    }

    /// Answer every request with this HTTP status, or go back to answering.
    pub fn fail_with(&self, code: Option<u16>) {
        self.state.with(|s| s.fail_with = code);
    }

    /// The next `n` merge patches that carry a `resourceVersion` find the object changed by another writer: the fake bumps its
    /// version and answers `409`. A patch on the version it read after that is accepted, as on a real API server.
    pub fn conflict_next_patches(&self, n: u32) {
        self.state.with(|s| s.conflicts = n);
    }

    pub fn calls(&self) -> Vec<Call> {
        self.state.with(|s| s.calls.clone())
    }

    pub fn clear_calls(&self) {
        self.state.with(|s| s.calls.clear());
    }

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
        if !s.installed {
            return status(
                404,
                "the server could not find the requested resource",
                "NotFound",
            );
        }
        if call.method == "GET" && call.path == PREFIX {
            let mut resources = vec![
                json!({"name": "poolers", "singularName": "pooler", "namespaced": true,
                                            "kind": "Pooler", "verbs": ["get"]}),
            ];
            if s.serves_clusters {
                resources.push(
                    json!({"name": "clusters", "singularName": "cluster", "namespaced": true,
                                      "kind": "Cluster", "verbs": ["get", "patch", "delete"]}),
                );
            }
            return json_response(
                200,
                &json!({"kind": "APIResourceList", "apiVersion": "v1",
                        "groupVersion": "postgresql.cnpg.io/v1", "resources": resources}),
            );
        }
        match call.method.as_str() {
            "GET" if call.path.ends_with("/databases") || call.path.ends_with("/clusters") => {
                // A list of the collection, as `kube` reads it: the objects whose path is under it.
                let prefix = format!("{}/", call.path);
                let items: Vec<&Value> = s
                    .objects
                    .iter()
                    .filter(|(p, _)| p.starts_with(&prefix))
                    .map(|(_, o)| o)
                    .collect();
                json_response(
                    200,
                    &json!({"apiVersion": "postgresql.cnpg.io/v1", "kind": "List",
                            "metadata": {}, "items": items}),
                )
            }
            "GET" => match s.objects.get(&call.path) {
                Some(o) => json_response(200, o),
                None => status(404, "not found", "NotFound"),
            },
            // A Secret is created, and there is no other write of one: a second create is a 409.
            "POST" => {
                let Some(object) = call.body.clone() else {
                    return status(400, "no body", "BadRequest");
                };
                let Some(name) = object["metadata"]["name"].as_str().map(str::to_owned) else {
                    return status(400, "no name", "BadRequest");
                };
                let key = format!("{}/{name}", call.path);
                if s.objects.contains_key(&key) {
                    return status(409, "already exists", "AlreadyExists");
                }
                s.objects.insert(key, object.clone());
                json_response(201, &object)
            }
            "PATCH" => {
                let Some(patch) = call.body.clone() else {
                    return status(400, "no body", "BadRequest");
                };
                s.next_version += 1;
                let version = s.next_version.to_string();
                let existing = s.objects.get(&call.path).cloned();
                let mut merged = if call.content_type.contains("apply-patch") {
                    let mut object = patch;
                    if let Some(old) = &existing {
                        // What the server keeps across an apply: its status and bookkeeping.
                        if let Some(v) = old.get("status") {
                            object["status"] = v.clone();
                        }
                        if let Some(v) = old["metadata"].get("generation") {
                            object["metadata"]["generation"] = v.clone();
                        }
                        if let Some(v) = old["metadata"].get("ownerReferences") {
                            object["metadata"]["ownerReferences"] = v.clone();
                        }
                    }
                    object
                } else {
                    let Some(mut old) = existing else {
                        return status(404, "not found", "NotFound");
                    };
                    // A merge patch that names a `resourceVersion` is refused when the object has moved on.
                    if let Some(want) = patch["metadata"]["resourceVersion"].as_str() {
                        if s.conflicts > 0 {
                            s.conflicts -= 1;
                            old["metadata"]["resourceVersion"] = json!(version);
                            s.objects.insert(call.path.clone(), old);
                            return status(409, "the object has been modified", "Conflict");
                        }
                        if old["metadata"]["resourceVersion"].as_str() != Some(want) {
                            return status(409, "the object has been modified", "Conflict");
                        }
                    }
                    merge(&mut old, &patch);
                    old
                };
                merged["metadata"]["resourceVersion"] = json!(version);
                s.objects.insert(call.path.clone(), merged.clone());
                json_response(200, &merged)
            }
            "DELETE" => {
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
