//! The `ingress` route provider (AD-090, AD-020): an `Ingress` for each `AgentRoute`, and an additive `NetworkPolicy`.
//!
//! [`IngressRouteProvider`] is a [`RouteProvider`] over core `networking.k8s.io/v1`, so it needs no CRD beyond the
//! platform's own. For the route `<route>` that names the agent `<agent>` of namespace `<ns>` it makes:
//!
//! * the `Ingress` `<route>`: one rule per hostname, each sending `/` to the Service `<agent>` (the agent's front,
//!   awake or asleep), on the port the agent serves (`http`); a `tls` entry when the route names a TLS Secret;
//!   the class and the fixed annotations of the provider's entry in the operator's file;
//! * the `NetworkPolicy` `<route>-ingress`, **only when the agent already has a policy of its own** (`<agent>`) and the
//!   provider names peers: it admits those peers to the agent's pods on that port. A pod that no policy selects is
//!   already open, and a policy that selects it would close it to everyone else, so the route never makes the first
//!   one.
//!
//! The agent's own objects are not touched, so adding a route changes no pod template and no digest. Both objects
//! carry an owner reference to the **route** (read from the API server by its name; none when the route is not
//! there), so deleting the route removes them. Neither carries the operator's own `managed-by` value, which the
//! runtime provider lists, and prunes by, for the agent's objects.
//!
//! # Claims
//!
//! A hostname names one route of a namespace. The provider lists the namespace's `Ingress`es it made and refuses a
//! route that lists a hostname another one holds ([`RouteRefusal::HostnameClaimed`]). The lists are read under one
//! lock, so two routes of one operator cannot both take a hostname. A route is refused **before** anything is written.
//!
//! # What it needs of the cluster
//!
//! In each watched namespace: `get`, `list`, `patch`, `create` and `delete` on `ingresses` and `networkpolicies`,
//! and `get` on `agentroutes`. Nothing on Secrets: a TLS Secret is named, never read.

#![warn(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use std::collections::BTreeMap;

use aap_api::AgentRoute;
use aap_ports::{RouteError, RouteId, RouteProvider, RouteRefusal, RouteSpec, RouteState};
use aap_runtime_kubernetes::names::{
    FIELD_MANAGER, INSTANCE_LABEL, MANAGED_BY_LABEL, MANAGED_BY_VALUE,
};
use aap_runtime_kubernetes::render::PORT_NAME;
use futures::future::BoxFuture;
use k8s_openapi::api::networking::v1::{
    HTTPIngressPath, HTTPIngressRuleValue, Ingress, IngressBackend, IngressRule,
    IngressServiceBackend, IngressSpec, IngressTLS, NetworkPolicy, NetworkPolicyIngressRule,
    NetworkPolicyPeer, NetworkPolicyPort, NetworkPolicySpec, ServiceBackendPort,
};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{LabelSelector, ObjectMeta, OwnerReference};
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
use kube::api::{DeleteParams, Patch, PatchParams};
use kube::{Api, Client, Resource};
use tokio::sync::Mutex;

/// The value of `app.kubernetes.io/managed-by` on what this provider makes. Not the runtime provider's value: that
/// one lists the agent's objects and prunes the ones it did not render.
pub const MANAGED_BY: &str = "aap-route";

/// The annotation that names the route an `Ingress` or `NetworkPolicy` is for. An annotation, not a label: a route's
/// name may be longer than a label value.
pub const ROUTE_ANNOTATION: &str = "agents.vymalo.com/route";

/// What a route's `NetworkPolicy` is called: `<route>-ingress`.
pub fn policy_name(route: &str) -> String {
    format!("{route}-ingress")
}

/// A route name the provider can name its `NetworkPolicy` after: `<route>-ingress` is a Kubernetes name too.
const MAX_ROUTE_NAME: usize = 253 - "-ingress".len();

/// Pods the ingress controller runs as: the `from` of the route's `NetworkPolicy`. Both selectors set mean both must
/// match (one peer, as the API reads it); one set means that one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Peer {
    /// Labels of the peer's namespace. Empty: not selected by namespace, so the agent's own namespace.
    pub namespace_labels: BTreeMap<String, String>,
    /// Labels of the peer's pods. Empty: every pod of the selected namespace.
    pub pod_labels: BTreeMap<String, String>,
}

/// One provider's entry of the operator's file, checked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IngressConfig {
    /// `spec.ingressClassName` of every `Ingress`. Absent: the cluster's default class.
    pub ingress_class: Option<String>,
    /// Annotations put on every `Ingress`, as the operator's file states them. A route cannot add one.
    pub annotations: BTreeMap<String, String>,
    /// Whether a route may be `visibility.public`. **Off by default:** a public route is refused.
    pub allow_public: bool,
    /// The ingress controller's pods, which the route's `NetworkPolicy` admits. Empty: no policy is made.
    pub peers: Vec<Peer>,
}

