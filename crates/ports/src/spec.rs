//! The neutral description of a runtime: what a provider is asked to make. Nothing in it is a
//! Kubernetes type, and nothing in it can hold a secret's value (AD-020, AD-024).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{OwnerHandle, RuntimeError, SecretRef};

/// What happens to data when the service is deleted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DeletionPolicy {
    /// The compute goes; work volumes and an operator-owned database stay.
    #[default]
    Retain,
    /// The data goes too.
    Delete,
}

/// Which part of an adam process a workload runs: adam's `ROLE`. Closed on purpose: a new role
/// must fail to compile in every provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Role {
    /// The A2A server and the workers in one process (`ROLE` unset).
    All,
    /// The A2A server over a runtime that only starts, delivers to and cancels runs.
    ControlPlane,
    /// The workers.
    Worker,
}

impl Role {
    /// Whether this role steps runs (and so is the workload `replicas` of a status counts).
    pub const fn runs_workers(self) -> bool {
        matches!(self, Self::All | Self::Worker)
    }
}

/// Everything a provider needs to make one agent's runtime. It is the same on every `ensure` of
/// the same configuration, and it is what the [`digest`](Self::digest) is of.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeSpec {
    /// Whose runtime it is. Not part of the digest.
    pub owner: OwnerHandle,
    /// What a delete does to data. Not part of the digest.
    pub deletion: DeletionPolicy,
    /// `sha256:<hex>` of what the pods run (see the digest rules in `aap-domain`), which a provider
    /// writes on the pods (`agents.vymalo.com/config-digest`) so that a changed folder, file, image
    /// or variable is a rollout and nothing else is. Empty when the spec was not resolved.
    pub digest: String,
    /// Scale to zero. Not part of the digest: scale is applied, it does not roll pods.
    pub suspend: bool,
    /// The workloads: one for `combined`, two for `split` (the workers, then the front). The
    /// first is the one `replicas` of a [`RuntimeStatus`](crate::RuntimeStatus) counts.
    pub workloads: Vec<Workload>,
    /// Files a provider materialises by name (on Kubernetes: ConfigMaps).
    pub file_sets: Vec<FileSet>,
    /// How the agent is reached.
    pub network: Network,
    /// Run pods (slice D15): what the provider makes besides the workloads so that the workers can make
    /// pods of their own for the commands of a run, and what guards the pods they make. `None`: none, and
    /// the spec serialises exactly as it did before the field existed. Not part of the digest: it is
    /// *applied*, and what a pod reads of it is already in the workloads (`service_account`, the
    /// variables, the template's file set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_pods: Option<RunPods>,
}

impl RuntimeSpec {
    /// The replicas that step runs when everything runs: the sum over the workloads whose role
    /// [`runs_workers`](Role::runs_workers).
    pub fn worker_replicas(&self) -> u32 {
        self.workloads
            .iter()
            .filter(|w| w.role.runs_workers())
            .map(|w| w.replicas)
            .sum()
    }

