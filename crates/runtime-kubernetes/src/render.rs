//! A `RuntimeSpec` into the Kubernetes objects it stands for. Pure: no client, no I/O, so the
//! objects can be read in golden files and checked without a cluster.
//!
//! | Object | When |
//! |---|---|
//! | `StatefulSet` `<workload>` | the workload has a stable identity (`Workload::stable_identity`) |
//! | `Deployment` `<workload>` | it has not |
//! | `PodDisruptionBudget` `<workload>` | `Workload::min_available` is set, or the workload is a `Deployment` of more than one replica (`minAvailable: 1`) |
//! | `Service` `<service>` | always, selecting `Network::selects` (or `Network::route_to` while it is set) |
//! | `Service` `<service>-direct` | `Network::direct` (the activator forwards to it while the deployment fronts the agent) |
//! | `NetworkPolicy` `<service>` | `Network::allow_from` is not empty |
//! | `ConfigMap` `<file set>` | one per `FileSet` |
//! | `PersistentVolumeClaim` `<service>-<volume>` | a `Shared` persistent volume |
//! | `ServiceAccount` `<account>` | `RuntimeSpec::run_pods` (slice D15a): the account the workers run as |
//! | `RoleBinding`, `ResourceQuota`, `NetworkPolicy` `<service>-run-pods` | run pods: the account bound to the deployment's role, what the run pods may use, what they may reach |
//! | `ConfigMap` `<service>-run-pods-policy` | run pods: the parameters of the admission policy that guards the pods the account makes |
//! | `Deployment`, `Service`, `ServiceAccount`, `NetworkPolicy`, `ConfigMap` `<service>-egress` (`-allow`), `PodDisruptionBudget` | run pods (slice D15c): the egress proxy, the one way out of a run pod |
//!
//! The claims of a `PerReplica` volume are the StatefulSet's `volumeClaimTemplates`. **Data objects
//! carry no owner reference**; compute objects carry the owner reference the `OwnerHandle` stands for.

use std::collections::BTreeMap;

use aap_ports::{
    Container, DeletionPolicy, EnvValue, FileSet, FsGroupChangePolicy, Network, OwnerHandle,
    PersistentVolume, Placement, Probe, ProbeAction, Protocol, Resources, Role, RunPods, RuntimeId,
    RuntimeSpec, Security, Sharing, VolumeSource, VolumeSpec, Workload,
};
use k8s_openapi::api::apps::v1::{
    Deployment, DeploymentSpec, StatefulSet, StatefulSetPersistentVolumeClaimRetentionPolicy,
    StatefulSetSpec, StatefulSetUpdateStrategy,
};
use k8s_openapi::api::core::v1 as core;
use k8s_openapi::api::networking::v1 as net;
use k8s_openapi::api::policy::v1::{PodDisruptionBudget, PodDisruptionBudgetSpec};
use k8s_openapi::api::rbac::v1 as rbac;
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{LabelSelector, ObjectMeta, OwnerReference};
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
use serde::{Deserialize, Serialize};

use crate::error::Error;
use crate::names::{
    self, DELETION_POLICY_ANNOTATION, DIGEST_ANNOTATION, RUN_PODS_POLICY_LABEL, VOLUME_LABEL,
    service_labels,
};

/// The annotation of the egress proxy's pods that carries the digest of its allow-list. The process reads the file at
/// start only, so a changed list changes the annotation and is a rollout of the proxy (the coder chart's name for it).
pub const EGRESS_ALLOW_ANNOTATION: &str = "checksum/egress-allow";

/// The seconds an egress proxy's pod has to stop: the 25 s `adam-egress` drains its tunnels for after the signal, after the
/// sleep that lets the Service stop sending it connections (adam-rs ADR 0042).
const EGRESS_GRACE_SECS: i64 = 45;
/// The sleep before the signal, in seconds.
const EGRESS_PRESTOP_SLEEP: &str = "5";
/// The name of the proxy's container, of its port and of the volume of its allow-list.
const EGRESS_CONTAINER: &str = "egress";
const EGRESS_PORT_NAME: &str = "proxy";
const EGRESS_ALLOW_VOLUME: &str = "allow";

/// The `kube-api-access` volume a pod with [`VolumeSource::AccountToken`] gets, as the kubelet makes its own: the lifetime of
/// the token (an hour, plus the seven seconds the kubelet adds), the ConfigMap that holds the cluster's certificate authority
/// in every namespace, and the mode of the files (0644, written in decimal so that no YAML reader takes it for another number).
const ACCOUNT_TOKEN_EXPIRATION_SECS: i64 = 3607;
const ROOT_CA_CONFIG_MAP: &str = "kube-root-ca.crt";
const ACCOUNT_VOLUME_MODE: i32 = 420;
/// The file name a [`VolumeSource::AudienceToken`] projects its token at, and the mode of the directory (`0o440`, so
/// only the container's own user reads it). A signer names the file in `RUN_CERT_TOKEN_FILE`.
const AUDIENCE_TOKEN_FILE: &str = "token";
const AUDIENCE_VOLUME_MODE: i32 = 288;

/// The name of the container port every agent serves.
pub const PORT_NAME: &str = "http";
/// The name of the activity listener's container port and Service port (AD-058, ANR-1030a).
pub const ACTIVITY_PORT_NAME: &str = "activity";

/// The workload of a spec, as the object that runs it.
#[derive(Clone, Debug, PartialEq)]
pub enum WorkloadObject {
    /// Stable pod names and a claim per replica.
    StatefulSet(Box<StatefulSet>),
    /// Interchangeable pods.
    Deployment(Box<Deployment>),
}

impl WorkloadObject {
    /// The object's name.
    pub fn name(&self) -> &str {
        let meta = match self {
            Self::StatefulSet(s) => &s.metadata,
            Self::Deployment(d) => &d.metadata,
        };
        meta.name.as_deref().unwrap_or_default()
    }

    /// `StatefulSet` or `Deployment`.
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::StatefulSet(_) => "StatefulSet",
            Self::Deployment(_) => "Deployment",
        }
    }
}

/// Everything a spec stands for, in the order it is applied: file sets and claims first (pods mount
/// them), then the Service, the workloads, the budgets and the policy.
#[derive(Clone, Debug, PartialEq)]
pub struct Rendered {
    /// One per `FileSet`.
    pub config_maps: Vec<core::ConfigMap>,
    /// One per `Shared` persistent volume.
    pub claims: Vec<core::PersistentVolumeClaim>,
    /// The Service.
    pub service: core::Service,
    /// The Service of the service this workload is the front of (`Network::front`): the same pods and ports under the
    /// service's name, which no revision's id names. It carries the service's labels, not the workload's, so it is one object
    /// whichever revision fronts it.
    pub front_service: Option<core::Service>,
    /// `<svc>-direct`: the workload's selector under a name of its own, while the deployment fronts the agent with an
    /// activator (AD-058 P3a-2), so the activator has a stable name to forward to whether `<svc>` selects its own pods
    /// or the workload's.
    pub direct_service: Option<core::Service>,
    /// The workloads and the role each runs, in the order of the spec.
    pub workloads: Vec<(Role, WorkloadObject)>,
    /// One per workload with `min_available`.
    pub disruption_budgets: Vec<PodDisruptionBudget>,
    /// Only when someone is allowed from.
    pub network_policy: Option<net::NetworkPolicy>,
    /// The policy must be applied before the Service and the workloads: it guards an activity listener (ANR-1030a), so
    /// no pod serves the listener before the policy that keeps it to the operator exists; or an activator fronts the
    /// agent (AD-058 P3a-2), so no forward through `<svc>-direct` meets a policy that does not admit it yet.
    pub policy_first: bool,
    /// Only with run pods: what the account that makes them, and what they, may do.
    pub run_pods: Option<RunPodObjects>,
}