impl IngressConfig {
    /// Whether the entry can be used.
    ///
    /// # Errors
    ///
    /// The first fault, named: an empty class, an annotation whose key is not a Kubernetes name or that injects
    /// configuration (a key with `snippet` in it), a peer that selects nothing, or an empty label.
    pub fn check(&self) -> Result<(), String> {
        if self.ingress_class.as_deref().is_some_and(str::is_empty) {
            return Err("ingressClassName is empty".to_owned());
        }
        for key in self.annotations.keys() {
            if !is_annotation_key(key) {
                return Err(format!(
                    "annotation {key:?} is not a Kubernetes annotation key"
                ));
            }
            if key.to_ascii_lowercase().contains("snippet") {
                return Err(format!(
                    "annotation {key:?} injects configuration into the ingress controller: a route's hostname could then carry it"
                ));
            }
        }
        for (at, peer) in self.peers.iter().enumerate() {
            if peer.namespace_labels.is_empty() && peer.pod_labels.is_empty() {
                return Err(format!(
                    "peers[{at}] selects nothing: it would admit every pod"
                ));
            }
            for (k, v) in peer.namespace_labels.iter().chain(&peer.pod_labels) {
                if k.is_empty()
                    || v.chars().any(char::is_whitespace)
                    || k.chars().any(char::is_whitespace)
                {
                    return Err(format!(
                        "peers[{at}] has an empty or spaced label {k:?}={v:?}"
                    ));
                }
            }
        }
        Ok(())
    }
}

/// `prefix/name` or `name`: a Kubernetes qualified name, as an annotation key is.
fn is_annotation_key(key: &str) -> bool {
    let (prefix, name) = key
        .rsplit_once('/')
        .map_or((None, key), |(p, n)| (Some(p), n));
    let name_ok = !name.is_empty()
        && name.len() <= 63
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.ends_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    let prefix_ok = prefix.is_none_or(|p| {
        !p.is_empty()
            && p.len() <= 253
            && p.split('.').all(|l| {
                !l.is_empty()
                    && l.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
                    && l.ends_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
                    && l.chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            })
    });
    name_ok && prefix_ok
}

/// Makes the routes of a cluster real as `Ingress`es.
pub struct IngressRouteProvider {
    client: Client,
    config: IngressConfig,
    /// One writer at a time: the claims are read and then written, and two routes must not both take a hostname.
    lock: Mutex<()>,
}

impl IngressRouteProvider {
    /// A provider that speaks to `client` and follows `config`.
    ///
    /// # Errors
    ///
    /// [`IngressConfig::check`] says the entry cannot be used.
    pub fn new(client: Client, config: IngressConfig) -> Result<Self, String> {
        config.check()?;
        Ok(Self {
            client,
            config,
            lock: Mutex::new(()),
        })
    }

    /// Whether this provider allows public routes.
    pub const fn allows_public(&self) -> bool {
        self.config.allow_public
    }

    fn ingresses(&self, namespace: &str) -> Api<Ingress> {
        Api::namespaced(self.client.clone(), namespace)
    }

    fn policies(&self, namespace: &str) -> Api<NetworkPolicy> {
        Api::namespaced(self.client.clone(), namespace)
    }

    /// The owner reference to the route, when the API server has it.
    async fn owner(&self, id: &RouteId) -> Result<Vec<OwnerReference>, RouteError> {
        let api: Api<AgentRoute> = Api::namespaced(self.client.clone(), &id.namespace);
        let Some(route) = api.get_opt(&id.name).await.map_err(unavailable)? else {
            return Ok(Vec::new());
        };
        Ok(route
            .meta()
            .uid
            .clone()
            .map(|uid| OwnerReference {
                api_version: AgentRoute::api_version(&()).into_owned(),
                kind: AgentRoute::kind(&()).into_owned(),
                name: id.name.clone(),
                uid,
                controller: Some(true),
                block_owner_deletion: None,
            })
            .into_iter()
            .collect())
    }

    fn meta(&self, name: &str, route: &RouteSpec, owners: &[OwnerReference]) -> ObjectMeta {
        ObjectMeta {
            name: Some(name.to_owned()),
            namespace: Some(route.id.namespace.clone()),
            labels: Some(BTreeMap::from([(
                MANAGED_BY_LABEL.to_owned(),
                MANAGED_BY.to_owned(),
            )])),
            owner_references: (!owners.is_empty()).then(|| owners.to_vec()),
            ..ObjectMeta::default()
        }
    }