    /// The invariants every provider relies on, so each rejects the same malformed spec the same
    /// way: at least one workload, unique names, every mount names a volume of its workload, every
    /// file volume names a file set of the spec, the network selects a workload, no empty names.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidSpec`] naming the first broken invariant.
    pub fn check(&self) -> Result<(), RuntimeError> {
        let bad = |what: String| Err(RuntimeError::InvalidSpec(what));
        if self.workloads.is_empty() {
            return bad("no workload".into());
        }
        let mut workloads = BTreeSet::new();
        for w in &self.workloads {
            if w.name.is_empty() {
                return bad("a workload has no name".into());
            }
            if !workloads.insert(w.name.as_str()) {
                return bad(format!("workload {} appears twice", w.name));
            }
            if w.container.image.is_empty() {
                return bad(format!("workload {}: the container has no image", w.name));
            }
            let mut volumes = BTreeSet::new();
            for v in &w.volumes {
                if v.name.is_empty() || !volumes.insert(v.name.as_str()) {
                    return bad(format!(
                        "workload {}: volume {:?} is empty or repeated",
                        w.name, v.name
                    ));
                }
                match &v.source {
                    VolumeSource::Files { file_set, .. } => {
                        if !self.file_sets.iter().any(|f| &f.name == file_set) {
                            return bad(format!(
                                "workload {}: volume {} names the file set {file_set}, which the spec lacks",
                                w.name, v.name
                            ));
                        }
                    }
                    VolumeSource::SecretFile { secret, file, .. } => {
                        if secret.name.is_empty() || secret.key.is_empty() || file.is_empty() {
                            return bad(format!(
                                "workload {}: volume {} has an empty secret reference",
                                w.name, v.name
                            ));
                        }
                    }
                    VolumeSource::Persistent(p) => {
                        if p.size.is_empty() {
                            return bad(format!(
                                "workload {}: volume {} has no size",
                                w.name, v.name
                            ));
                        }
                    }
                    VolumeSource::ExternalFiles { name, .. } => {
                        if name.is_empty() {
                            return bad(format!(
                                "workload {}: volume {} names no file set",
                                w.name, v.name
                            ));
                        }
                    }
                    VolumeSource::ExternalFile {
                        name, key, file, ..
                    } => {
                        if name.is_empty() || key.is_empty() || file.is_empty() {
                            return bad(format!(
                                "workload {}: volume {} has an empty file reference",
                                w.name, v.name
                            ));
                        }
                    }
                    VolumeSource::ExistingClaim { name } => {
                        if name.is_empty() {
                            return bad(format!(
                                "workload {}: volume {} names no claim",
                                w.name, v.name
                            ));
                        }
                    }
                    VolumeSource::Scratch(s) => {
                        if s.size_limit.as_deref().is_some_and(|l| l.trim().is_empty()) {
                            return bad(format!(
                                "workload {}: volume {} has an empty size limit",
                                w.name, v.name
                            ));
                        }
                    }
                    VolumeSource::AccountToken => {
                        if w.service_account.is_none() {
                            return bad(format!(
                                "workload {}: volume {} is the credentials of the workload's service account, and it runs as none",
                                w.name, v.name
                            ));
                        }
                    }
                    VolumeSource::AudienceToken(t) => {
                        if t.audience.trim().is_empty()
                            || t.audience.trim() != t.audience
                            || t.audience.len() > 256
                        {
                            return bad(format!(
                                "workload {}: volume {} names no audience, or one with white space at its ends or longer than 256 bytes",
                                w.name, v.name
                            ));
                        }
                        if !(AUDIENCE_TOKEN_MIN_SECS..=AUDIENCE_TOKEN_MAX_SECS)
                            .contains(&t.expiration_secs)
                        {
                            return bad(format!(
                                "workload {}: volume {} asks for a token of {} s, outside {AUDIENCE_TOKEN_MIN_SECS} to {AUDIENCE_TOKEN_MAX_SECS}",
                                w.name, v.name, t.expiration_secs
                            ));
                        }
                        if w.service_account.is_none() {
                            return bad(format!(
                                "workload {}: volume {} is a projected token of the workload's service account, and it runs as none",
                                w.name, v.name
                            ));
                        }
                    }
                }
            }
            // The account's token is for the agent container alone: a sidecar that holds it is a sidecar that can act as
            // the account (the git sandbox exists because one container must not).
            let token_volumes: BTreeSet<&str> = w
                .volumes
                .iter()
                .filter(|v| matches!(v.source, VolumeSource::AccountToken))
                .map(|v| v.name.as_str())
                .collect();
            for c in &w.sidecars {
                if let Some(m) = c
                    .mounts
                    .iter()
                    .find(|m| token_volumes.contains(m.volume.as_str()))
                {
                    return bad(format!(
                        "workload {}: the sidecar {} mounts {}, the credentials of the service account, which only the agent container may hold",
                        w.name, c.name, m.volume
                    ));
                }
            }
            // The audience token is the signer's alone (AD-063 decision 4): one container presents it to the broker, and
            // two containers holding it are two signers for one run. Which container that is, the spec does not say —
            // in-process the agent signs, with a sidecar the `run-signer` does.
            let audience_volumes: BTreeSet<&str> = w
                .volumes
                .iter()
                .filter(|v| matches!(v.source, VolumeSource::AudienceToken(_)))
                .map(|v| v.name.as_str())
                .collect();
            if !audience_volumes.is_empty() {
                let mounting: Vec<&str> = std::iter::once(&w.container)
                    .chain(&w.sidecars)
                    .filter(|c| {
                        c.mounts
                            .iter()
                            .any(|m| audience_volumes.contains(m.volume.as_str()))
                    })
                    .map(|c| c.name.as_str())
                    .collect();
                if mounting.is_empty() {
                    return bad(format!(
                        "workload {}: the audience token is mounted by no container, so nothing in it can sign",
                        w.name
                    ));
                }
                if mounting.len() > 1 {
                    return bad(format!(
                        "workload {}: the audience token is the signer's alone, and {} containers mount it: {}",
                        w.name,
                        mounting.len(),
                        mounting.join(", ")
                    ));
                }
            }
            for c in std::iter::once(&w.container).chain(&w.sidecars) {
                if c.name.is_empty() {
                    return bad(format!("workload {}: a container has no name", w.name));
                }
                for m in &c.mounts {
                    if !volumes.contains(m.volume.as_str()) {
                        return bad(format!(
                            "workload {}: container {} mounts {}, which is no volume of the workload",
                            w.name, c.name, m.volume
                        ));
                    }
                }
                let mut names = BTreeSet::new();
                for e in &c.env {
                    if e.name.is_empty() || !names.insert(e.name.as_str()) {
                        return bad(format!(
                            "workload {}: container {} sets the variable {:?} twice or with no name",
                            w.name, c.name, e.name
                        ));
                    }
                    if let EnvValue::Secret(s) = &e.value
                        && (s.name.is_empty() || s.key.is_empty())
                    {
                        return bad(format!(
                            "workload {}: container {}: {} has an empty secret reference",
                            w.name, c.name, e.name
                        ));
                    }
                }
            }
        }
        let mut sets = BTreeSet::new();
        for f in &self.file_sets {
            if f.name.is_empty() || !sets.insert(f.name.as_str()) {
                return bad(format!("file set {:?} is empty or repeated", f.name));
            }
        }
        if let Some(front) = &self.network.front
            && (front.is_empty()
                || front.len() > 63
                || !front
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                || !front.starts_with(|c: char| c.is_ascii_lowercase())
                || front.ends_with('-'))
        {
            return bad(format!(
                "the network's front {front:?} is not a Service name"
            ));
        }
        if !workloads.contains(self.network.selects.as_str()) {
            return bad(format!(
                "the network selects {:?}, which is no workload",
                self.network.selects
            ));
        }
        if self.network.port == 0 {
            return bad("the network port is 0".into());
        }
        self.check_activity()?;
        if self
            .network
            .card_path
            .as_deref()
            .is_some_and(|p| !p.starts_with('/'))
        {
            return bad("the network's card path is not a path".into());
        }
        if let Some(route) = &self.network.route_to
            && route.match_labels.is_empty()
            && route.match_expressions.is_empty()
        {
            return bad("the network's route_to names no pod".into());
        }
        if let Some(activator) = &self.network.activator
            && activator.match_labels.is_empty()
            && activator.match_expressions.is_empty()
        {
            return bad("the network's activator names no pod".into());
        }
        for w in &self.workloads {
            if w.runtime_class_name
                .as_deref()
                .is_some_and(|c| c.trim().is_empty())
            {
                return bad(format!("workload {}: the runtime class is empty", w.name));
            }
        }
        self.check_run_pods()
    }