/// The objects of a service's run pods (slice D15a), beside the template, which is a file set. None of them
/// is cluster-scoped: the operator is namespaced, and what is (the priority class, the admission policy and its
/// binding, the role) is the operator chart's.
#[derive(Clone, Debug, PartialEq)]
pub struct RunPodObjects {
    /// The parameters of the admission policy for this service: which account it is for and what the pods it makes
    /// may be. The policy and its binding are the chart's; the binding selects this by a label.
    pub policy_params: core::ConfigMap,
    /// The account the workers run as. Its token is mounted by the workers' pods alone.
    pub service_account: core::ServiceAccount,
    /// What the run pods of the service may use in all.
    pub quota: core::ResourceQuota,
    /// What they may reach: DNS, the egress proxy and nothing else (deny by default).
    pub network_policy: net::NetworkPolicy,
    /// The one way out of a run pod to the internet (slice D15c).
    pub egress_proxy: EgressProxyObjects,
    /// The account bound to the deployment's role: the right to make, find, watch and delete pods and `exec` in them.
    pub role_binding: rbac::RoleBinding,
}

/// The objects of a service's egress proxy (slice D15c; adam-rs ADR 0042), named and labelled as the coder chart's are for a
/// release, with the service's name in place of the release's.
#[derive(Clone, Debug, PartialEq)]
pub struct EgressProxyObjects {
    /// The allow-list, a file the proxy reads at start.
    pub allow_list: core::ConfigMap,
    /// The account of its pods: no token.
    pub service_account: core::ServiceAccount,
    /// Its pods.
    pub deployment: Deployment,
    /// What the run pods' variables name.
    pub service: core::Service,
    /// Keeps one pod up through a drain. Only with more than one replica.
    pub disruption_budget: Option<PodDisruptionBudget>,
    /// Ingress from the run pods alone; egress to DNS and the internet on the proxy's ports, except the ranges it never reaches.
    pub network_policy: net::NetworkPolicy,
}

impl EgressProxyObjects {
    /// Every object, in the order it is applied: the file and the account its pods mount, the pods, what routes to them and
    /// the policy.
    pub fn documents(&self) -> Vec<serde_json::Value> {
        fn doc<T: Serialize>(o: &T) -> serde_json::Value {
            serde_json::to_value(o).unwrap_or(serde_json::Value::Null)
        }
        let mut out = vec![
            doc(&self.allow_list),
            doc(&self.service_account),
            doc(&self.deployment),
            doc(&self.service),
        ];
        out.extend(self.disruption_budget.iter().map(doc));
        out.push(doc(&self.network_policy));
        out
    }
}

impl Rendered {
    /// Every object as JSON, in the order it is applied. The golden files are this, as YAML.
    pub fn documents(&self) -> Vec<serde_json::Value> {
        fn doc<T: Serialize>(o: &T) -> serde_json::Value {
            serde_json::to_value(o).unwrap_or(serde_json::Value::Null)
        }
        let mut out: Vec<serde_json::Value> = Vec::new();
        out.extend(self.config_maps.iter().map(doc));
        if let Some(r) = &self.run_pods {
            // The parameters of the guard and the account exist before the right to make pods does.
            out.push(doc(&r.policy_params));
            out.push(doc(&r.service_account));
            out.push(doc(&r.quota));
            out.extend(r.egress_proxy.documents());
            out.push(doc(&r.network_policy));
            out.push(doc(&r.role_binding));
        }
        out.extend(self.claims.iter().map(doc));
        out.push(doc(&self.service));
        out.extend(self.front_service.iter().map(doc));
        if let Some(direct) = &self.direct_service {
            out.push(doc(direct));
        }
        for (_, w) in &self.workloads {
            out.push(match w {
                WorkloadObject::StatefulSet(s) => doc(s.as_ref()),
                WorkloadObject::Deployment(d) => doc(d.as_ref()),
            });
        }
        out.extend(self.disruption_budgets.iter().map(doc));
        out.extend(self.network_policy.iter().map(doc));
        out
    }
}

// ---------------------------------------------------------------- the owner

/// What an [`OwnerHandle`] holds for this provider: the object that owns the runtime.
#[derive(Debug, Serialize, Deserialize)]
struct OwnerToken {
    #[serde(rename = "apiVersion")]
    api_version: String,
    kind: String,
    name: String,
    uid: String,
}

/// The handle of an owner: `agents.vymalo.com/v1alpha1`, `AgentService`, its name and its uid, which
/// the controller reads from the object it reconciles. The controller never looks inside it.
pub fn owner_handle(
    api_version: impl Into<String>,
    kind: impl Into<String>,
    name: impl Into<String>,
    uid: impl Into<String>,
) -> OwnerHandle {
    let token = OwnerToken {
        api_version: api_version.into(),
        kind: kind.into(),
        name: name.into(),
        uid: uid.into(),
    };
    // A struct of four strings always serialises.
    OwnerHandle::new(serde_json::to_string(&token).unwrap_or_default())
}

/// The owner references a handle stands for. A handle that is not this provider's encoding (empty,
/// or a test's) stands for no owner: nothing is garbage collected on its account, and the
/// finalizer's explicit `delete` remains what removes the compute.
fn owner_references(handle: &OwnerHandle) -> Option<Vec<OwnerReference>> {
    let token: OwnerToken = serde_json::from_str(handle.token()).ok()?;
    if token.uid.is_empty() || token.name.is_empty() || token.kind.is_empty() {
        return None;
    }
    Some(vec![OwnerReference {
        api_version: token.api_version,
        kind: token.kind,
        name: token.name,
        uid: token.uid,
        controller: Some(true),
        block_owner_deletion: None,
    }])
}

// ---------------------------------------------------------------- the render

/// Make the objects of `spec` for the runtime `id`.
///
/// # Errors
///
/// [`Error::InvalidSpec`] when the spec asks for what Kubernetes cannot do and
/// `RuntimeSpec::check` does not cover: a probe on a port the container does not serve, a
/// per-replica volume on pods with no stable identity, a claim defined twice differently, a number
/// out of range, a file path that cannot be a ConfigMap key.
pub fn render(id: &RuntimeId, spec: &RuntimeSpec) -> Result<Rendered, Error> {
    if id.scope().is_empty() || id.name().is_empty() {
        return Err(Error::InvalidSpec(
            "the runtime id needs a namespace and a name".to_owned(),
        ));
    }
    let cx = Cx {
        id,
        spec,
        owner: owner_references(&spec.owner),
    };
    let config_maps = spec
        .file_sets
        .iter()
        .map(|f| cx.config_map(f))
        .collect::<Result<Vec<_>, _>>()?;

    let mut claims: BTreeMap<String, core::PersistentVolumeClaim> = BTreeMap::new();
    let mut workloads = Vec::new();
    let mut disruption_budgets = Vec::new();
    for w in &spec.workloads {
        let (object, shared) = cx.workload(w)?;
        for claim in shared {
            let name = claim.metadata.name.clone().unwrap_or_default();
            if let Some(existing) = claims.get(&name)
                && existing != &claim
            {
                return Err(Error::InvalidSpec(format!(
                    "the claim {name} is defined twice, differently"
                )));
            }
            claims.insert(name, claim);
        }
        if let Some(min) = w
            .min_available
            .or_else(|| spread_across_nodes(w).then_some(1))
        {
            disruption_budgets.push(cx.disruption_budget(w, min)?);
        }
        workloads.push((w.role, object));
    }
    Ok(Rendered {
        config_maps,
        claims: claims.into_values().collect(),
        service: cx.service()?,
        front_service: cx.front_service()?,
        direct_service: cx.direct_service(),
        workloads,
        disruption_budgets,
        network_policy: cx.network_policy(),
        policy_first: spec.network.activity.is_some() || spec.network.activator.is_some(),
        run_pods: spec.run_pods.as_ref().map(|r| cx.run_pods(r)).transpose()?,
    })
}

/// The three fields of a pod that say where it goes.
type Placed = (
    Option<BTreeMap<String, String>>,
    Option<Vec<core::Toleration>>,
    Option<core::Affinity>,
);