    fn ingress(&self, route: &RouteSpec, owners: &[OwnerReference]) -> Ingress {
        let mut meta = self.meta(&route.id.name, route, owners);
        let mut annotations = self.config.annotations.clone();
        annotations.insert(ROUTE_ANNOTATION.to_owned(), route.id.name.clone());
        meta.annotations = Some(annotations);
        let backend = IngressBackend {
            service: Some(IngressServiceBackend {
                name: route.agent.clone(),
                port: Some(ServiceBackendPort {
                    name: Some(PORT_NAME.to_owned()),
                    number: None,
                }),
            }),
            resource: None,
        };
        Ingress {
            metadata: meta,
            spec: Some(IngressSpec {
                ingress_class_name: self.config.ingress_class.clone(),
                rules: Some(
                    route
                        .hostnames
                        .iter()
                        .map(|host| IngressRule {
                            host: Some(host.clone()),
                            http: Some(HTTPIngressRuleValue {
                                paths: vec![HTTPIngressPath {
                                    path: Some("/".to_owned()),
                                    path_type: "Prefix".to_owned(),
                                    backend: backend.clone(),
                                }],
                            }),
                        })
                        .collect(),
                ),
                tls: route.tls_secret.as_ref().map(|secret| {
                    vec![IngressTLS {
                        hosts: Some(route.hostnames.clone()),
                        secret_name: Some(secret.clone()),
                    }]
                }),
                ..IngressSpec::default()
            }),
            status: None,
        }
    }

    /// The additive policy: the peers may reach the agent's pods on the port the agent serves.
    fn policy(&self, route: &RouteSpec, owners: &[OwnerReference]) -> NetworkPolicy {
        let mut meta = self.meta(&policy_name(&route.id.name), route, owners);
        meta.annotations = Some(BTreeMap::from([(
            ROUTE_ANNOTATION.to_owned(),
            route.id.name.clone(),
        )]));
        let selector = |labels: &BTreeMap<String, String>| LabelSelector {
            match_labels: Some(labels.clone()),
            match_expressions: None,
        };
        let from = self
            .config
            .peers
            .iter()
            .map(|peer| NetworkPolicyPeer {
                namespace_selector: (!peer.namespace_labels.is_empty())
                    .then(|| selector(&peer.namespace_labels)),
                pod_selector: (!peer.pod_labels.is_empty()).then(|| selector(&peer.pod_labels)),
                ip_block: None,
            })
            .collect();
        NetworkPolicy {
            metadata: meta,
            spec: Some(NetworkPolicySpec {
                // The pods of the agent: the same selection the agent's own policy makes.
                pod_selector: Some(LabelSelector {
                    match_labels: Some(BTreeMap::from([
                        (MANAGED_BY_LABEL.to_owned(), MANAGED_BY_VALUE.to_owned()),
                        (INSTANCE_LABEL.to_owned(), route.agent.clone()),
                    ])),
                    match_expressions: None,
                }),
                policy_types: Some(vec!["Ingress".to_owned()]),
                ingress: Some(vec![NetworkPolicyIngressRule {
                    from: Some(from),
                    ports: Some(vec![NetworkPolicyPort {
                        protocol: Some("TCP".to_owned()),
                        port: Some(IntOrString::String(PORT_NAME.to_owned())),
                        end_port: None,
                    }]),
                }]),
                ..NetworkPolicySpec::default()
            }),
        }
    }

    async fn apply<K>(&self, api: &Api<K>, name: &str, object: &K) -> Result<(), RouteError>
    where
        K: Resource + Clone + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug,
    {
        api.patch(
            name,
            &PatchParams::apply(FIELD_MANAGER).force(),
            &Patch::Apply(object),
        )
        .await
        .map(drop)
        .map_err(unavailable)
    }

    /// Delete the object `name` when it is one this provider made. Gone, or not ours: nothing happens.
    async fn remove<K>(&self, api: &Api<K>, name: &str) -> Result<(), RouteError>
    where
        K: Resource<DynamicType = ()> + Clone + serde::de::DeserializeOwned + std::fmt::Debug,
    {
        let Some(object) = api.get_opt(name).await.map_err(unavailable)? else {
            return Ok(());
        };
        if !is_ours(object.meta()) {
            return Ok(());
        }
        match api.delete(name, &DeleteParams::default()).await {
            Ok(_) => Ok(()),
            Err(kube::Error::Api(status)) if status.code == 404 => Ok(()),
            Err(e) => Err(unavailable(e)),
        }
    }