    /// The invariants of the activity listener (ANR-1030a, ANR-1030b): the Service's port and the selected workload's container
    /// port are the same number, no other container has one (no sidecar, and no container of a workload the Service does not
    /// select, whatever its role), and the one peer that may reach it names something (a
    /// peer with no selector renders `from: [{}]`, which the API refuses, and an empty selector admits every pod).
    fn check_activity(&self) -> Result<(), RuntimeError> {
        let bad = |what: String| Err(RuntimeError::InvalidSpec(what));
        let Some(a) = &self.network.activity else {
            for w in &self.workloads {
                for c in std::iter::once(&w.container).chain(&w.sidecars) {
                    if c.activity_port.is_some() {
                        return bad(format!(
                            "workload {}: container {} has an activity port, and the network has no activity listener",
                            w.name, c.name
                        ));
                    }
                }
            }
            return Ok(());
        };
        if a.port == 0 {
            return bad("the activity port is 0".into());
        }
        if a.port == self.network.port {
            return bad("the activity port is the network port".into());
        }
        for w in &self.workloads {
            let selected = w.name == self.network.selects;
            // Only the selected workload's agent container listens: not a sidecar, whatever its port, and not a container of
            // any other workload, whatever its role (a workload the Service does not select would serve a listener that
            // nothing in the policy was written for).
            if let Some(c) = w.sidecars.iter().find(|c| c.activity_port.is_some()) {
                return bad(format!(
                    "workload {}: sidecar {} has an activity port; only the agent container listens",
                    w.name, c.name
                ));
            }
            if selected {
                if w.container.activity_port != Some(a.port) {
                    return bad(format!(
                        "workload {}: the selected workload's agent container does not listen on the activity port",
                        w.name
                    ));
                }
            } else if w.container.activity_port.is_some() {
                return bad(format!(
                    "workload {}: has an activity port, and the Service does not select it",
                    w.name
                ));
            }
        }
        let empty = |s: &Option<Selector>| {
            s.as_ref()
                .is_some_and(|s| s.match_labels.is_empty() && s.match_expressions.is_empty())
        };
        let f = &a.from;
        if f.namespaces.is_none() && f.pods.is_none() && f.cidr.is_none() {
            return bad("the activity peer names nothing".into());
        }
        if empty(&f.pods) || empty(&f.namespaces) {
            return bad("the activity peer has an empty selector, which admits every pod".into());
        }
        Ok(())
    }