/// Where the pods of `workload` go. A placement that is not in Kubernetes' spelling is a bug: the deployment's settings are checked
/// when they are read.
fn placed(placement: Option<&Placement>, workload: &str) -> Result<Placed, Error> {
    let Some(p) = placement else {
        return Ok((None, None, None));
    };
    let unplaceable = |what: &str, why: &serde_json::Error| {
        Error::InvalidSpec(format!("workload {workload}: its {what}: {why}"))
    };
    let tolerations = p
        .tolerations
        .iter()
        .cloned()
        .map(serde_json::from_value)
        .collect::<Result<Vec<core::Toleration>, _>>()
        .map_err(|e| unplaceable("tolerations", &e))?;
    let affinity = p
        .node_affinity
        .clone()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| unplaceable("node affinity", &e))?
        .map(|node_affinity| core::Affinity {
            node_affinity: Some(node_affinity),
            ..core::Affinity::default()
        });
    Ok((
        (!p.node_selector.is_empty()).then(|| p.node_selector.clone()),
        (!tolerations.is_empty()).then_some(tolerations),
        affinity,
    ))
}

/// A `Deployment` of more than one replica: its pods are spread over the nodes (one per node at most while a node is free)
/// and a budget keeps one up through a drain, so one node going away never takes the agent down. A `StatefulSet` is left
/// alone: its pods have their own claims, which pin them to a node.
fn spread_across_nodes(w: &Workload) -> bool {
    !w.stable_identity && w.replicas > 1
}

fn invalid(what: impl Into<String>) -> Error {
    Error::InvalidSpec(what.into())
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut hex, b| {
            hex.push_str(&format!("{b:02x}"));
            hex
        })
}

fn int32(what: &str, n: u32) -> Result<i32, Error> {
    i32::try_from(n).map_err(|_| invalid(format!("{what} {n} is out of range")))
}

fn quantities(map: &BTreeMap<String, String>) -> Option<BTreeMap<String, Quantity>> {
    (!map.is_empty()).then(|| {
        map.iter()
            .map(|(k, v)| (k.clone(), Quantity(v.clone())))
            .collect()
    })
}

struct Cx<'a> {
    id: &'a RuntimeId,
    spec: &'a RuntimeSpec,
    owner: Option<Vec<OwnerReference>>,
}