    /// The route whose hostnames clash with `route`'s, and the hostname.
    async fn claim(&self, route: &RouteSpec) -> Result<Option<(String, RouteId)>, RouteError> {
        let held = self
            .ingresses(&route.id.namespace)
            .list(&kube::api::ListParams::default())
            .await
            .map_err(unavailable)?;
        let mine = held
            .items
            .iter()
            .find(|i| i.metadata.name.as_deref() == Some(route.id.name.as_str()));
        if let Some(i) = mine
            && !is_ours(&i.metadata)
        {
            return Err(RouteError::Invalid(format!(
                "an Ingress named {} exists in {} and is not a route's: the route cannot take its name",
                route.id.name, route.id.namespace
            )));
        }
        for host in &route.hostnames {
            for other in held.items.iter().filter(|i| is_ours(&i.metadata)) {
                let Some(name) = other.metadata.name.as_deref() else {
                    continue;
                };
                if name == route.id.name {
                    continue;
                }
                let hosts = other
                    .spec
                    .iter()
                    .flat_map(|s| s.rules.iter().flatten())
                    .filter_map(|r| r.host.as_deref());
                if hosts.into_iter().any(|h| h == host) {
                    return Ok(Some((
                        host.clone(),
                        RouteId::new(
                            route.id.namespace.clone(),
                            other
                                .metadata
                                .annotations
                                .as_ref()
                                .and_then(|a| a.get(ROUTE_ANNOTATION))
                                .cloned()
                                .unwrap_or_else(|| name.to_owned()),
                        ),
                    )));
                }
            }
        }
        Ok(None)
    }

    async fn ensure_locked(&self, route: &RouteSpec) -> Result<RouteState, RouteError> {
        if let Some((hostname, by)) = self.claim(route).await? {
            return Ok(RouteState::Refused(RouteRefusal::HostnameClaimed {
                hostname,
                by,
            }));
        }
        let owners = self.owner(&route.id).await?;
        let policies = self.policies(&route.id.namespace);
        let policy = policy_name(&route.id.name);
        // The policy is made only beside one of the agent's own: a pod that no policy selects is open already, and the
        // first policy that selects it would close it to every peer but ours.
        let agent_has_policy = !self.config.peers.is_empty()
            && policies
                .get_opt(&route.agent)
                .await
                .map_err(unavailable)?
                .is_some();
        if agent_has_policy {
            if let Some(existing) = policies.get_opt(&policy).await.map_err(unavailable)?
                && !is_ours(&existing.metadata)
            {
                return Err(RouteError::Invalid(format!(
                    "a NetworkPolicy named {policy} exists in {} and is not a route's: the route cannot take its name",
                    route.id.namespace
                )));
            }
            self.apply(&policies, &policy, &self.policy(route, &owners))
                .await?;
        } else {
            self.remove(&policies, &policy).await?;
        }
        let ingresses = self.ingresses(&route.id.namespace);
        self.apply(&ingresses, &route.id.name, &self.ingress(route, &owners))
            .await?;
        Ok(RouteState::Programmed)
    }
}

/// Made by this provider: it carries its `managed-by` value.
fn is_ours(meta: &ObjectMeta) -> bool {
    meta.labels
        .as_ref()
        .and_then(|l| l.get(MANAGED_BY_LABEL))
        .is_some_and(|v| v == MANAGED_BY)
}

fn unavailable(e: kube::Error) -> RouteError {
    RouteError::Unavailable(Box::new(e))
}

impl RouteProvider for IngressRouteProvider {
    fn ensure<'a>(&'a self, route: &'a RouteSpec) -> BoxFuture<'a, Result<RouteState, RouteError>> {
        Box::pin(async move {
            route.check()?;
            if route.id.name.len() > MAX_ROUTE_NAME {
                return Err(RouteError::Invalid(format!(
                    "the route's name is longer than {MAX_ROUTE_NAME} characters, and its policy is named after it"
                )));
            }
            if route.public && !self.config.allow_public {
                return Ok(RouteState::Refused(RouteRefusal::PublicNotAllowed));
            }
            let _one_at_a_time = self.lock.lock().await;
            self.ensure_locked(route).await
        })
    }

    fn delete<'a>(&'a self, id: &'a RouteId) -> BoxFuture<'a, Result<(), RouteError>> {
        Box::pin(async move {
            let _one_at_a_time = self.lock.lock().await;
            self.remove(&self.policies(&id.namespace), &policy_name(&id.name))
                .await?;
            self.remove(&self.ingresses(&id.namespace), &id.name).await
        })
    }

    fn state<'a>(
        &'a self,
        id: &'a RouteId,
    ) -> BoxFuture<'a, Result<Option<RouteState>, RouteError>> {
        Box::pin(async move {
            let held = self
                .ingresses(&id.namespace)
                .get_opt(&id.name)
                .await
                .map_err(unavailable)?;
            Ok(held
                .filter(|i| is_ours(&i.metadata))
                .map(|_| RouteState::Programmed))
        })
    }
}