    /// The invariants of [`run_pods`](Self::run_pods): a workload runs as the account only if the spec has
    /// run pods and names that account, at least one workload does when it has, and nothing the provider
    /// writes a name or a number from is empty or zero.
    fn check_run_pods(&self) -> Result<(), RuntimeError> {
        let bad = |what: String| Err(RuntimeError::InvalidSpec(what));
        let Some(rp) = &self.run_pods else {
            return match self.workloads.iter().find(|w| w.service_account.is_some()) {
                Some(w) => bad(format!(
                    "workload {} runs as an account, and the spec has no run pods",
                    w.name
                )),
                None => Ok(()),
            };
        };
        let empty = |name: &str, value: &str| -> Result<(), RuntimeError> {
            if value.trim().is_empty() {
                bad(format!("run pods: {name} is empty"))
            } else {
                Ok(())
            }
        };
        empty("the service account", &rp.service_account)?;
        empty("the role", &rp.role)?;
        empty("the priority class", &rp.priority_class)?;
        if let Some(class) = &rp.runtime_class_name {
            empty("the runtime class of the run pods", class)?;
        }
        if let Some(node_type) = &rp.node_type {
            empty("the node type label's key", &node_type.label_key)?;
            if node_type.admitted.is_empty()
                || node_type.admitted.iter().any(|v| v.trim().is_empty())
            {
                return bad("run pods: the admitted node types are empty".into());
            }
        }
        empty("the memory limit of the quota", &rp.quota.limits_memory)?;
        empty("the label that marks a pod managed", &rp.pods.managed_by)?;
        empty("the label that carries the run", &rp.pods.run_label)?;
        empty("the work claim", &rp.guard.claim)?;
        if let Some(cache) = &rp.guard.cache_claim {
            empty("the cache claim", cache)?;
        }
        if rp.quota.pods == 0 {
            return bad("run pods: the quota allows no pod".into());
        }
        let proxy = &rp.network.proxy;
        empty("the image of the egress proxy", &proxy.image)?;
        empty(
            "the allow-list directory of the egress proxy",
            &proxy.allow_dir,
        )?;
        empty(
            "the name of the egress proxy's allow-list",
            &proxy.allow.name,
        )?;
        if proxy.command.is_empty() {
            return bad("run pods: the egress proxy has no command".into());
        }
        if proxy.port == 0 {
            return bad("run pods: the egress proxy's port is 0".into());
        }
        if !proxy.health_path.starts_with('/') {
            return bad("run pods: the egress proxy's health path is not a path".into());
        }
        if proxy.replicas == 0 {
            return bad("run pods: the egress proxy has no replica".into());
        }
        if proxy.egress_ports.is_empty() || proxy.egress_ports.contains(&0) {
            return bad("run pods: the egress proxy may reach no port, or port 0".into());
        }
        if proxy.allow.files.is_empty() {
            return bad("run pods: the egress proxy's allow-list has no file".into());
        }
        if proxy.run_as == 0 {
            return bad("run pods: the egress proxy would run as root".into());
        }
        if rp.guard.images.is_empty() || rp.guard.images.iter().any(|i| i.trim().is_empty()) {
            return bad("run pods: the guard allows no image, or an empty one".into());
        }
        for w in &self.workloads {
            if let Some(account) = &w.service_account
                && account != &rp.service_account
            {
                return bad(format!(
                    "workload {} runs as {account}, and the run pods are for {}",
                    w.name, rp.service_account
                ));
            }
        }
        if !self
            .workloads
            .iter()
            .any(|w| w.service_account.as_ref() == Some(&rp.service_account))
        {
            return bad(format!(
                "run pods are for {}, and no workload runs as it",
                rp.service_account
            ));
        }
        Ok(())
    }
}

/// One set of identical pods.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workload {
    /// The object name: `<svc>`, or `<svc>-front`.
    pub name: String,
    /// The part of adam it runs.
    pub role: Role,
    /// Pods when running. Not part of the digest.
    pub replicas: u32,
    /// The pods keep their name across restarts and each owns its volumes (a StatefulSet on
    /// Kubernetes). True when a volume is per replica, and when a pod name is a worker's identity
    /// (`EnvValue::PodName`: runs are pinned to a worker by it, so a new name strands them).
    pub stable_identity: bool,
    /// The agent container.
    pub container: Container,
    /// Containers that start before the agent, run beside it and stop after it (native sidecars).
    pub sidecars: Vec<Container>,
    /// The volumes of the pods.
    pub volumes: Vec<VolumeSpec>,
    /// The security context the pod asks for. Everything else is the provider's fixed hardening:
    /// no service-account token, non-root, the runtime's default seccomp profile, no capabilities,
    /// no privilege escalation.
    pub security: Security,
    /// Seconds a pod has to stop.
    pub termination_grace_secs: Option<u32>,
    /// Pods that must stay up through a voluntary disruption (a PodDisruptionBudget); `None`: no
    /// budget. Not part of the digest.
    pub min_available: Option<u32>,
    /// The account the pods run as: the one that may make run pods ([`RuntimeSpec::run_pods`]). `None`: the
    /// namespace's default account and no token, as ever. The pod never mounts the account's token by itself: it
    /// is a volume of the workload ([`VolumeSource::AccountToken`]) that **the agent container alone** mounts
    /// (`check` refuses a sidecar that does). Part of the digest only when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_account: Option<String>,
    /// The `RuntimeClass` of the pods (K14a, AD-052): the deployment's setting, the same for every harness. `None`:
    /// no class, and the workload serialises exactly as it did before the field existed, so no digest moves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_class_name: Option<String>,
    /// Where the pods may go, when that is not anywhere: a coder whose work volume attaches to one node has to be on a node its
    /// run pods may use, or none of them could ever start. `None`: no restriction, and no digest moves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<Placement>,
}

/// The nodes a workload's pods may go to, as the deployment wrote it (`runPods.nodeSelector`, `.tolerations` and `.nodeAffinity`),
/// which the settings' `validate` has checked against the fields of Kubernetes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placement {
    /// The labels a node must have.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub node_selector: BTreeMap<String, String>,
    /// The tolerations, each as written.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tolerations: Vec<serde_json::Value>,
    /// The node affinity, as written, with the pin to the admitted node types.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_affinity: Option<serde_json::Value>,
}

/// One container.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Container {
    /// Its name in the pod.
    pub name: String,
    /// The image reference, a tag or a tag and a digest.
    pub image: String,
    /// Replaces the image's entrypoint. Empty: the image's own.
    pub command: Vec<String>,
    /// Arguments.
    pub args: Vec<String>,
    /// The environment, in order. Unique names.
    pub env: Vec<EnvVar>,
    /// The port it serves, named `http`. `None`: it serves none.
    pub port: Option<u16>,
    /// Where the volumes are mounted.
    pub mounts: Vec<Mount>,
    /// The probes.
    pub probes: Probes,
    /// CPU and memory.
    pub resources: Resources,
    /// The container's root file system is read-only: it writes to its volumes and nothing else. Off unless set, and
    /// then not in the serialised spec, so the digest of a spec that never sets it is what it was.
    #[serde(default, skip_serializing_if = "is_false")]
    pub read_only_root_filesystem: bool,
    /// The port of a second listener, named `activity`: where the operator polls how busy the agent is
    /// (AD-058, ANR-1030a). Off unless set, and then not in the serialised spec, so the digest of a spec that
    /// never sets it is what it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_port: Option<u16>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// One environment variable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvVar {
    /// Its name.
    pub name: String,
    /// Where its value comes from.
    pub value: EnvValue,
}