impl Cx<'_> {
    /// Metadata of an object of the service. `owned`: a compute object, which the owner's garbage
    /// collection may take with it. Data objects are not.
    fn meta(
        &self,
        name: &str,
        labels: BTreeMap<String, String>,
        owned: bool,
        policy: bool,
    ) -> ObjectMeta {
        let mut annotations = BTreeMap::new();
        if !self.spec.digest.is_empty() {
            annotations.insert(DIGEST_ANNOTATION.to_owned(), self.spec.digest.clone());
        }
        if policy {
            annotations.insert(
                DELETION_POLICY_ANNOTATION.to_owned(),
                policy_name(self.spec.deletion).to_owned(),
            );
        }
        ObjectMeta {
            name: Some(name.to_owned()),
            namespace: Some(self.id.scope().to_owned()),
            labels: Some(labels),
            annotations: (!annotations.is_empty()).then_some(annotations),
            owner_references: if owned { self.owner.clone() } else { None },
            ..ObjectMeta::default()
        }
    }

    fn config_map(&self, set: &FileSet) -> Result<core::ConfigMap, Error> {
        self.config_map_labelled(set, service_labels(self.id))
    }

    fn config_map_labelled(
        &self,
        set: &FileSet,
        labels: BTreeMap<String, String>,
    ) -> Result<core::ConfigMap, Error> {
        let mut data = BTreeMap::new();
        for (path, content) in &set.files {
            let key = names::config_map_key(path).ok_or_else(|| {
                invalid(format!(
                    "file set {}: the path {path} is too long to be a ConfigMap key",
                    set.name
                ))
            })?;
            data.insert(key, content.clone());
        }
        Ok(core::ConfigMap {
            metadata: self.meta(&set.name, labels, true, false),
            data: Some(data),
            immutable: set.immutable.then_some(true),
            ..core::ConfigMap::default()
        })
    }

    /// The workload's own Service `<id>`. While [`Network::route_to`] is set it sends to the activator, unless the workload is
    /// the front of a service: then the front is the public name and the own Service keeps selecting the workload.
    fn service(&self) -> Result<core::Service, Error> {
        let network = &self.spec.network;
        let route = if network.front.is_none() {
            network.route_to.as_ref()
        } else {
            None
        };
        self.public_service(self.id.name(), service_labels(self.id), route)
    }

    /// `<service>`, the name callers know, for a workload that is the default channel's revision (`Network::front`). It is
    /// labelled as the service's own object (the instance is the service, not the revision), so the revision that stops being
    /// the default does not prune it and the one that becomes the default adopts it. While `route_to` is set it sends there.
    fn front_service(&self) -> Result<Option<core::Service>, Error> {
        let Some(front) = &self.spec.network.front else {
            return Ok(None);
        };
        let owner = RuntimeId::new(self.id.scope(), front.as_str());
        self.public_service(
            front,
            service_labels(&owner),
            self.spec.network.route_to.as_ref(),
        )
        .map(Some)
    }

    fn public_service(
        &self,
        name: &str,
        labels: BTreeMap<String, String>,
        route: Option<&aap_ports::Selector>,
    ) -> Result<core::Service, Error> {
        let Network {
            port,
            selects,
            card_path,
            activity,
            ..
        } = &self.spec.network;
        let mut metadata = self.meta(name, labels, true, false);
        if let Some(path) = card_path {
            metadata
                .annotations
                .get_or_insert_with(BTreeMap::new)
                .insert(names::CARD_PATH_ANNOTATION.to_owned(), path.clone());
        }
        // While it is set, `<svc>` sends to the activator's pods, which hold a request and wake the agent (AD-058
        // P3a-2). A Service selector is a flat map: an expression cannot be expressed, and the spec is refused rather
        // than silently routed somewhere else.
        let selector = match route {
            Some(route) => {
                if !route.match_expressions.is_empty() {
                    return Err(invalid(
                        "the network's route_to has match expressions, which a Service selector cannot express",
                    ));
                }
                route.match_labels.clone()
            }
            None => names::selector_labels(selects, self.id),
        };
        Ok(core::Service {
            metadata,
            spec: Some(core::ServiceSpec {
                type_: Some("ClusterIP".to_owned()),
                selector: Some(selector),
                ports: Some(
                    std::iter::once(core::ServicePort {
                        name: Some(PORT_NAME.to_owned()),
                        port: i32::from(*port),
                        target_port: Some(IntOrString::String(PORT_NAME.to_owned())),
                        protocol: Some("TCP".to_owned()),
                        ..core::ServicePort::default()
                    })
                    // The activity listener (AD-058): a port of its own, which the policy opens to the operator alone.
                    .chain(activity.iter().map(|a| core::ServicePort {
                        name: Some(ACTIVITY_PORT_NAME.to_owned()),
                        port: i32::from(a.port),
                        target_port: Some(IntOrString::String(ACTIVITY_PORT_NAME.to_owned())),
                        protocol: Some("TCP".to_owned()),
                        ..core::ServicePort::default()
                    }))
                    .collect(),
                ),
                ..core::ServiceSpec::default()
            }),
            ..core::Service::default()
        })
    }

    /// `<svc>-direct`: the workload's selector under a name of its own, which the activator forwards to while `<svc>`
    /// selects its own pods (AD-058 P3a-2). `None` unless the spec asks for it.
    fn direct_service(&self) -> Option<core::Service> {
        if !self.spec.network.direct {
            return None;
        }
        let network = &self.spec.network;
        Some(core::Service {
            metadata: self.meta(
                &names::direct_service(self.id),
                service_labels(self.id),
                true,
                false,
            ),
            spec: Some(core::ServiceSpec {
                type_: Some("ClusterIP".to_owned()),
                selector: Some(names::selector_labels(&network.selects, self.id)),
                ports: Some(
                    std::iter::once(core::ServicePort {
                        name: Some(PORT_NAME.to_owned()),
                        port: i32::from(network.port),
                        target_port: Some(IntOrString::String(PORT_NAME.to_owned())),
                        protocol: Some("TCP".to_owned()),
                        ..core::ServicePort::default()
                    })
                    // The operator's idle poll asks the activity listener here, because `<svc>` routes to the activator.
                    .chain(network.activity.iter().map(|a| core::ServicePort {
                        name: Some(ACTIVITY_PORT_NAME.to_owned()),
                        port: i32::from(a.port),
                        target_port: Some(IntOrString::String(ACTIVITY_PORT_NAME.to_owned())),
                        protocol: Some("TCP".to_owned()),
                        ..core::ServicePort::default()
                    }))
                    .collect(),
                ),
                ..core::ServiceSpec::default()
            }),
            ..core::Service::default()
        })
    }

    /// Ingress on the container port from the peers, and no egress rule: the agent needs git hosts,
    /// the model gateway and registries.
    fn network_policy(&self) -> Option<net::NetworkPolicy> {
        let network = &self.spec.network;
        // No peers and no activity listener: **no policy is made, so every pod of the cluster reaches the A2A port**. With
        // the listener, a policy is needed to keep it to the operator, and then the A2A rule stays as open as it was
        // without a policy (no `from`).
        if network.allow_from.is_empty() && network.activity.is_none() {
            return None;
        }
        // The activator's pods (`activator`, set whenever an activator is configured) are admitted awake and asleep: a
        // forward through `<svc>-direct` may arrive after the switch-back (AD-058 P3a-2). `route_to` is only where
        // `<svc>` sends while the agent sleeps. With an empty `allow_from` the rule has no `from` and admits them
        // already: naming them there would shut everyone else out.
        let mut a2a_peers: Vec<net::NetworkPolicyPeer> =
            network.allow_from.iter().map(peer).collect();
        if !a2a_peers.is_empty()
            && let Some(activator) = &network.activator
        {
            a2a_peers.push(net::NetworkPolicyPeer {
                pod_selector: Some(selector(activator)),
                ..net::NetworkPolicyPeer::default()
            });
        }
        // None when nobody is named: the A2A rule stays as open as it was without a policy (no `from`).
        let a2a_peers = (!a2a_peers.is_empty()).then_some(a2a_peers);
        let mut ingress = vec![net::NetworkPolicyIngressRule {
            from: a2a_peers,
            ports: Some(vec![net::NetworkPolicyPort {
                protocol: Some("TCP".to_owned()),
                port: Some(IntOrString::Int(i32::from(network.port))),
                end_port: None,
            }]),
        }];
        if let Some(a) = &network.activity {
            // One entry holding both selectors: two entries would be an OR, and any pod of the operator's namespace
            // (or any pod with its labels) would reach the listener.
            ingress.push(net::NetworkPolicyIngressRule {
                from: Some(vec![peer(&a.from)]),
                ports: Some(vec![net::NetworkPolicyPort {
                    protocol: Some("TCP".to_owned()),
                    port: Some(IntOrString::Int(i32::from(a.port))),
                    end_port: None,
                }]),
            });
        }
        Some(net::NetworkPolicy {
            metadata: self.meta(self.id.name(), service_labels(self.id), true, false),
            spec: Some(net::NetworkPolicySpec {
                // Every pod of the service, whatever its workload.
                pod_selector: Some(LabelSelector {
                    match_labels: Some(BTreeMap::from([
                        (
                            names::MANAGED_BY_LABEL.to_owned(),
                            names::MANAGED_BY_VALUE.to_owned(),
                        ),
                        (names::INSTANCE_LABEL.to_owned(), self.id.name().to_owned()),
                    ])),
                    match_expressions: None,
                }),
                policy_types: Some(vec!["Ingress".to_owned()]),
                ingress: Some(ingress),
                ..net::NetworkPolicySpec::default()
            }),
        })
    }

    /// The objects of the run pods of the service (slice D15a), as the coder's chart makes them
    /// (`run-pods-quota.yaml`, `run-pods-networkpolicy.yaml`, `run-pods-rbac.yaml`, `run-pods-admission.yaml`).
    fn run_pods(&self, r: &RunPods) -> Result<RunPodObjects, Error> {
        let name = names::run_pods(self.id);
        // The guard's parameters, read by the admission policy of the chart with `params.data.<key>`. A value that
        // is a list is one item per line.
        let ns = self.id.scope();
        let data = BTreeMap::from([
            (
                "serviceAccount".to_owned(),
                format!("system:serviceaccount:{ns}:{}", r.service_account),
            ),
            ("priorityClass".to_owned(), r.priority_class.clone()),
            ("managedBy".to_owned(), r.pods.managed_by.clone()),
            ("runLabel".to_owned(), r.pods.run_label.clone()),
            ("images".to_owned(), r.guard.images.join("\n")),
            ("claim".to_owned(), r.guard.claim.clone()),
            // Every claim a run pod may mount, one per line, the work volume's first: with the package cache (K1) a second.
            (
                "claims".to_owned(),
                std::iter::once(r.guard.claim.as_str())
                    .chain(r.guard.cache_claim.as_deref())
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
        ]);
        // K14a (AD-052): the RuntimeClass the policy requires, only when the deployment names one. The policy falls back to
        // the chart's value while an operator that predates it has not written this key.
        let mut data = data;
        if let Some(class) = &r.runtime_class_name {
            data.insert("runtimeClassName".to_owned(), class.clone());
        }
        // ANR-660 (AD-066): the node types the policy pins a run pod to, only when the deployment admits some, so the policy's rule
        // is silent (and every parameter object is what it was) otherwise. One admitted value per line, as the other lists.
        if let Some(node_type) = &r.node_type {
            data.insert("nodeTypeKey".to_owned(), node_type.label_key.clone());
            data.insert("nodeTypeAdmitted".to_owned(), node_type.admitted.join("\n"));
        }
        let mut labels = service_labels(self.id);
        labels.insert(RUN_PODS_POLICY_LABEL.to_owned(), "true".to_owned());
        let policy_params = core::ConfigMap {
            metadata: self.meta(&names::run_pods_policy_params(self.id), labels, true, false),
            data: Some(data),
            ..core::ConfigMap::default()
        };

        let service_account = core::ServiceAccount {
            metadata: self.meta(&r.service_account, service_labels(self.id), true, false),
            // The token is mounted in the pods of the workers alone, which ask for it.
            automount_service_account_token: Some(false),
            ..core::ServiceAccount::default()
        };

        let quota = core::ResourceQuota {
            metadata: self.meta(&name, service_labels(self.id), true, false),
            spec: Some(core::ResourceQuotaSpec {
                hard: Some(BTreeMap::from([
                    (
                        "limits.memory".to_owned(),
                        Quantity(r.quota.limits_memory.clone()),
                    ),
                    ("pods".to_owned(), Quantity(r.quota.pods.to_string())),
                ])),
                // A quota cannot select pods by label, but it can by priority class.
                scope_selector: Some(core::ScopeSelector {
                    match_expressions: Some(vec![core::ScopedResourceSelectorRequirement {
                        scope_name: "PriorityClass".to_owned(),
                        operator: "In".to_owned(),
                        values: Some(vec![r.priority_class.clone()]),
                    }]),
                }),
                scopes: None,
            }),
            ..core::ResourceQuota::default()
        };

        let n = &r.network;
        // The pods the coder labelled, of this service.
        let run_pods_selector = LabelSelector {
            match_labels: Some(BTreeMap::from([
                (
                    names::MANAGED_BY_LABEL.to_owned(),
                    r.pods.managed_by.clone(),
                ),
                (names::INSTANCE_LABEL.to_owned(), self.id.name().to_owned()),
            ])),
            match_expressions: Some(vec![
                k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelectorRequirement {
                    key: r.pods.run_label.clone(),
                    operator: "Exists".to_owned(),
                    values: None,
                },
            ]),
        };
        let dns_rule = || net::NetworkPolicyEgressRule {
            to: Some(vec![peer(&n.dns)]),
            ports: Some(vec![
                egress_port(Protocol::Udp, Some(53), None),
                egress_port(Protocol::Tcp, Some(53), None),
            ]),
        };
        // Deny by default (adam-rs ADR 0042): DNS, the egress proxy's pods on its port, and what the deployment adds.
        // There is no rule for the internet.
        let mut egress = vec![
            dns_rule(),
            net::NetworkPolicyEgressRule {
                to: Some(vec![net::NetworkPolicyPeer {
                    pod_selector: Some(LabelSelector {
                        match_labels: Some(names::egress_selector_labels(self.id)),
                        match_expressions: None,
                    }),
                    ..net::NetworkPolicyPeer::default()
                }]),
                ports: Some(vec![egress_port(Protocol::Tcp, Some(n.proxy.port), None)]),
            },
        ];
        egress.extend(
            n.extra_egress
                .iter()
                .map(|rule| net::NetworkPolicyEgressRule {
                    to: (!rule.to.is_empty()).then(|| rule.to.iter().map(peer).collect()),
                    ports: (!rule.ports.is_empty()).then(|| {
                        rule.ports
                            .iter()
                            .map(|p| egress_port(p.protocol, p.port, p.end_port))
                            .collect()
                    }),
                }),
        );
        let network_policy = net::NetworkPolicy {
            metadata: self.meta(&name, service_labels(self.id), true, false),
            spec: Some(net::NetworkPolicySpec {
                pod_selector: Some(run_pods_selector.clone()),
                policy_types: Some(vec!["Ingress".to_owned(), "Egress".to_owned()]),
                // Nothing connects to a run pod: the coder `exec`s in it through the API server.
                ingress: Some(Vec::new()),
                egress: Some(egress),
            }),
        };
        let egress_proxy = self.egress_proxy(r, &run_pods_selector, dns_rule())?;

        let role_binding = rbac::RoleBinding {
            metadata: self.meta(&name, service_labels(self.id), true, false),
            role_ref: rbac::RoleRef {
                api_group: "rbac.authorization.k8s.io".to_owned(),
                kind: "Role".to_owned(),
                name: r.role.clone(),
            },
            subjects: Some(vec![rbac::Subject {
                kind: "ServiceAccount".to_owned(),
                name: r.service_account.clone(),
                namespace: Some(ns.to_owned()),
                api_group: None,
            }]),
        };

        Ok(RunPodObjects {
            policy_params,
            service_account,
            quota,
            network_policy,
            egress_proxy,
            role_binding,
        })
    }

    /// The egress proxy of the run pods (slice D15c), as the coder chart's `run-pods-egress-proxy.yaml`,
    /// `run-pods-egress-allow.yaml` and `run-pods-egress-networkpolicy.yaml` make it. `run_pods` selects the pods it
    /// serves (its only ingress) and `dns` is the rule that lets it resolve names.
    fn egress_proxy(
        &self,
        r: &RunPods,
        run_pods: &LabelSelector,
        dns: net::NetworkPolicyEgressRule,
    ) -> Result<EgressProxyObjects, Error> {
        let p = &r.network.proxy;
        let name = names::egress_proxy(self.id);
        let labels = names::egress_labels(self.id);
        let selector_labels = names::egress_selector_labels(self.id);
        let selector = LabelSelector {
            match_labels: Some(selector_labels.clone()),
            match_expressions: None,
        };
        let allow_list = self.config_map_labelled(&p.allow, labels.clone())?;
        let allow_text: String = p.allow.files.values().cloned().collect();

        let service_account = core::ServiceAccount {
            metadata: self.meta(&name, labels.clone(), true, false),
            automount_service_account_token: Some(false),
            ..core::ServiceAccount::default()
        };

        let port = IntOrString::String(EGRESS_PORT_NAME.to_owned());
        let http = |path: &str| core::HTTPGetAction {
            path: Some(path.to_owned()),
            port: port.clone(),
            ..core::HTTPGetAction::default()
        };
        let container = container(&Container {
            name: EGRESS_CONTAINER.to_owned(),
            image: p.image.clone(),
            command: p.command.clone(),
            args: Vec::new(),
            env: p.env.clone(),
            port: None,
            mounts: Vec::new(),
            probes: aap_ports::Probes::default(),
            resources: p.resources.clone(),
            read_only_root_filesystem: false,
            activity_port: None,
        })?;
        let container = core::Container {
            image_pull_policy: Some("IfNotPresent".to_owned()),
            ports: Some(vec![core::ContainerPort {
                name: Some(EGRESS_PORT_NAME.to_owned()),
                container_port: i32::from(p.port),
                protocol: Some("TCP".to_owned()),
                ..core::ContainerPort::default()
            }]),
            security_context: Some(core::SecurityContext {
                allow_privilege_escalation: Some(false),
                read_only_root_filesystem: Some(true),
                capabilities: Some(core::Capabilities {
                    add: None,
                    drop: Some(vec!["ALL".to_owned()]),
                }),
                ..core::SecurityContext::default()
            }),
            lifecycle: Some(core::Lifecycle {
                pre_stop: Some(core::LifecycleHandler {
                    exec: Some(core::ExecAction {
                        command: Some(vec!["sleep".to_owned(), EGRESS_PRESTOP_SLEEP.to_owned()]),
                    }),
                    ..core::LifecycleHandler::default()
                }),
                ..core::Lifecycle::default()
            }),
            readiness_probe: Some(core::Probe {
                http_get: Some(http(&p.health_path)),
                period_seconds: Some(5),
                timeout_seconds: Some(3),
                ..core::Probe::default()
            }),
            liveness_probe: Some(core::Probe {
                http_get: Some(http(&p.health_path)),
                period_seconds: Some(15),
                timeout_seconds: Some(3),
                failure_threshold: Some(4),
                ..core::Probe::default()
            }),
            volume_mounts: Some(vec![core::VolumeMount {
                name: EGRESS_ALLOW_VOLUME.to_owned(),
                mount_path: p.allow_dir.clone(),
                read_only: Some(true),
                ..core::VolumeMount::default()
            }]),
            ..container
        };
        let replicas = if self.spec.suspend {
            0
        } else {
            int32("egress proxy replicas", p.replicas)?
        };
        let (node_selector, tolerations, affinity) = placed(p.placement.as_ref(), &name)?;
        let deployment = Deployment {
            metadata: self.meta(&name, labels.clone(), true, false),
            spec: Some(DeploymentSpec {
                replicas: Some(replicas),
                strategy: Some(k8s_openapi::api::apps::v1::DeploymentStrategy {
                    type_: Some("RollingUpdate".to_owned()),
                    rolling_update: Some(k8s_openapi::api::apps::v1::RollingUpdateDeployment {
                        max_surge: Some(IntOrString::Int(1)),
                        max_unavailable: Some(IntOrString::Int(0)),
                    }),
                }),
                selector: selector.clone(),
                template: core::PodTemplateSpec {
                    metadata: Some(ObjectMeta {
                        // No `managed-by`: the service's own policy and its pod listing select by it.
                        labels: Some(selector_labels.clone()),
                        annotations: Some(BTreeMap::from([(
                            EGRESS_ALLOW_ANNOTATION.to_owned(),
                            sha256_hex(allow_text.as_bytes()),
                        )])),
                        ..ObjectMeta::default()
                    }),
                    spec: Some(core::PodSpec {
                        service_account_name: Some(name.clone()),
                        automount_service_account_token: Some(false),
                        enable_service_links: Some(false),
                        termination_grace_period_seconds: Some(EGRESS_GRACE_SECS),
                        security_context: Some(core::PodSecurityContext {
                            run_as_non_root: Some(true),
                            run_as_user: Some(p.run_as),
                            run_as_group: Some(p.run_as),
                            seccomp_profile: Some(core::SeccompProfile {
                                type_: "RuntimeDefault".to_owned(),
                                localhost_profile: None,
                            }),
                            ..core::PodSecurityContext::default()
                        }),
                        containers: vec![container],
                        volumes: Some(vec![core::Volume {
                            name: EGRESS_ALLOW_VOLUME.to_owned(),
                            config_map: Some(core::ConfigMapVolumeSource {
                                name: p.allow.name.clone(),
                                ..core::ConfigMapVolumeSource::default()
                            }),
                            ..core::Volume::default()
                        }]),
                        node_selector,
                        tolerations,
                        affinity,
                        ..core::PodSpec::default()
                    }),
                },
                ..DeploymentSpec::default()
            }),
            ..Deployment::default()
        };

        // ClusterIP only: nothing outside the cluster connects to it, and the proxy's policy admits the run pods alone.
        let service = core::Service {
            metadata: self.meta(&name, labels.clone(), true, false),
            spec: Some(core::ServiceSpec {
                type_: Some("ClusterIP".to_owned()),
                selector: Some(selector_labels),
                ports: Some(vec![core::ServicePort {
                    name: Some(EGRESS_PORT_NAME.to_owned()),
                    port: i32::from(p.port),
                    target_port: Some(port),
                    protocol: Some("TCP".to_owned()),
                    ..core::ServicePort::default()
                }]),
                ..core::ServiceSpec::default()
            }),
            ..core::Service::default()
        };

        // Not for one replica: a budget of 1 of 1 would block every drain.
        let disruption_budget = (p.replicas > 1).then(|| PodDisruptionBudget {
            metadata: self.meta(&name, labels.clone(), true, false),
            spec: Some(PodDisruptionBudgetSpec {
                min_available: Some(IntOrString::Int(1)),
                selector: Some(selector.clone()),
                ..PodDisruptionBudgetSpec::default()
            }),
            ..PodDisruptionBudget::default()
        });

        // Ingress from the run pods alone, on its port; egress to DNS and to the internet on its ports, except the ranges
        // it never reaches, so that even a bug of the proxy cannot open a connection to the cluster. IPv4 only: no rule
        // names an IPv6 range, so IPv6 egress is denied.
        let network_policy = net::NetworkPolicy {
            metadata: self.meta(&name, labels, true, false),
            spec: Some(net::NetworkPolicySpec {
                pod_selector: Some(selector),
                policy_types: Some(vec!["Ingress".to_owned(), "Egress".to_owned()]),
                ingress: Some(vec![net::NetworkPolicyIngressRule {
                    from: Some(vec![net::NetworkPolicyPeer {
                        pod_selector: Some(run_pods.clone()),
                        ..net::NetworkPolicyPeer::default()
                    }]),
                    ports: Some(vec![egress_port(Protocol::Tcp, Some(p.port), None)]),
                }]),
                egress: Some(vec![
                    dns,
                    net::NetworkPolicyEgressRule {
                        to: Some(vec![net::NetworkPolicyPeer {
                            ip_block: Some(net::IPBlock {
                                cidr: "0.0.0.0/0".to_owned(),
                                except: (!p.deny_cidrs.is_empty()).then(|| p.deny_cidrs.clone()),
                            }),
                            ..net::NetworkPolicyPeer::default()
                        }]),
                        ports: Some(
                            p.egress_ports
                                .iter()
                                .map(|port| egress_port(Protocol::Tcp, Some(*port), None))
                                .collect(),
                        ),
                    },
                ]),
            }),
        };

        Ok(EgressProxyObjects {
            allow_list,
            service_account,
            deployment,
            service,
            disruption_budget,
            network_policy,
        })
    }

    fn disruption_budget(&self, w: &Workload, min: u32) -> Result<PodDisruptionBudget, Error> {
        Ok(PodDisruptionBudget {
            metadata: self.meta(&w.name, service_labels(self.id), true, false),
            spec: Some(PodDisruptionBudgetSpec {
                min_available: Some(IntOrString::Int(int32("minAvailable", min)?)),
                selector: Some(LabelSelector {
                    match_labels: Some(names::selector_labels(&w.name, self.id)),
                    match_expressions: None,
                }),
                ..PodDisruptionBudgetSpec::default()
            }),
            ..PodDisruptionBudget::default()
        })
    }

    /// The workload's object, and the shared claims its volumes need.
    fn workload(
        &self,
        w: &Workload,
    ) -> Result<(WorkloadObject, Vec<core::PersistentVolumeClaim>), Error> {
        let selector = LabelSelector {
            match_labels: Some(names::selector_labels(&w.name, self.id)),
            match_expressions: None,
        };
        let labels = names::workload_labels(&w.name, w.role, self.id);
        let replicas = if self.spec.suspend {
            0
        } else {
            int32("replicas", w.replicas)?
        };

        let mut volumes = Vec::new();
        let mut templates = Vec::new();
        let mut shared = Vec::new();
        for v in &w.volumes {
            match &v.source {
                VolumeSource::Persistent(p) => match p.sharing {
                    Sharing::PerReplica => {
                        if !w.stable_identity {
                            return Err(invalid(format!(
                                "workload {}: the volume {} is per replica, which needs pods with a stable identity",
                                w.name, v.name
                            )));
                        }
                        templates.push(self.claim_template(v, p));
                    }
                    Sharing::Shared => {
                        let claim = self.shared_claim(v, p);
                        volumes.push(core::Volume {
                            name: v.name.clone(),
                            persistent_volume_claim: Some(
                                core::PersistentVolumeClaimVolumeSource {
                                    claim_name: claim.metadata.name.clone().unwrap_or_default(),
                                    read_only: None,
                                },
                            ),
                            ..core::Volume::default()
                        });
                        shared.push(claim);
                    }
                },
                _ => volumes.push(self.volume(w, v)?),
            }
        }

        let (node_selector, tolerations, affinity) = placed(w.placement.as_ref(), &w.name)?;
        let pod = core::PodTemplateSpec {
            metadata: Some(ObjectMeta {
                labels: Some(labels.clone()),
                annotations: {
                    let mut annotations = BTreeMap::new();
                    if !self.spec.digest.is_empty() {
                        annotations.insert(DIGEST_ANNOTATION.to_owned(), self.spec.digest.clone());
                    }
                    // AD-087: the size weight of the agent container, rounded up to the grid; absent above 8 or without requests.
                    if let Some(weight) =
                        aap_domain::SizeWeight::rounded_up(&w.container.resources.requests)
                    {
                        annotations
                            .insert(names::SIZE_WEIGHT_ANNOTATION.to_owned(), weight.to_string());
                    }
                    (!annotations.is_empty()).then_some(annotations)
                },
                ..ObjectMeta::default()
            }),
            spec: Some(core::PodSpec {
                // No pod automounts a token: that would put it in every container, the sidecars' too. The account of a
                // worker that makes run pods has its token as a volume (`VolumeSource::AccountToken`) that the agent
                // container alone mounts.
                automount_service_account_token: Some(false),
                service_account_name: w.service_account.clone(),
                // K14a (AD-052): the deployment's RuntimeClass, for every harness. None: no field, and the pod is what it was.
                runtime_class_name: w.runtime_class_name.clone(),
                termination_grace_period_seconds: w.termination_grace_secs.map(i64::from),
                security_context: Some(pod_security(&w.security)),
                init_containers: (!w.sidecars.is_empty())
                    .then(|| {
                        w.sidecars
                            .iter()
                            .map(|c| {
                                let mut k = container(c)?;
                                // A native sidecar: starts before the agent, is probed before the
                                // agent starts, restarts on its own and stops after it.
                                k.restart_policy = Some("Always".to_owned());
                                Ok::<_, Error>(k)
                            })
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .transpose()?,
                containers: vec![container(&w.container)?],
                volumes: (!volumes.is_empty()).then_some(volumes),
                node_selector,
                tolerations,
                affinity,
                // Hard: a pod that cannot go on another node waits, rather than two pods sharing the node that fails.
                topology_spread_constraints: spread_across_nodes(w).then(|| {
                    vec![core::TopologySpreadConstraint {
                        max_skew: 1,
                        topology_key: "kubernetes.io/hostname".to_owned(),
                        when_unsatisfiable: "DoNotSchedule".to_owned(),
                        label_selector: Some(selector.clone()),
                        ..core::TopologySpreadConstraint::default()
                    }]
                }),
                ..core::PodSpec::default()
            }),
        };

        let meta = self.meta(&w.name, labels, true, true);
        let object = if w.stable_identity {
            WorkloadObject::StatefulSet(Box::new(StatefulSet {
                metadata: meta,
                spec: Some(StatefulSetSpec {
                    replicas: Some(replicas),
                    service_name: Some(self.id.name().to_owned()),
                    pod_management_policy: Some("OrderedReady".to_owned()),
                    update_strategy: Some(StatefulSetUpdateStrategy {
                        type_: Some("RollingUpdate".to_owned()),
                        rolling_update: None,
                    }),
                    // Claims are data: they get no owner reference, so deleting the set or scaling
                    // it down never takes them (the deletion policy decides, in `delete`).
                    persistent_volume_claim_retention_policy: Some(
                        StatefulSetPersistentVolumeClaimRetentionPolicy {
                            when_deleted: Some("Retain".to_owned()),
                            when_scaled: Some("Retain".to_owned()),
                        },
                    ),
                    selector,
                    template: pod,
                    volume_claim_templates: (!templates.is_empty()).then_some(templates),
                    ..StatefulSetSpec::default()
                }),
                ..StatefulSet::default()
            }))
        } else {
            WorkloadObject::Deployment(Box::new(Deployment {
                metadata: meta,
                spec: Some(DeploymentSpec {
                    replicas: Some(replicas),
                    selector,
                    template: pod,
                    ..DeploymentSpec::default()
                }),
                ..Deployment::default()
            }))
        };
        Ok((object, shared))
    }

    /// The claim a StatefulSet makes for each replica. Its metadata is fixed once the set exists
    /// (the API server refuses a change of a template), so it holds nothing that moves: no digest, no
    /// deletion policy.
    fn claim_template(&self, v: &VolumeSpec, p: &PersistentVolume) -> core::PersistentVolumeClaim {
        let mut labels = service_labels(self.id);
        labels.insert(VOLUME_LABEL.to_owned(), v.name.clone());
        core::PersistentVolumeClaim {
            metadata: ObjectMeta {
                name: Some(v.name.clone()),
                labels: Some(labels),
                ..ObjectMeta::default()
            },
            spec: Some(claim_spec(p, "ReadWriteOnce")),
            ..core::PersistentVolumeClaim::default()
        }
    }

    /// The one claim every replica mounts: ReadWriteMany, named `<service>-<volume>`.
    fn shared_claim(&self, v: &VolumeSpec, p: &PersistentVolume) -> core::PersistentVolumeClaim {
        let mut labels = service_labels(self.id);
        labels.insert(VOLUME_LABEL.to_owned(), v.name.clone());
        core::PersistentVolumeClaim {
            metadata: self.meta(&names::shared_claim(self.id, &v.name), labels, false, true),
            spec: Some(claim_spec(p, "ReadWriteMany")),
            ..core::PersistentVolumeClaim::default()
        }
    }

    /// A volume that is not persistent.
    fn volume(&self, w: &Workload, v: &VolumeSpec) -> Result<core::Volume, Error> {
        let mut volume = core::Volume {
            name: v.name.clone(),
            ..core::Volume::default()
        };
        match &v.source {
            VolumeSource::Persistent(_) => {}
            VolumeSource::Files { file_set, mode } => {
                let set = self
                    .spec
                    .file_sets
                    .iter()
                    .find(|f| &f.name == file_set)
                    .ok_or_else(|| {
                        invalid(format!(
                            "workload {}: volume {} names the file set {file_set}, which the spec lacks",
                            w.name, v.name
                        ))
                    })?;
                let mut items = Vec::new();
                for path in set.files.keys() {
                    let key = names::config_map_key(path).ok_or_else(|| {
                        invalid(format!("file set {file_set}: {path} is too long"))
                    })?;
                    items.push(core::KeyToPath {
                        key,
                        path: path.clone(),
                        mode: None,
                    });
                }
                volume.config_map = Some(core::ConfigMapVolumeSource {
                    name: file_set.clone(),
                    default_mode: Some(file_mode(*mode)?),
                    items: Some(items),
                    optional: None,
                });
            }
            VolumeSource::ExternalFiles { name, mode } => {
                volume.config_map = Some(core::ConfigMapVolumeSource {
                    name: name.clone(),
                    default_mode: Some(file_mode(*mode)?),
                    items: None,
                    optional: None,
                });
            }
            VolumeSource::ExternalFile {
                name,
                key,
                file,
                mode,
            } => {
                // One key of the user's ConfigMap as one file, read-only by the mount.
                volume.config_map = Some(core::ConfigMapVolumeSource {
                    name: name.clone(),
                    default_mode: Some(file_mode(*mode)?),
                    items: Some(vec![core::KeyToPath {
                        key: key.clone(),
                        path: file.clone(),
                        mode: None,
                    }]),
                    optional: None,
                });
            }
            VolumeSource::ExistingClaim { name } => {
                // The user's claim, mounted as it is: no owner reference, so deleting the service
                // never deletes it.
                volume.persistent_volume_claim = Some(core::PersistentVolumeClaimVolumeSource {
                    claim_name: name.clone(),
                    read_only: None,
                });
            }
            VolumeSource::Scratch(scratch) => {
                volume.empty_dir = Some(core::EmptyDirVolumeSource {
                    medium: scratch.in_memory.then(|| "Memory".to_owned()),
                    size_limit: scratch.size_limit.clone().map(Quantity),
                });
            }
            VolumeSource::AccountToken => {
                // What the kubelet's own `kube-api-access-*` volume holds, which is what an in-cluster client reads: the
                // token (a short-lived one the kubelet renews), the cluster's certificate authority and the namespace.
                volume.projected = Some(core::ProjectedVolumeSource {
                    default_mode: Some(ACCOUNT_VOLUME_MODE),
                    sources: Some(vec![
                        core::VolumeProjection {
                            service_account_token: Some(core::ServiceAccountTokenProjection {
                                expiration_seconds: Some(ACCOUNT_TOKEN_EXPIRATION_SECS),
                                path: "token".to_owned(),
                                audience: None,
                            }),
                            ..core::VolumeProjection::default()
                        },
                        core::VolumeProjection {
                            config_map: Some(core::ConfigMapProjection {
                                name: ROOT_CA_CONFIG_MAP.to_owned(),
                                items: Some(vec![core::KeyToPath {
                                    key: "ca.crt".to_owned(),
                                    path: "ca.crt".to_owned(),
                                    mode: None,
                                }]),
                                optional: None,
                            }),
                            ..core::VolumeProjection::default()
                        },
                        core::VolumeProjection {
                            downward_api: Some(core::DownwardAPIProjection {
                                items: Some(vec![core::DownwardAPIVolumeFile {
                                    path: "namespace".to_owned(),
                                    field_ref: Some(core::ObjectFieldSelector {
                                        api_version: Some("v1".to_owned()),
                                        field_path: "metadata.namespace".to_owned(),
                                    }),
                                    mode: None,
                                    resource_field_ref: None,
                                }]),
                            }),
                            ..core::VolumeProjection::default()
                        },
                    ]),
                });
            }
            VolumeSource::AudienceToken(t) => {
                // The token a run's signer presents to the broker (AD-063), and nothing else: no certificate authority,
                // no namespace, because the signer asks one service, not the API server. `check` held the audience and
                // the lifetime inside the bounds Kubernetes accepts.
                volume.projected = Some(core::ProjectedVolumeSource {
                    default_mode: Some(AUDIENCE_VOLUME_MODE),
                    sources: Some(vec![core::VolumeProjection {
                        service_account_token: Some(core::ServiceAccountTokenProjection {
                            expiration_seconds: Some(i64::from(t.expiration_secs)),
                            path: AUDIENCE_TOKEN_FILE.to_owned(),
                            audience: Some(t.audience.clone()),
                        }),
                        ..core::VolumeProjection::default()
                    }]),
                });
            }
            VolumeSource::SecretFile { secret, file, mode } => {
                // One key as one file: a private key is a file and never a variable.
                volume.secret = Some(core::SecretVolumeSource {
                    secret_name: Some(secret.name.clone()),
                    default_mode: Some(file_mode(*mode)?),
                    items: Some(vec![core::KeyToPath {
                        key: secret.key.clone(),
                        path: file.clone(),
                        mode: None,
                    }]),
                    optional: None,
                });
            }
        }
        Ok(volume)
    }
}

fn file_mode(mode: u32) -> Result<i32, Error> {
    if mode > 0o777 {
        return Err(invalid(format!(
            "the file mode {mode:o} is not a permission"
        )));
    }
    int32("file mode", mode)
}

pub(crate) const fn policy_name(policy: DeletionPolicy) -> &'static str {
    match policy {
        DeletionPolicy::Retain => "Retain",
        DeletionPolicy::Delete => "Delete",
    }
}

/// What a `deletion-policy` annotation says. Anything else is `Retain`: data stays unless the
/// policy clearly says otherwise.
pub fn parse_policy(annotation: Option<&str>) -> DeletionPolicy {
    match annotation {
        Some("Delete") => DeletionPolicy::Delete,
        _ => DeletionPolicy::Retain,
    }
}

fn claim_spec(p: &PersistentVolume, access: &str) -> core::PersistentVolumeClaimSpec {
    core::PersistentVolumeClaimSpec {
        access_modes: Some(vec![access.to_owned()]),
        storage_class_name: p.storage_class.clone(),
        resources: Some(core::VolumeResourceRequirements {
            requests: Some(BTreeMap::from([(
                "storage".to_owned(),
                Quantity(p.size.clone()),
            )])),
            limits: None,
        }),
        ..core::PersistentVolumeClaimSpec::default()
    }
}

/// The pod's security context: the ids of the spec and the fixed hardening.
fn pod_security(s: &Security) -> core::PodSecurityContext {
    core::PodSecurityContext {
        run_as_non_root: Some(true),
        run_as_user: Some(s.run_as_user),
        run_as_group: Some(s.run_as_group),
        fs_group: Some(s.fs_group),
        fs_group_change_policy: s.fs_group_change_policy.map(|p| {
            match p {
                FsGroupChangePolicy::OnRootMismatch => "OnRootMismatch",
                FsGroupChangePolicy::Always => "Always",
            }
            .to_owned()
        }),
        seccomp_profile: Some(core::SeccompProfile {
            type_: "RuntimeDefault".to_owned(),
            localhost_profile: None,
        }),
        ..core::PodSecurityContext::default()
    }
}

fn container(c: &Container) -> Result<core::Container, Error> {
    let env = c
        .env
        .iter()
        .map(|e| core::EnvVar {
            name: e.name.clone(),
            value: match &e.value {
                EnvValue::Literal(v) => Some(v.clone()),
                EnvValue::Secret(_) | EnvValue::PodName | EnvValue::PodNamespace => None,
            },
            value_from: match &e.value {
                EnvValue::Literal(_) => None,
                EnvValue::Secret(s) => Some(core::EnvVarSource {
                    secret_key_ref: Some(core::SecretKeySelector {
                        name: s.name.clone(),
                        key: s.key.clone(),
                        optional: None,
                    }),
                    ..core::EnvVarSource::default()
                }),
                EnvValue::PodName => Some(core::EnvVarSource {
                    field_ref: Some(core::ObjectFieldSelector {
                        field_path: "metadata.name".to_owned(),
                        api_version: None,
                    }),
                    ..core::EnvVarSource::default()
                }),
                EnvValue::PodNamespace => Some(core::EnvVarSource {
                    field_ref: Some(core::ObjectFieldSelector {
                        field_path: "metadata.namespace".to_owned(),
                        api_version: None,
                    }),
                    ..core::EnvVarSource::default()
                }),
            },
        })
        .collect::<Vec<_>>();

    let probe = |p: &Option<Probe>| -> Result<Option<core::Probe>, Error> {
        p.as_ref().map(|p| self::probe(c, p)).transpose()
    };
    let resources = resources(&c.resources);
    Ok(core::Container {
        name: c.name.clone(),
        image: Some(c.image.clone()),
        command: (!c.command.is_empty()).then(|| c.command.clone()),
        args: (!c.args.is_empty()).then(|| c.args.clone()),
        env: (!env.is_empty()).then_some(env),
        ports: {
            let ports: Vec<core::ContainerPort> = c
                .port
                .map(|p| (PORT_NAME, p))
                .into_iter()
                .chain(c.activity_port.map(|p| (ACTIVITY_PORT_NAME, p)))
                .map(|(name, p)| core::ContainerPort {
                    name: Some(name.to_owned()),
                    container_port: i32::from(p),
                    protocol: Some("TCP".to_owned()),
                    ..core::ContainerPort::default()
                })
                .collect();
            (!ports.is_empty()).then_some(ports)
        },
        volume_mounts: (!c.mounts.is_empty()).then(|| {
            c.mounts
                .iter()
                .map(|m| core::VolumeMount {
                    name: m.volume.clone(),
                    mount_path: m.path.clone(),
                    read_only: m.read_only.then_some(true),
                    sub_path: m.sub_path.clone(),
                    ..core::VolumeMount::default()
                })
                .collect()
        }),
        startup_probe: probe(&c.probes.startup)?,
        liveness_probe: probe(&c.probes.liveness)?,
        readiness_probe: probe(&c.probes.readiness)?,
        resources,
        // Every container drops every capability and refuses privilege escalation; one that asks for it also has a
        // read-only root file system.
        security_context: Some(core::SecurityContext {
            allow_privilege_escalation: Some(false),
            read_only_root_filesystem: c.read_only_root_filesystem.then_some(true),
            capabilities: Some(core::Capabilities {
                add: None,
                drop: Some(vec!["ALL".to_owned()]),
            }),
            ..core::SecurityContext::default()
        }),
        ..core::Container::default()
    })
}

fn resources(r: &Resources) -> Option<core::ResourceRequirements> {
    let (requests, limits) = (quantities(&r.requests), quantities(&r.limits));
    (requests.is_some() || limits.is_some()).then(|| core::ResourceRequirements {
        requests,
        limits,
        ..core::ResourceRequirements::default()
    })
}

fn probe(c: &Container, p: &Probe) -> Result<core::Probe, Error> {
    let mut probe = core::Probe {
        period_seconds: Some(int32("probe period", p.period_secs)?),
        timeout_seconds: p
            .timeout_secs
            .map(|n| int32("probe timeout", n))
            .transpose()?,
        failure_threshold: p
            .failure_threshold
            .map(|n| int32("probe failure threshold", n))
            .transpose()?,
        ..core::Probe::default()
    };
    match &p.action {
        ProbeAction::Http { path } => {
            if c.port.is_none() {
                return Err(invalid(format!(
                    "container {}: an HTTP probe needs the container to serve a port",
                    c.name
                )));
            }
            probe.http_get = Some(core::HTTPGetAction {
                path: Some(path.clone()),
                port: IntOrString::String(PORT_NAME.to_owned()),
                ..core::HTTPGetAction::default()
            });
        }
        ProbeAction::Exec { command } => {
            probe.exec = Some(core::ExecAction {
                command: Some(command.clone()),
            });
        }
    }
    Ok(probe)
}

fn selector(s: &aap_ports::Selector) -> LabelSelector {
    use aap_ports::SelectorOperator as Op;
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelectorRequirement;
    LabelSelector {
        match_labels: (!s.match_labels.is_empty()).then(|| s.match_labels.clone()),
        match_expressions: (!s.match_expressions.is_empty()).then(|| {
            s.match_expressions
                .iter()
                .map(|r| LabelSelectorRequirement {
                    key: r.key.clone(),
                    operator: match r.operator {
                        Op::In => "In",
                        Op::NotIn => "NotIn",
                        Op::Exists => "Exists",
                        Op::DoesNotExist => "DoesNotExist",
                    }
                    .to_owned(),
                    values: (!r.values.is_empty()).then(|| r.values.clone()),
                })
                .collect()
        }),
    }
}

fn peer(p: &aap_ports::Peer) -> net::NetworkPolicyPeer {
    net::NetworkPolicyPeer {
        namespace_selector: p.namespaces.as_ref().map(selector),
        pod_selector: p.pods.as_ref().map(selector),
        ip_block: p.cidr.as_ref().map(|b| net::IPBlock {
            cidr: b.cidr.clone(),
            except: (!b.except.is_empty()).then(|| b.except.clone()),
        }),
    }
}

fn egress_port(
    protocol: Protocol,
    port: Option<u16>,
    end_port: Option<u16>,
) -> net::NetworkPolicyPort {
    net::NetworkPolicyPort {
        protocol: Some(
            match protocol {
                Protocol::Tcp => "TCP",
                Protocol::Udp => "UDP",
                Protocol::Sctp => "SCTP",
            }
            .to_owned(),
        ),
        port: port.map(|p| IntOrString::Int(i32::from(p))),
        end_port: end_port.map(i32::from),
    }
}
