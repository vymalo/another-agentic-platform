//! A fake API server for the controller: a `tower` service behind a real `kube::Client`, so the
//! controller's requests are the real ones (the finalizer helper's JSON patches, the server-side
//! apply of the status, the Events, and the list and watch of kube's `Controller`) and what it does
//! with the answers is the real code.
//!
//! It keeps the custom resources (the two kinds of the operator and the two shared kinds of the
//! dashboard, whose status it never touches) by path, applies JSON patches to `metadata.finalizers` as the
//! API server does (a failed `test` is a 422; an object that is being deleted goes away when the last
//! finalizer does), replaces `status` on an apply of the `/status` subresource, answers a list, streams
//! a watch (every change of an object is an `ADDED`, `MODIFIED` or `DELETED` line to whoever watches
//! its kind), and records every call and every Event. A kind can be made *absent* ([`Fake::absent`]):
//! every request for it, list, watch and get, is the 404 a real API server answers when the CRD is not
//! installed, and a missing object is the 404 that names it (both *verified 2026-10-15* against a bare
//! kube-apiserver v1.35.8: the first is the plain text `404 page not found`, which kube turns into a
//! `Status` with no `details`; the second is a `Status` whose `details.name` is the object's). A request can
//! be made to **never be answered** ([`Fake::stall_next`]): the shape of a call queued behind a watch on a
//! pooled connection (*seen 2026-10-16* on a real cluster: hyper 1.11.1, see the controller's README). It is
//! not an API server: no CRD schema, no CEL, no resource versions to resume from, no other kinds.

#![allow(dead_code)] // each test file uses part of it

use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::sync::Arc;

use bytes::Bytes;
use futures::StreamExt;
use http::{Request, Response};
use http_body::Frame;
use http_body_util::combinators::UnsyncBoxBody;
use http_body_util::{BodyExt, Full, StreamBody};
use kube::Client;
use kube::client::Body;
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tower::service_fn;

pub mod scripted;

const GROUP: &str = "/apis/agents.vymalo.com/v1alpha1";

type Resp = Response<UnsyncBoxBody<Bytes, Box<dyn std::error::Error + Send + Sync>>>;

/// One request.
#[derive(Clone, Debug)]
pub struct Call {
    pub method: String,
    pub path: String,
    pub query: String,
    pub content_type: String,
    pub body: Option<Value>,
}

/// A change of an object, as a watcher is told.
#[derive(Clone, Debug)]
struct Change {
    plural: String,
    ns: String,
    kind: &'static str,
    object: Value,
}

struct State {
    objects: BTreeMap<String, Value>,
    calls: Vec<Call>,
    events: Vec<Value>,
    version: u64,
    fail_with: Option<u16>,
    /// The watches open, by kind and by namespace (`None`: the whole cluster).
    watchers: BTreeMap<(String, Option<String>), usize>,
    /// The kinds (by plural) whose CRD is not installed.
    absent: BTreeSet<String>,
    /// Requests that are received and never answered, while `remaining` lasts.
    stalls: Vec<Stall>,
    /// Requests of a path that fails, with the code they are answered.
    failures: Vec<Failing>,
    /// The core `Pod`s (ANR-673), by `<namespace>/<name>`: only listed, never watched, and never written by the
    /// controller.
    pods: BTreeMap<String, Value>,
    /// The core `ConfigMap`s (ANR-1198), by `<namespace>/<name>`: get, list, create and a merge patch, with the
    /// `resourceVersion` check and the 1 MiB limit of a real API server.
    configmaps: BTreeMap<String, Value>,
    /// The core `ResourceQuota`s (ANR-1551), by `<namespace>/<name>`: listed by label selector, never written by the
    /// controller.
    quotas: BTreeMap<String, Value>,
    /// The objects the meter's owner chain walks (ANR-1327), by `<group>/<plural>/<namespace>/<name>`: `get` only.
    owners: BTreeMap<String, Value>,
}

/// A path that fails, as a `Role` that does not allow a namespace, or a kind the API server refuses there.
struct Failing {
    method: Option<String>,
    path_contains: String,
    code: u16,
}

/// A request the fake takes and never answers.
struct Stall {
    method: String,
    path_contains: String,
    remaining: usize,
}

#[derive(Clone)]
pub struct Fake {
    state: Arc<Cell<State>>,
    changes: broadcast::Sender<Change>,
}

impl Default for Fake {
    fn default() -> Self {
        Self::new()
    }
}