impl EnvVar {
    /// A variable with a literal value.
    pub fn literal(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: EnvValue::Literal(value.into()),
        }
    }

    /// A variable whose value is a key of a Secret.
    pub fn secret(name: impl Into<String>, secret: SecretRef) -> Self {
        Self {
            name: name.into(),
            value: EnvValue::Secret(secret),
        }
    }
}

/// Where the value of a variable comes from. Closed on purpose: a new source must fail to compile
/// in every provider, and a secret is a reference and never a value (AD-024).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EnvValue {
    /// A value written in the spec. Never a secret.
    Literal(String),
    /// A key of a Secret the provider hands to the process without reading it.
    Secret(SecretRef),
    /// The name of the pod itself (the downward API's `metadata.name`).
    PodName,
    /// The namespace of the pod itself (the downward API's `metadata.namespace`).
    PodNamespace,
}

/// A volume mounted into a container.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mount {
    /// The volume's name, one of the workload's.
    pub volume: String,
    /// Where it is mounted.
    pub path: String,
    /// Mounted read-only.
    pub read_only: bool,
    /// Mount one file of the volume, by its path in it, and not the whole volume: the file is `path` itself
    /// (AD-083: `/etc/adam/adam.yaml` beside the directories the operator mounts below `/etc/adam`). `None`
    /// mounts the volume at `path`. Left out of the serialised spec when `None`, so no digest moves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub_path: Option<String>,
}

/// A probe.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Probe {
    /// What it does.
    pub action: ProbeAction,
    /// Seconds between probes.
    pub period_secs: u32,
    /// Seconds a probe may take. `None`: the provider's default.
    pub timeout_secs: Option<u32>,
    /// Failures before it counts as failed. `None`: the provider's default.
    pub failure_threshold: Option<u32>,
}

/// What a probe does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProbeAction {
    /// `GET` this path on the container's port.
    Http {
        /// The path.
        path: String,
    },
    /// Run this command in the container; success is exit code 0.
    Exec {
        /// The command and its arguments.
        command: Vec<String>,
    },
}

/// The probes of a container.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Probes {
    /// Ready to be probed for liveness: the process has started.
    pub startup: Option<Probe>,
    /// Alive: restart it when this fails.
    pub liveness: Option<Probe>,
    /// Ready: take it out of the Service when this fails.
    pub readiness: Option<Probe>,
}

/// CPU and memory, as quantity strings (`500m`, `1Gi`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resources {
    /// What the container is guaranteed.
    pub requests: BTreeMap<String, String>,
    /// What it may not exceed.
    pub limits: BTreeMap<String, String>,
}

/// The pod's security context. The ids are applied as given.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Security {
    /// `runAsUser`.
    pub run_as_user: i64,
    /// `runAsGroup`.
    pub run_as_group: i64,
    /// `fsGroup`.
    pub fs_group: i64,
    /// `fsGroupChangePolicy`. `None`: the provider's default.
    pub fs_group_change_policy: Option<FsGroupChangePolicy>,
}

/// When the group ownership of a volume is changed to `fsGroup`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FsGroupChangePolicy {
    /// Only when the root of the volume has the wrong owner.
    OnRootMismatch,
    /// Always.
    Always,
}

/// A volume of a workload's pods.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VolumeSpec {
    /// Its name, unique in the workload. A persistent volume's claim is named after it.
    pub name: String,
    /// What backs it.
    pub source: VolumeSource,
}

/// What backs a volume. Closed on purpose.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum VolumeSource {
    /// Durable storage. **Data**: not removed with the service unless the deletion policy says so.
    Persistent(PersistentVolume),
    /// A file set of the spec, mounted read-only, each file at its path.
    Files {
        /// The name of one of [`RuntimeSpec::file_sets`].
        file_set: String,
        /// The permission bits of the files (`0o444`).
        mode: u32,
    },
    /// A file set that someone else owns (on Kubernetes: a ConfigMap the user made), mounted as it
    /// is. The operator cannot read it, so a change of its content is not a rollout.
    ExternalFiles {
        /// Its name.
        name: String,
        /// The permission bits of the files.
        mode: u32,
    },
    /// One key of a file set that someone else owns (on Kubernetes: a key of a ConfigMap the user made), mounted as one file. The
    /// operator cannot read it, so a change of its content is not a rollout. The ConfigMap counterpart of [`VolumeSource::SecretFile`].
    ExternalFile {
        /// The file set's name.
        name: String,
        /// The key in it.
        key: String,
        /// The file's name in the mount.
        file: String,
        /// The permission bits of the file.
        mode: u32,
    },
    /// A claim someone else owns (on Kubernetes: a PersistentVolumeClaim the user made), mounted as it
    /// is. The operator neither creates nor deletes it, whatever the deletion policy says.
    ExistingClaim {
        /// The claim's name.
        name: String,
    },
    /// One key of a Secret, mounted as one file: a private key is a file and never a variable.
    SecretFile {
        /// The Secret key.
        secret: SecretRef,
        /// The file's name in the mount.
        file: String,
        /// The permission bits (`0o440`).
        mode: u32,
    },
    /// Space that lives and dies with the pod (on Kubernetes an `emptyDir`): a socket two containers share, a
    /// `/tmp` of one. It is **not** data: nothing of it survives the pod.
    Scratch(ScratchVolume),
    /// The credentials of the workload's service account ([`Workload::service_account`]) as an in-cluster client
    /// reads them: a short-lived token, the cluster's certificate authority and the namespace, in one directory
    /// (on Kubernetes the projected `kube-api-access` volume the kubelet would otherwise mount into **every**
    /// container). Mounted into the agent container alone, so that a sidecar holds no credential for the cluster:
    /// `RuntimeSpec::check` refuses a sidecar that mounts it, and a workload with no account.
    AccountToken,
    /// A projected service-account token **for an audience of the deployment's PKI** (AD-063): the identity a run's
    /// signer presents to the credential broker that issues the run's leaf certificate. Unlike
    /// [`VolumeSource::AccountToken`] it names an audience other than the API server's, and it may be mounted by a
    /// **sidecar** (the `run-signer` is one) — but by **exactly one container**, the one that signs, which `check`
    /// enforces. It is the only credential a signing workload holds: the operator renders the volume and holds no key,
    /// no certificate and no Secret (AD-024).
    AudienceToken(AudienceToken),
}

/// A [`VolumeSource::AudienceToken`] volume: one projected service-account token, for one audience of the
/// deployment's PKI.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudienceToken {
    /// The audience the token is projected for: the credential broker's, never the API server's.
    pub audience: String,
    /// Its lifetime in seconds, within [`AUDIENCE_TOKEN_MIN_SECS`] to [`AUDIENCE_TOKEN_MAX_SECS`]. The kubelet renews
    /// it while the pod runs.
    pub expiration_secs: u32,
}

/// The shortest lifetime an [`AudienceToken`] may ask for: the floor Kubernetes gives a projected token (ten minutes).
pub const AUDIENCE_TOKEN_MIN_SECS: u32 = 600;
/// The longest lifetime an [`AudienceToken`] may ask for: a day. A run does not outlive it, and the kubelet renews a
/// shorter one anyway.
pub const AUDIENCE_TOKEN_MAX_SECS: u32 = 86_400;

/// A [`VolumeSource::Scratch`] volume.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScratchVolume {
    /// In memory (a tmpfs) and not on the node's disk: what is written counts against the memory limit of the
    /// containers that write it.
    pub in_memory: bool,
    /// The most it may hold, a quantity (`64Mi`). `None`: no limit of its own. A program that fills a limited
    /// volume gets "no space left on device"; one that fills an unlimited volume on disk gets the pod evicted.
    pub size_limit: Option<String>,
}

/// A persistent volume.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistentVolume {
    /// Requested size, a quantity string (`20Gi`).
    pub size: String,
    /// Storage class. `None`: the cluster's default.
    pub storage_class: Option<String>,
    /// Who shares it.
    pub sharing: Sharing,
}

/// Who shares a persistent volume.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sharing {
    /// One volume per replica (a `volumeClaimTemplate`), mounted by that replica alone
    /// (ReadWriteOnce).
    PerReplica,
    /// One volume for the service, mounted by every replica at once (ReadWriteMany). Named
    /// `<service>-<volume name>`.
    Shared,
}

/// Files a provider materialises by name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileSet {
    /// Its name, unique in the spec.
    pub name: String,
    /// Relative path to content. Paths may contain `/`; a provider whose storage cannot
    /// (ConfigMap keys) maps them and mounts each file at its path.
    pub files: BTreeMap<String, String>,
    /// The name carries the content, so the set is never edited: a new content is a new set, and a
    /// provider removes the superseded ones once the rollout is done.
    pub immutable: bool,
}

/// Where an agent serves its A2A card when its spec says nothing: adam's fixed path, and the path an
/// A2A image gets unless it names another (AD-054).
pub const DEFAULT_AGENT_CARD_PATH: &str = "/.well-known/agent-card.json";