/// The state of the fake: a `watch` channel used as a cell. The fake is driven from synchronous setters and readers as well
/// as from its async handler, so no async lock can hold it; `send_modify` changes the value in place from any thread, with no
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

fn path(plural: &str, ns: &str, name: &str) -> String {
    format!("{GROUP}/namespaces/{ns}/{plural}/{name}")
}

fn kind_of(plural: &str) -> &'static str {
    match plural {
        "agentservices" => "AgentService",
        "modelendpoints" => "ModelEndpoint",
        "toolproviders" => "ToolProvider",
        "agentenvironments" => "AgentEnvironment",
        "accesspolicies" => "AccessPolicy",
        "tooluniverses" => "ToolUniverse",
        "securityprofiles" => "SecurityProfile",
        "agentroutes" => "AgentRoute",
        "agentrevisions" => "AgentRevision",
        _ => "AgentConfig",
    }
}

impl Fake {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Cell::new(State {
                objects: BTreeMap::new(),
                calls: Vec::new(),
                events: Vec::new(),
                version: 0,
                fail_with: None,
                watchers: BTreeMap::new(),
                absent: BTreeSet::new(),
                stalls: Vec::new(),
                failures: Vec::new(),
                pods: BTreeMap::new(),
                configmaps: BTreeMap::new(),
                quotas: BTreeMap::new(),
                owners: BTreeMap::new(),
            })),
            changes: broadcast::channel(1024).0,
        }
    }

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

    fn announce(&self, kind: &'static str, plural: &str, object: &Value) {
        // Nobody watching is not a failure.
        let _ = self.changes.send(Change {
            plural: plural.to_owned(),
            ns: object["metadata"]["namespace"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            kind,
            object: object.clone(),
        });
    }

    /// Create or replace an object, as a person's `kubectl apply` would: a new uid and generation.
    pub fn put(&self, plural: &str, mut object: Value) {
        let ns = object["metadata"]["namespace"]
            .as_str()
            .unwrap_or("default")
            .to_owned();
        let name = object["metadata"]["name"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        self.state.with(|s| {
            s.version += 1;
            let key = path(plural, &ns, &name);
            let (uid, generation, kind) = match s.objects.get(&key) {
                Some(old) => (
                    old["metadata"]["uid"].clone(),
                    old["metadata"]["generation"].as_i64().unwrap_or(1) + 1,
                    "MODIFIED",
                ),
                None => (json!(format!("uid-{name}")), 1, "ADDED"),
            };
            object["metadata"]["uid"] = uid;
            object["metadata"]["generation"] = json!(generation);
            object["metadata"]["resourceVersion"] = json!(s.version.to_string());
            // A person's apply does not carry the controller's status, the finalizers, or the deletion.
            if let Some(old) = s.objects.get(&key) {
                for field in ["finalizers", "deletionTimestamp"] {
                    if let Some(v) = old["metadata"].get(field) {
                        object["metadata"][field] = v.clone();
                    }
                }
                if let Some(v) = old.get("status") {
                    object["status"] = v.clone();
                }
            }
            s.objects.insert(key, object.clone());
            self.announce(kind, plural, &object);
        })
    }

    /// The operator's write of a `status`: the object has a new `resourceVersion` and the same `generation`.
    pub fn put_status(&self, plural: &str, ns: &str, name: &str, status: Value) {
        self.state.with(|s| {
            s.version += 1;
            let version = s.version.to_string();
            let Some(object) = s.objects.get_mut(&path(plural, ns, name)) else {
                return;
            };
            object["status"] = status;
            object["metadata"]["resourceVersion"] = json!(version);
            let out = object.clone();
            self.announce("MODIFIED", plural, &out);
        })
    }

    /// Create or replace a core `Pod` (the meter lists them, by label selector, in a namespace or in all).
    pub fn put_pod(&self, pod: Value) {
        let ns = pod["metadata"]["namespace"].as_str().unwrap_or("default");
        let name = pod["metadata"]["name"].as_str().unwrap_or_default();
        let key = format!("{ns}/{name}");
        self.state.with(|s| s.pods.insert(key, pod));
    }

    /// Remove a core `Pod`, as its deletion completing does.
    pub fn remove_pod(&self, ns: &str, name: &str) {
        self.state.with(|s| s.pods.remove(&format!("{ns}/{name}")));
    }

    /// Put an object the meter's owner chain reads (ANR-1327): an `apps/v1` `ReplicaSet`, `Deployment` or
    /// `StatefulSet`, or a `batch/v1` `Job`, with the `uid` and `ownerReferences` it carries. Only a `get` of it is
    /// served, and only under its own namespace and name.
    pub fn put_owner(&self, object: Value) {
        let api_version = object["apiVersion"].as_str().unwrap_or_default();
        let group = api_version.split('/').next().unwrap_or_default();
        let plural = match object["kind"].as_str().unwrap_or_default() {
            "ReplicaSet" => "replicasets",
            "Deployment" => "deployments",
            "StatefulSet" => "statefulsets",
            "Job" => "jobs",
            "AgentService" => "agentservices",
            _ => return,
        };
        let ns = object["metadata"]["namespace"]
            .as_str()
            .unwrap_or("default");
        let name = object["metadata"]["name"].as_str().unwrap_or_default();
        let key = format!("{group}/{plural}/{ns}/{name}");
        self.state.with(|s| s.owners.insert(key, object));
    }

    /// Remove an owner object, as its garbage collection completing does (ANR-1327).
    pub fn remove_owner(&self, group: &str, plural: &str, ns: &str, name: &str) {
        self.state
            .with(|s| s.owners.remove(&format!("{group}/{plural}/{ns}/{name}")));
    }

    /// A core `ConfigMap` as the fake holds it.
    pub fn configmap(&self, ns: &str, name: &str) -> Option<Value> {
        self.state
            .with(|s| s.configmaps.get(&format!("{ns}/{name}")).cloned())
    }

    /// Put a core `ConfigMap` in the fake, as it is found after a crash (a new `resourceVersion`).
    pub fn put_configmap(&self, mut object: Value) {
        let ns = object["metadata"]["namespace"]
            .as_str()
            .unwrap_or("default")
            .to_owned();
        let name = object["metadata"]["name"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        self.state.with(|s| {
            s.version += 1;
            object["metadata"]["resourceVersion"] = json!(s.version.to_string());
            s.configmaps.insert(format!("{ns}/{name}"), object);
        })
    }

    /// Put a core `ResourceQuota` in the fake, as the operator's quota loop lists it (ANR-1551).
    pub fn put_quota(&self, mut object: Value) {
        let ns = object["metadata"]["namespace"]
            .as_str()
            .unwrap_or("default")
            .to_owned();
        let name = object["metadata"]["name"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        self.state.with(|s| {
            s.version += 1;
            object["metadata"]["resourceVersion"] = json!(s.version.to_string());
            s.quotas.insert(format!("{ns}/{name}"), object);
        })
    }

    pub fn get(&self, plural: &str, ns: &str, name: &str) -> Option<Value> {
        self.state
            .with(|s| s.objects.get(&path(plural, ns, name)).cloned())
    }

    /// `kubectl delete`: with finalizers the object stays, with a `deletionTimestamp`.
    pub fn delete(&self, plural: &str, ns: &str, name: &str) {
        self.state.with(|s| {
            let key = path(plural, ns, name);
            let (object, gone) = match s.objects.get_mut(&key) {
                Some(o)
                    if o["metadata"]["finalizers"]
                        .as_array()
                        .is_some_and(|f| !f.is_empty()) =>
                {
                    o["metadata"]["deletionTimestamp"] = json!("2026-10-05T10:00:00Z");
                    (o.clone(), false)
                }
                Some(o) => (o.clone(), true),
                None => return,
            };
            if gone {
                s.objects.remove(&key);
            }
            self.announce(if gone { "DELETED" } else { "MODIFIED" }, plural, &object);
        })
    }

    pub fn calls(&self) -> Vec<Call> {
        self.state.with(|s| s.calls.clone())
    }

    pub fn clear_calls(&self) {
        self.state.with(|s| s.calls.clear());
    }

    pub fn writes(&self) -> Vec<Call> {
        self.calls()
            .into_iter()
            .filter(|c| c.method != "GET")
            .collect()
    }

    /// The Events the controller published.
    pub fn events(&self) -> Vec<Value> {
        self.state.with(|s| s.events.clone())
    }

    /// Answer every request with this HTTP status, or go back to answering.
    pub fn fail_with(&self, code: Option<u16>) {
        self.state.with(|s| s.fail_with = code);
    }

    /// Answer the requests whose path contains `path_contains` (and whose method is `method`, or any method when it
    /// is `None`) with this status, and everything else as usual: a `Role` that does not allow one namespace answers
    /// `403` for it and for nothing else.
    pub fn fail_path(&self, method: Option<&str>, path_contains: &str, code: u16) {
        self.state.with(|s| {
            s.failures.push(Failing {
                method: method.map(str::to_owned),
                path_contains: path_contains.to_owned(),
                code,
            })
        });
    }

    /// The kinds (by plural, `modelendpoints`) whose CRD is not installed: every request for them is the
    /// 404 an API server answers for a resource it does not serve. Replaces the earlier set; an empty
    /// one is the CRDs being installed.
    pub fn absent(&self, plurals: &[&str]) {
        self.state
            .with(|s| s.absent = plurals.iter().map(|p| (*p).to_owned()).collect());
    }

    /// The next `times` requests with this method whose path contains `path_contains` are received (and
    /// recorded in [`calls`](Self::calls)) and **never answered**: the client waits for ever, as it does for
    /// a request queued behind a watch on a connection that is still streaming it.
    pub fn stall_next(&self, method: &str, path_contains: &str, times: usize) {
        self.state.with(|s| {
            s.stalls.push(Stall {
                method: method.to_owned(),
                path_contains: path_contains.to_owned(),
                remaining: times,
            })
        });
    }

    /// How many watches of this kind are open, in every namespace (a watch of the whole cluster counts).
    pub fn watchers(&self, plural: &str) -> usize {
        self.state.with(|s| {
            s.watchers
                .iter()
                .filter(|((p, _), _)| p == plural)
                .map(|(_, n)| *n)
                .sum()
        })
    }

    /// How many watches of this kind are open in `namespace` (K6b: one set per namespace, and never one of the
    /// whole cluster).
    pub fn watchers_in(&self, plural: &str, namespace: &str) -> usize {
        self.state.with(|s| {
            s.watchers
                .get(&(plural.to_owned(), Some(namespace.to_owned())))
                .copied()
                .unwrap_or(0)
        })
    }

    /// Whether `call` is one to leave unanswered (and, then, record it and use one of the stall's turns).
    fn stalls(&self, call: &Call) -> bool {
        self.state.with(|s| {
            let Some(stall) = s.stalls.iter_mut().find(|st| {
                st.remaining > 0
                    && st.method == call.method
                    && call.path.contains(&st.path_contains)
            }) else {
                return false;
            };
            stall.remaining -= 1;
            s.calls.push(call.clone());
            true
        })
    }

    async fn handle(&self, req: Request<Body>) -> Resp {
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
        if self.stalls(&call) {
            return std::future::pending().await;
        }
        self.state.with(|s| {
        s.calls.push(call.clone());
        if let Some(code) = s
            .failures
            .iter()
            .find(|f| {
                f.method.as_deref().is_none_or(|m| m == call.method)
                    && call.path.contains(&f.path_contains)
            })
            .map(|f| f.code)
        {
            return failure(code, "the fake fails this path on purpose");
        }
        if let Some(code) = s.fail_with {
            return failure(code, "the fake is failing on purpose");
        }

        if call.path.contains("/events") && !call.path.starts_with(GROUP) {
            if let Some(body) = &call.body {
                s.events.push(body.clone());
            }
            return respond(201, call.body.as_ref().unwrap_or(&json!({})));
        }

        if let Some(rest) = call.path.strip_prefix("/api/v1/")
            && let Some(resp) = configmaps(s, &call, rest)
        {
            return resp;
        }

        // `/api/v1/[namespaces/<ns>/]resourcequotas`: the quota loop's list, filtered by `labelSelector` (ANR-1551).
        if call.method == "GET"
            && let Some(rest) = call.path.strip_prefix("/api/v1/")
        {
            let in_ns = match rest.split('/').collect::<Vec<_>>().as_slice() {
                ["resourcequotas"] => Some(None),
                ["namespaces", ns, "resourcequotas"] => Some(Some((*ns).to_owned())),
                _ => None,
            };
            if let Some(in_ns) = in_ns {
                let wanted: Vec<(String, String)> = call
                    .query
                    .split('&')
                    .find_map(|p| p.strip_prefix("labelSelector="))
                    .map(percent_decode)
                    .unwrap_or_default()
                    .split(',')
                    .filter_map(|t| t.split_once('='))
                    .map(|(k, v)| (k.to_owned(), v.to_owned()))
                    .collect();
                let items: Vec<&Value> = s
                    .quotas
                    .iter()
                    .filter(|(key, _)| {
                        in_ns
                            .as_ref()
                            .is_none_or(|ns| key.starts_with(&format!("{ns}/")))
                    })
                    .map(|(_, q)| q)
                    .filter(|q| {
                        wanted.iter().all(|(k, v)| {
                            q["metadata"]["labels"][k.as_str()].as_str() == Some(v.as_str())
                        })
                    })
                    .collect();
                return respond(
                    200,
                    &json!({"apiVersion": "v1", "kind": "ResourceQuotaList",
                            "metadata": {"resourceVersion": s.version.to_string()}, "items": items}),
                );
            }
        }

        // `/api/v1/[namespaces/<ns>/]pods`: a list, filtered by `labelSelector` (equality terms only).
        if call.method == "GET"
            && let Some(rest) = call.path.strip_prefix("/api/v1/")
        {
            let in_ns = match rest.split('/').collect::<Vec<_>>().as_slice() {
                ["pods"] => Some(None),
                ["namespaces", ns, "pods"] => Some(Some((*ns).to_owned())),
                _ => None,
            };
            let Some(in_ns) = in_ns else {
                return failure(404, "not a path of the fake");
            };
            let wanted: Vec<(String, String)> = call
                .query
                .split('&')
                .find_map(|p| p.strip_prefix("labelSelector="))
                .map(percent_decode)
                .unwrap_or_default()
                .split(',')
                .filter_map(|t| t.split_once('='))
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect();
            let items: Vec<&Value> = s
                .pods
                .iter()
                .filter(|(key, _)| {
                    in_ns
                        .as_ref()
                        .is_none_or(|ns| key.starts_with(&format!("{ns}/")))
                })
                .map(|(_, p)| p)
                .filter(|p| {
                    wanted.iter().all(|(k, v)| {
                        p["metadata"]["labels"][k.as_str()].as_str() == Some(v.as_str())
                    })
                })
                .collect();
            return respond(
                200,
                &json!({"apiVersion": "v1", "kind": "PodList",
                        "metadata": {"resourceVersion": s.version.to_string()}, "items": items}),
            );
        }

        // `/apis/{apps,batch,agents.vymalo.com}/…/namespaces/<ns>/<plural>/<name>`: a `get` of an owner the meter's
        // chain walks (ANR-1327). An `AgentService` the owners map does not hold falls through to the controller's own
        // handler below, which serves the objects the reconcile tests put there.
        if call.method == "GET"
            && let Some(rest) = call.path.strip_prefix("/apis/")
        {
            let segments: Vec<&str> = rest.split('/').collect();
            if segments.len() == 6
                && matches!(segments[0], "apps" | "batch" | "agents.vymalo.com")
                && segments[2] == "namespaces"
            {
                let (group, ns, plural, name) =
                    (segments[0], segments[3], segments[4], segments[5]);
                if let Some(o) = s.owners.get(&format!("{group}/{plural}/{ns}/{name}")) {
                    return respond(200, o);
                }
                if group != "agents.vymalo.com" {
                    return failure(404, &format!("{plural} \"{name}\" not found"));
                }
            }
        }

        // `/apis/agents.vymalo.com/v1alpha1/[namespaces/<ns>/]<plural>[/<name>[/status]]`
        let Some(rest) = call
            .path
            .strip_prefix(GROUP)
            .map(|r| r.trim_start_matches('/'))
        else {
            return failure(404, "not a path of the fake");
        };
        let segments: Vec<&str> = rest.split('/').collect();
        let (ns, plural, tail) = match segments.as_slice() {
            ["namespaces", ns, plural, tail @ ..] => (Some(*ns), *plural, tail),
            [plural, tail @ ..] => (None, *plural, tail),
            [] => return failure(404, "no resource"),
        };

        if s.absent.contains(plural)
            || (tail.len() == 2
                && tail[1] == "status"
                && s.absent.contains(&format!("{plural}/status")))
        {
            return not_served();
        }
        match (call.method.as_str(), tail) {
            ("GET", []) => {
                let watching = call.query.split('&').any(|p| p == "watch=true");
                if watching {
                    *s.watchers
                        .entry((plural.to_owned(), ns.map(str::to_owned)))
                        .or_insert(0) += 1;
                    return self.watch(plural, ns);
                }
                let prefix = match ns {
                    Some(ns) => format!("{GROUP}/namespaces/{ns}/{plural}/"),
                    None => String::new(),
                };
                let items: Vec<&Value> = s
                    .objects
                    .iter()
                    .filter(|(p, _)| {
                        if ns.is_some() {
                            p.starts_with(&prefix)
                        } else {
                            p.rsplit('/').nth(1) == Some(plural)
                        }
                    })
                    .map(|(_, o)| o)
                    .collect();
                respond(
                    200,
                    &json!({
                        "apiVersion": "agents.vymalo.com/v1alpha1",
                        "kind": format!("{}List", kind_of(plural)),
                        "metadata": {"resourceVersion": s.version.to_string()},
                        "items": items,
                    }),
                )
            }
            ("GET", [name]) => match ns.and_then(|ns| s.objects.get(&path(plural, ns, name))) {
                Some(o) => respond(200, o),
                None => not_found(plural, name),
            },
            ("PATCH", [name, rest @ ..]) => {
                let is_status = rest == ["status"];
                let Some(patch) = call.body.clone() else {
                    return failure(400, "no body");
                };
                let Some(ns) = ns else {
                    return failure(404, "a patch is namespaced");
                };
                let key = path(plural, ns, name);
                s.version += 1;
                let version = s.version.to_string();
                let Some(object) = s.objects.get_mut(&key) else {
                    return not_found(plural, name);
                };
                if call.content_type.contains("json-patch") {
                    if let Err(why) = json_patch(object, &patch) {
                        return failure(422, &why);
                    }
                } else if call.content_type.contains("apply-patch") && is_status {
                    // A server-side apply of the status by its only manager: it becomes the status.
                    object["status"] = patch["status"].clone();
                } else {
                    return failure(415, "the fake serves json-patch and the apply of /status");
                }
                object["metadata"]["resourceVersion"] = json!(version);
                let out = object.clone();
                let finished = out["metadata"]["deletionTimestamp"].is_string()
                    && out["metadata"]["finalizers"]
                        .as_array()
                        .is_none_or(Vec::is_empty);
                if finished {
                    s.objects.remove(&key);
                }
                self.announce(if finished { "DELETED" } else { "MODIFIED" }, plural, &out);
                respond(200, &out)
            }
            // AD-088: the operator makes an `AgentRevision` (a 409 when the name is taken, as an API server answers) and
            // deletes the ones past retention. Nothing else is created or deleted through the fake.
            ("POST", []) if plural == "agentrevisions" => {
                let (Some(ns), Some(mut object)) = (ns, call.body.clone()) else {
                    return failure(400, "a create is namespaced and has a body");
                };
                let name = object["metadata"]["name"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let key = path(plural, ns, &name);
                if s.objects.contains_key(&key) {
                    return respond(
                        409,
                        &json!({"apiVersion": "v1", "kind": "Status", "status": "Failure", "metadata": {},
                                "message": format!("{plural}.agents.vymalo.com \"{name}\" already exists"),
                                "reason": "AlreadyExists", "code": 409,
                                "details": {"name": name, "group": "agents.vymalo.com", "kind": plural}}),
                    );
                }
                s.version += 1;
                object["metadata"]["namespace"] = json!(ns);
                object["metadata"]["uid"] = json!(format!("uid-{name}"));
                object["metadata"]["generation"] = json!(1);
                object["metadata"]["resourceVersion"] = json!(s.version.to_string());
                // An API server drops the `status` of an object that is created.
                if let Some(map) = object.as_object_mut() {
                    map.remove("status");
                }
                s.objects.insert(key, object.clone());
                self.announce("ADDED", plural, &object);
                respond(201, &object)
            }
            ("DELETE", [name]) if plural == "agentrevisions" => {
                let Some(ns) = ns else {
                    return failure(404, "a delete is namespaced");
                };
                match s.objects.remove(&path(plural, ns, name)) {
                    Some(object) => {
                        self.announce("DELETED", plural, &object);
                        respond(200, &object)
                    }
                    None => not_found(plural, name),
                }
            }
            _ => failure(405, "not served by the fake"),
        }
        })
    }

    /// An open watch: a line for each change of the kind, until the client hangs up.
    fn watch(&self, plural: &str, ns: Option<&str>) -> Resp {
        let rx = self.changes.subscribe();
        let (plural, ns) = (plural.to_owned(), ns.map(str::to_owned));
        let stream = futures::stream::unfold(rx, move |mut rx| {
            let (plural, ns) = (plural.clone(), ns.clone());
            async move {
                loop {
                    match rx.recv().await {
                        Ok(c) if c.plural == plural && ns.as_ref().is_none_or(|n| *n == c.ns) => {
                            let mut line =
                                serde_json::to_vec(&json!({"type": c.kind, "object": c.object}))
                                    .unwrap_or_default();
                            line.push(b'\n');
                            let frame: Result<
                                Frame<Bytes>,
                                Box<dyn std::error::Error + Send + Sync>,
                            > = Ok(Frame::data(Bytes::from(line)));
                            return Some((frame, rx));
                        }
                        Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => return None,
                    }
                }
            }
        })
        .boxed();
        Response::builder()
            .status(200)
            .header("content-type", "application/json")
            .body(StreamBody::new(stream).boxed_unsync())
            .unwrap_or_else(|_| failure(500, "could not build the watch"))
    }
}

/// The three operations the finalizer helper sends.
fn json_patch(object: &mut Value, ops: &Value) -> Result<(), String> {
    for op in ops.as_array().ok_or("a JSON patch is an array")? {
        let path = op["path"].as_str().ok_or("no path")?;
        match op["op"].as_str() {
            Some("test") => {
                let found = object.pointer(path).cloned().unwrap_or(Value::Null);
                if found != op["value"] {
                    return Err(format!("test failed at {path}: {found} != {}", op["value"]));
                }
            }
            Some("add") => match path.rsplit_once('/') {
                Some((parent, "-")) => object
                    .pointer_mut(parent)
                    .and_then(Value::as_array_mut)
                    .ok_or("no array to append to")?
                    .push(op["value"].clone()),
                Some((parent, key)) => {
                    object
                        .pointer_mut(parent)
                        .and_then(Value::as_object_mut)
                        .ok_or("no object to add to")?
                        .insert(key.to_owned(), op["value"].clone());
                }
                None => return Err("bad path".into()),
            },
            Some("remove") => {
                let (parent, index) = path.rsplit_once('/').ok_or("bad path")?;
                let at: usize = index.parse().map_err(|_| "remove wants an index")?;
                object
                    .pointer_mut(parent)
                    .and_then(Value::as_array_mut)
                    .filter(|a| at < a.len())
                    .ok_or("nothing to remove")?
                    .remove(at);
            }
            other => return Err(format!("the fake does not know op {other:?}")),
        }
    }
    Ok(())
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    out.push(b);
                    i += 3;
                    continue;
                }
                out.push(b'%');
                i += 1;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn respond(code: u16, body: &Value) -> Resp {
    Response::builder()
        .status(code)
        .header("content-type", "application/json")
        .body(
            Full::new(Bytes::from(serde_json::to_vec(body).unwrap_or_default()))
                .map_err(|never| match never {})
                .boxed_unsync(),
        )
        .unwrap_or_else(|_| {
            Response::new(
                Full::new(Bytes::new())
                    .map_err(|never| match never {})
                    .boxed_unsync(),
            )
        })
}

/// What an API server answers for an object that is not there: a `Status` whose `details` name it.
fn not_found(plural: &str, name: &str) -> Resp {
    respond(
        404,
        &json!({"apiVersion": "v1", "kind": "Status", "status": "Failure", "metadata": {},
                "message": format!("{plural}.agents.vymalo.com \"{name}\" not found"),
                "reason": "NotFound", "code": 404,
                "details": {"name": name, "group": "agents.vymalo.com", "kind": plural}}),
    )
}

/// What an API server answers for a resource it does not serve, a CRD that is not installed: not a
/// `Status` but the plain text `404 page not found`, which kube turns into a `Status` with no details.
fn not_served() -> Resp {
    Response::builder()
        .status(404)
        .header("content-type", "text/plain; charset=utf-8")
        .body(
            Full::new(Bytes::from_static(b"404 page not found\n"))
                .map_err(|never| match never {})
                .boxed_unsync(),
        )
        .unwrap_or_else(|_| failure(404, "not served"))
}

/// The most a real API server lets a `ConfigMap`'s data hold.
const CONFIGMAP_LIMIT: usize = 1024 * 1024;

fn configmap_size(object: &Value) -> usize {
    object["data"].as_object().map_or(0, |d| {
        d.iter()
            .map(|(k, v)| k.len() + v.as_str().map_or(0, str::len))
            .sum()
    })
}

/// `/api/v1/[namespaces/<ns>/]configmaps[/<name>]`: what the meter's tombstones use. `None`: not this resource.
fn configmaps(s: &mut State, call: &Call, rest: &str) -> Option<Resp> {
    let parts: Vec<&str> = rest.split('/').collect();
    let (ns, name) = match parts.as_slice() {
        ["configmaps"] => (None, None),
        ["namespaces", ns, "configmaps"] => (Some(*ns), None),
        ["namespaces", ns, "configmaps", name] => (Some(*ns), Some(*name)),
        _ => return None,
    };
    Some(match (call.method.as_str(), ns, name) {
        ("GET", ns, None) => {
            let wanted: Vec<(String, String)> = call
                .query
                .split('&')
                .find_map(|p| p.strip_prefix("labelSelector="))
                .map(percent_decode)
                .unwrap_or_default()
                .split(',')
                .filter_map(|t| t.split_once('='))
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect();
            let items: Vec<&Value> = s
                .configmaps
                .iter()
                .filter(|(key, _)| ns.is_none_or(|ns| key.starts_with(&format!("{ns}/"))))
                .map(|(_, o)| o)
                .filter(|o| {
                    wanted.iter().all(|(k, v)| {
                        o["metadata"]["labels"][k.as_str()].as_str() == Some(v.as_str())
                    })
                })
                .collect();
            respond(
                200,
                &json!({"apiVersion": "v1", "kind": "ConfigMapList",
                        "metadata": {"resourceVersion": s.version.to_string()}, "items": items}),
            )
        }
        ("GET", Some(ns), Some(name)) => match s.configmaps.get(&format!("{ns}/{name}")) {
            Some(o) => respond(200, o),
            None => failure(404, &format!("configmaps \"{name}\" not found")),
        },
        ("POST", Some(ns), None) => {
            let Some(mut object) = call.body.clone() else {
                return Some(failure(400, "no body"));
            };
            let name = object["metadata"]["name"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let key = format!("{ns}/{name}");
            if s.configmaps.contains_key(&key) {
                return Some(failure(
                    409,
                    &format!("configmaps \"{name}\" already exists"),
                ));
            }
            if configmap_size(&object) > CONFIGMAP_LIMIT {
                return Some(failure(413, "Request entity too large: limit is 3145728"));
            }
            s.version += 1;
            object["metadata"]["namespace"] = json!(ns);
            object["metadata"]["resourceVersion"] = json!(s.version.to_string());
            s.configmaps.insert(key, object.clone());
            respond(201, &object)
        }
        ("PATCH", Some(ns), Some(name)) if call.content_type.contains("merge-patch") => {
            let key = format!("{ns}/{name}");
            let Some(patch) = call.body.clone() else {
                return Some(failure(400, "no body"));
            };
            let Some(current) = s.configmaps.get(&key).cloned() else {
                return Some(failure(404, &format!("configmaps \"{name}\" not found")));
            };
            if let Some(rv) = patch["metadata"]["resourceVersion"].as_str()
                && current["metadata"]["resourceVersion"].as_str() != Some(rv)
            {
                return Some(failure(
                    409,
                    "Operation cannot be fulfilled: the object has been modified",
                ));
            }
            let mut object = current;
            if let Some(changes) = patch["data"].as_object() {
                let data = object["data"].take();
                let mut data = data.as_object().cloned().unwrap_or_default();
                for (k, v) in changes {
                    if v.is_null() {
                        data.remove(k);
                    } else {
                        data.insert(k.clone(), v.clone());
                    }
                }
                object["data"] = Value::Object(data);
            }
            if configmap_size(&object) > CONFIGMAP_LIMIT {
                return Some(failure(
                    422,
                    "ConfigMap is invalid: Too long: must have at most 1048576 bytes",
                ));
            }
            s.version += 1;
            object["metadata"]["resourceVersion"] = json!(s.version.to_string());
            s.configmaps.insert(key, object.clone());
            respond(200, &object)
        }
        ("DELETE", Some(ns), Some(name)) => {
            let key = format!("{ns}/{name}");
            let Some(current) = s.configmaps.get(&key) else {
                return Some(failure(404, &format!("configmaps \"{name}\" not found")));
            };
            if let Some(rv) = call
                .body
                .as_ref()
                .and_then(|b| b["preconditions"]["resourceVersion"].as_str())
                && current["metadata"]["resourceVersion"].as_str() != Some(rv)
            {
                return Some(failure(
                    409,
                    "Operation cannot be fulfilled: the object has been modified",
                ));
            }
            s.configmaps.remove(&key);
            respond(
                200,
                &json!({"apiVersion": "v1", "kind": "Status", "status": "Success", "metadata": {}}),
            )
        }
        _ => failure(405, "not served by the fake"),
    })
}

fn failure(code: u16, message: &str) -> Resp {
    let reason = match code {
        404 => "NotFound",
        409 => "Conflict",
        413 => "RequestEntityTooLarge",
        422 => "Invalid",
        403 => "Forbidden",
        503 => "ServiceUnavailable",
        _ => "Failure",
    };
    respond(
        code,
        &json!({"apiVersion": "v1", "kind": "Status", "status": "Failure",
                "message": message, "reason": reason, "code": code}),
    )
}