/// How the agent is reached: a Service, and when there are peers, who may reach it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Network {
    /// The port the Service listens on and the container serves.
    pub port: u16,
    /// The name of the workload the Service sends to (the front, with `split`).
    pub selects: String,
    /// Who may reach the port. **Empty: every pod of the cluster reaches it** — no `NetworkPolicy` is made, or its
    /// A2A rule names no peer (ANR-1658: the words here said "nobody is restricted", which reads the other way). Name
    /// the peers to restrict it. Ingress only: the agent needs git hosts, the model gateway and registries, so there
    /// is no egress rule.
    pub allow_from: Vec<Peer>,
    /// The path the agent serves its A2A card at, when it is not [`DEFAULT_AGENT_CARD_PATH`]: a
    /// bring-your-own A2A image names its own (AD-054). Off unless set, and then not in the serialised
    /// spec, so the digest of a spec that never sets it is what it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_path: Option<String>,
    /// The activity listener of the agent (AD-058, ANR-1030a): a second Service port and a second ingress
    /// rule that only the operator may use. Off unless set, and then not in the serialised spec, so the
    /// digest and the objects of a spec that never sets it are what they were.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<NetworkActivity>,
    /// Where `<svc>` sends while it is set: the activator's pods, so a sleeping agent's Service reaches the front that
    /// holds the request and wakes it (AD-058 P3a-2). `None`: the workload. Off unless set, and then not in the
    /// serialised spec, so the digest of a spec that never sets it is what it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_to: Option<Selector>,
    /// Also render `<svc>-direct`, the workload's selector under a name of its own, which the activator forwards to
    /// (AD-058 P3a-2): it stays while an activator fronts the agent, awake or asleep, so a forward made as the agent
    /// becomes Ready is never cut by the name going. Off unless set, and then not in the serialised spec.
    #[serde(default, skip_serializing_if = "is_false")]
    pub direct: bool,
    /// The activator's pods (AD-058 P3a-2), which the agent's NetworkPolicy admits on its port whenever an activator
    /// fronts the agent, awake or asleep, so a forward through `<svc>-direct` is admitted after the switch-back.
    /// `None`: no activator is configured, and no such peer is written. Off unless set, and then not in the serialised
    /// spec, so the digest of a spec that never sets it is what it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activator: Option<Selector>,
    /// The name of the service this workload is the front of (AD-059, default channel): a Service of that name, besides the
    /// workload's own, that selects this workload's pods (or [`route_to`](Self::route_to) while it is set). A released service
    /// has no workload of its own: the default channel's revision `<service>-r<n>` sets this to `<service>`, so the name that
    /// callers know reaches its pods. The Service belongs to the service, not to the revision, so it is the same object
    /// whichever revision is the default. `None`: the workload's own Service is the public one, and `route_to` applies to it.
    /// Off unless set, and then not in the serialised spec, so the digest of a spec that never sets it is what it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front: Option<String>,
}

/// The activity listener's side of [`Network`]: its port, and who may reach it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkActivity {
    /// The port the Service exposes (as `activity`) and the container's `activity` port listens on. In the
    /// digest: a pod that listens elsewhere is a different pod.
    pub port: u16,
    /// The one peer that may reach it: the operator's pods, as a single entry that names both the namespace
    /// and the pods (two entries would be an OR). Set aside by the digest, as `allow_from` is: moving the
    /// operator must not roll the agents.
    pub from: Peer,
}

/// One peer of an ingress rule: what a Kubernetes `NetworkPolicyPeer` says, in neutral terms. At
/// least one field is set, and `cidr` is not combined with the selectors.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    /// Peers in the namespaces these labels select.
    pub namespaces: Option<Selector>,
    /// Peers among the pods these labels select.
    pub pods: Option<Selector>,
    /// Peers at these addresses.
    pub cidr: Option<IpBlock>,
}

/// A label selector.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selector {
    /// Labels that must equal.
    pub match_labels: BTreeMap<String, String>,
    /// Further requirements.
    pub match_expressions: Vec<Requirement>,
}

/// One requirement of a [`Selector`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Requirement {
    /// The label key.
    pub key: String,
    /// How it is compared.
    pub operator: SelectorOperator,
    /// The values, for `In` and `NotIn`.
    pub values: Vec<String>,
}

/// How a [`Requirement`] compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SelectorOperator {
    /// The label's value is one of `values`.
    In,
    /// The label's value is none of `values`.
    NotIn,
    /// The label exists.
    Exists,
    /// The label does not exist.
    DoesNotExist,
}

/// A range of addresses.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpBlock {
    /// A CIDR, e.g. `10.0.0.0/8`.
    pub cidr: String,
    /// Sub-ranges left out.
    pub except: Vec<String>,
}

// ------------------------------------------------------------------------------------ run pods

/// Run pods (slice D15, adam-rs ADR 0019 and 0041): the pods the workers make for the commands of a
/// run, and what the provider makes so that they may, and may only, make those. Nothing in it is a
/// Kubernetes type; a provider that cannot make pods refuses a spec that has it.
///
/// The pod template the workers read is a file set of the spec and a volume of the workloads
/// (`aap-domain` makes both); what is here is what is applied beside the workloads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunPods {
    /// The account the workers run as ([`Workload::service_account`]): the one account that may make
    /// the pods, and the one the guard is for. The provider makes it.
    pub service_account: String,
    /// The set of rights the account is given (on Kubernetes: a `Role` of the namespace that lets it
    /// make, find, watch and delete pods and `exec` in them, which the deployment made and the provider
    /// binds the account to: the provider holds the right to bind that role and no right of its own to
    /// make a pod or `exec`).
    pub role: String,
    /// The class the pods have, and the quota is scoped to (a quota cannot select pods by label, but it
    /// can by priority class). The deployment made it.
    pub priority_class: String,
    /// The `RuntimeClass` the pods run under (K14a, AD-052), when the deployment named one: the object is
    /// the administrator's and the provider only names it. `None`: no class, and every object serialises
    /// as it did before the field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_class_name: Option<String>,
    /// The node types the pods are restricted to (ANR-660, AD-066), when the deployment admits some: the admission policy refuses a
    /// pod that is not pinned to them. `None`: no restriction, and every object serialises as it did before the field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_type: Option<RunPodNodeType>,
    /// What the pods may use in all.
    pub quota: RunPodQuota,
    /// What the pods may reach: deny by default, and the egress proxy. Always present: a spec with run pods and no
    /// network policy for them is not one.
    pub network: RunPodNetwork,
    /// How the workers label what they make.
    pub pods: RunPodLabels,
    /// What the guard lets a pod made by the account be.
    pub guard: RunPodGuard,
}

/// The node label whose values the deployment admits for run pods (ANR-660): the provider writes it into the guard's parameters.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunPodNodeType {
    /// The label's key.
    pub label_key: String,
    /// The values admitted, in order.
    pub admitted: Vec<String>,
}

/// What the pods of one agent may use in all. A pod beyond it is refused with a quota error, which the
/// workers wait out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunPodQuota {
    /// At most this many pods.
    pub pods: u32,
    /// At most this much memory, as a quantity (`8Gi`), counted on the limits of the pods.
    pub limits_memory: String,
}

/// How the workers label the pods they make: what a policy that selects them reads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunPodLabels {
    /// The value of `app.kubernetes.io/managed-by` on a run pod (adam-rs: `adam-agent`).
    pub managed_by: String,
    /// The label whose presence marks a pod as a run's (adam's `adam.vymalo.com/run`).
    pub run_label: String,
}

/// What a run pod may reach, **deny by default** (adam-rs ADR 0042): nothing connects to it (the workers `exec` in it
/// through the API server), and it reaches names, the egress proxy of its service, and what `extra_egress` adds, and
/// nothing else. There is no value that opens the internet to it, and no spec without this: run pods and their network
/// go together.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunPodNetwork {
    /// Where names are resolved: the peer, on port 53 over UDP and TCP.
    pub dns: Peer,
    /// The one way out to the internet: the proxy the provider makes beside the run pods.
    pub proxy: EgressProxy,
    /// Further egress rules, for what the proxy cannot serve (an in-cluster target such as a model gateway).
    pub extra_egress: Vec<EgressRule>,
}

/// The HTTPS-only egress proxy of a service's run pods (adam-rs ADR 0042): a small workload of its own, from the
/// agent's image, that accepts `CONNECT host:port` to the hosts of an allow-list and nothing else, and the one
/// destination the network policy of the run pods names besides DNS. The provider makes its Deployment, Service,
/// ServiceAccount (no token), allow-list file, PodDisruptionBudget (more than one replica) and NetworkPolicy; what
/// the process is and how it is told its settings (command, variables) are the spec's, so that the provider knows
/// nothing of adam.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EgressProxy {
    /// The image, a tag or a tag and a digest: the agent's own.
    pub image: String,
    /// The command (the image's entrypoint is replaced).
    pub command: Vec<String>,
    /// The environment: literals only.
    pub env: Vec<EnvVar>,
    /// The port it serves: the Service, the container and the run pods' policy name it.
    pub port: u16,
    /// The path that answers 200 on [`port`](Self::port) while it serves: its readiness and liveness probes.
    pub health_path: String,
    /// Pods. With more than one a budget keeps one up through a voluntary disruption.
    pub replicas: u32,
    /// The allow-list, a file set of one file. Mounted read-only at [`allow_dir`](Self::allow_dir); the process reads it at
    /// start only, so a changed list is a rollout of the proxy.
    pub allow: FileSet,
    /// Where the allow-list's directory is mounted.
    pub allow_dir: String,
    /// The TCP ports its pods may reach, besides DNS: the only ones the proxy's policy opens.
    pub egress_ports: Vec<u16>,
    /// Ranges its pods never reach: left out of the internet its policy opens. IPv4 only.
    pub deny_cidrs: Vec<String>,
    /// The user its pods run as (non-root).
    pub run_as: i64,
    /// CPU and memory.
    pub resources: Resources,
    /// Where its pods go: beside the workers it serves. `None`: anywhere.
    pub placement: Option<Placement>,
}

/// One egress rule: to these peers (empty: to anywhere), on these ports (empty: on any).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EgressRule {
    /// The peers.
    pub to: Vec<Peer>,
    /// The ports.
    pub ports: Vec<EgressPort>,
}

/// One port of an [`EgressRule`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EgressPort {
    /// The protocol.
    pub protocol: Protocol,
    /// The port, a number. `None`: every port of the protocol.
    pub port: Option<u16>,
    /// The last port of a range that starts at `port`.
    pub end_port: Option<u16>,
}

/// A transport protocol of a network rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Protocol {
    /// TCP.
    Tcp,
    /// UDP.
    Udp,
    /// SCTP.
    Sctp,
}

/// What the guard lets a pod made by the run-pods account be: the guard refuses any other. The images and
/// the claims are the agent's; the rest of the guard (not privileged, not root, no host namespace, no
/// `hostPath`, **no Secret a container can read** — no Secret volume, no `secretKeyRef`, no `envFrom` — and
/// no token) is the same for every agent and is the provider's. adam-rs ADR 0038: a run pod holds no model
/// key either.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunPodGuard {
    /// The images a container of a pod may have, spelled as the pod spells them.
    pub images: Vec<String>,
    /// The one persistent claim a pod may mount (besides empty directories): the work volume.
    pub claim: String,
    /// The package cache's claim (K1, [`VolumeSource::ExistingClaim`]), the second claim a pod may mount. Absent: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_claim: Option<String>,
}
