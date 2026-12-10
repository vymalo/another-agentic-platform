//! The pod-minute meter's pure part (ANR-673, AD-069): what a pod's facts say about the minutes it ran, with
//! no clock of its own, no Kubernetes client and no I/O. [`crate::meter`] reads pods and sends; this decides.
//!
//! **Counting.** A minute counts if the pod was Running at **any instant** in it: idle Running counts, Pending
//! never does. A running pod's minute is counted once it is over (its end is not after `now`); a pod that is
//! over (finished, or being deleted) counts through the minute of its end, at once. A pod that finished while the
//! operator was down ends at its last container's `finishedAt`; one deleted with no status ends at its deletion
//! time. Minutes older than [`BACKFILL_MINUTES`] are skipped, and counted.
//!
//! **Determinism.** Everything here is a function of the facts and `now`, so a restart and a second replica
//! derive the same minutes, and (with `aap_usage::event_id`) the same ids and end-of-minute times.
//!
//! **Identity.** A run pod's is its labels and its run-id annotation. An agent pod's is the `AgentService` its
//! **owner chain** ends at (ANR-1327), which [`crate::Meter`] resolves by `get`: its labels say only what the pod
//! claims to be, and a chain that ends nowhere is `no-identity`.

use std::collections::{BTreeMap, BTreeSet};

use aap_usage::{WEIGHT_GRID, is_line_text};
use serde_json::Value;

/// How far back a minute is still sent: 24 h. An older one is skipped and counted
/// (`aap_meter_backfill_skipped_total`).
pub const BACKFILL_MINUTES: u64 = 24 * 60;

/// `app.kubernetes.io/managed-by` of a run pod (`aap_domain::contract::run_pods::MANAGED_BY`).
pub const RUN_MANAGED_BY: &str = "adam-coder";
/// `app.kubernetes.io/managed-by` of an agent's own pod (`aap_runtime_kubernetes::names::MANAGED_BY_VALUE`).
pub const AGENT_MANAGED_BY: &str = "aap-operator";
/// `app.kubernetes.io/managed-by`.
pub const MANAGED_BY_LABEL: &str = "app.kubernetes.io/managed-by";
/// `app.kubernetes.io/component`.
pub const COMPONENT_LABEL: &str = "app.kubernetes.io/component";
/// `app.kubernetes.io/instance`: the agent service.
pub const INSTANCE_LABEL: &str = "app.kubernetes.io/instance";
/// `app.kubernetes.io/name`: a run pod's is `<service>-run`.
pub const NAME_LABEL: &str = "app.kubernetes.io/name";
/// The component of a run pod.
pub const RUN_COMPONENT: &str = "run";
/// The label the coder puts on a run pod (`aap_domain::contract::run_pods::RUN_LABEL`): the run's **short hash**,
/// the first 12 hex digits of SHA-256 of the run id (adam-rs `adam-env-kubernetes` `names::run_hash`), so that a
/// run id of up to 128 characters fits a label value. It marks the pod as a run's and is **never the run id**:
/// the meter never sends it anywhere (ANR-1160).
pub const RUN_LABEL: &str = "adam.vymalo.com/run";
/// The annotation the coder puts on a run pod: the run's **full id** (adam-rs `names::RUN_ID_ANNOTATION`), which
/// the coder writes and refuses a template that sets. It is what the broker binds, so it is the run of a
/// [`aap_usage::PodRef::Run`] and of a line; a run pod without it is [`Unattributed::NoIdentity`], never guessed
/// from the label.
pub const RUN_ID_ANNOTATION: &str = "adam.vymalo.com/run-id";
/// The annotation of the size weight (`aap_domain::contract::run_pods::SIZE_WEIGHT_ANNOTATION`).
pub const SIZE_WEIGHT_ANNOTATION: &str = "agents.vymalo.com/size-weight";
/// The components of an agent's own workload (`aap_runtime_kubernetes::names::component`). The egress proxy's
/// (`egress-proxy`) is deliberately not among them: it is no agent's work.
pub const AGENT_COMPONENTS: [&str; 3] = ["agent", "worker", "front"];
/// The API group of the custom resources (`aap_runtime_kubernetes::names::OWNER_GROUP`): an owner reference to it,
/// with the kind [`AGENT_SERVICE_KIND`], is the end of an agent pod's chain (ANR-1327).
pub const OWNER_GROUP: &str = "agents.vymalo.com";
/// The kind of the agent's own service in an owner reference.
pub const AGENT_SERVICE_KIND: &str = "AgentService";

/// One `metadata.ownerReferences` entry, the fields the meter reads.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OwnerRef {
    /// `apiVersion`: a group and a version (`apps/v1`), or a version alone.
    pub api_version: String,
    /// `kind`.
    pub kind: String,
    /// `name`.
    pub name: String,
    /// `uid`: the identity of the object, never its name alone (a name made again is another object).
    pub uid: String,
    /// `controller`: Kubernetes sets it on the one owner that manages the object, at most.
    pub controller: bool,
}

/// The agent service an owner reference names, when it is one: the group [`OWNER_GROUP`], the kind
/// [`AGENT_SERVICE_KIND`], a `uid` (the identity) and a name a line can carry. `None` otherwise, and a chain that
/// reaches no such reference ends nowhere.
pub fn agent_service(r: &OwnerRef) -> Option<&str> {
    (r.kind == AGENT_SERVICE_KIND
        && r.api_version.split('/').next() == Some(OWNER_GROUP)
        && !r.uid.is_empty()
        && is_line_text(&r.name))
    .then_some(r.name.as_str())
}

/// Why a pod's minutes make no line. A closed set: it is the `reason` label of `aap_meter_unattributed_total`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unattributed {
    /// No app container ever started although the pod is not Pending (a crash loop whose container never ran): there
    /// is no start to bill from. Counted once per pod.
    NoStart,
    /// A pod that finished (Succeeded or Failed) and says when nowhere: neither a container's `finishedAt` nor a
    /// deletion time. Counted once per pod.
    NoEnd,
    /// The pod has no size weight (an agent pod has none yet, AD-069; a run pod whose annotation the coder did
    /// not carry over, or that is off the grid).
    NoWeight,
    /// The node type cannot be told: no label key is configured, or the pod's required affinity does not admit
    /// exactly one value.
    UnknownNodeType,
    /// The account source does not know the pod.
    UnknownAccount,
    /// The pod has no identity: a run pod without its run-id annotation ([`RUN_ID_ANNOTATION`], the hash label alone
    /// is not an identity), or a pod labelled as an agent whose owner chain does not end at an `AgentService`
    /// (ANR-1327: no owner reference, an owner that is not there, an owner of a kind the chain does not walk, or a
    /// chain longer than [`crate::MAX_OWNER_DEPTH`]).
    NoIdentity,
}

impl Unattributed {
    /// The label value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoEnd => "no-end",
            Self::NoStart => "no-start",
            Self::NoWeight => "no-weight",
            Self::UnknownNodeType => "unknown-node-type",
            Self::UnknownAccount => "unknown-account",
            Self::NoIdentity => "no-identity",
        }
    }
}

/// What the meter reads of a pod. Built from the Kubernetes object by [`crate::meter`]; tests build it by hand.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PodFacts {
    /// `metadata.namespace`: where a tombstone of the pod is kept (ANR-1198).
    pub namespace: String,
    /// `metadata.uid`.
    pub uid: String,
    /// `metadata.labels`.
    pub labels: BTreeMap<String, String>,
    /// `metadata.annotations`.
    pub annotations: BTreeMap<String, String>,
    /// `status.phase`.
    pub phase: String,
    /// The earliest of the **app** containers' (`spec.containers`) `state.running.startedAt`,
    /// `state.terminated.startedAt` and `lastState.terminated.startedAt`, in seconds since the Unix epoch. Init
    /// containers and native sidecars never set it, and neither does `status.startTime` (the kubelet's, which
    /// includes Pending and the image pull). Times have **second resolution**.
    pub started_at: Option<i64>,
    /// Whether the pod reports any container status at all.
    pub has_container_status: bool,
    /// The latest `state.terminated.finishedAt`, when **every** container has terminated. The end is
    /// **exclusive**: a pod that finished at 12:03:00 did not run in the minute 12:03.
    pub finished_at: Option<i64>,
    /// `metadata.deletionTimestamp`.
    pub deleted_at: Option<i64>,
    /// `metadata.ownerReferences`: the chain the meter walks to an agent's `AgentService` (ANR-1327). A run pod's
    /// is not read.
    pub owner_references: Vec<OwnerRef>,
    /// `spec.affinity.nodeAffinity`, as written.
    pub node_affinity: Option<Value>,
}

/// What a pod is, for the meter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Not metered (another component, another manager, the egress proxy).
    Skip,
    /// A run pod: its agent service and its run, when it has them.
    Run {
        /// The agent service, if known.
        service: Option<String>,
        /// The run id, from the annotation [`RUN_ID_ANNOTATION`], if the pod carries it.
        run: Option<String>,
    },
    /// An agent's own pod. Its service is **not** read from its labels: it is the `AgentService` its owner chain ends
    /// at (ANR-1327), which [`crate::Meter`] resolves.
    Agent,
}

/// Tells what a pod is from its labels: a run pod is `managed-by=adam-coder` and `component=run`; an agent pod is
/// `managed-by=aap-operator` and a workload component. Everything else, the egress proxy included, is skipped.
/// **The labels say what a pod claims to be; an agent pod's identity is its owner chain** (ANR-1327), which is read
/// by the meter and never here.
pub fn classify(p: &PodFacts) -> Kind {
    let label = |k: &str| p.labels.get(k).map(String::as_str);
    match (label(MANAGED_BY_LABEL), label(COMPONENT_LABEL)) {
        (Some(RUN_MANAGED_BY), Some(RUN_COMPONENT)) => Kind::Run {
            // A run pod's own template labels carry only its name (`<service>-run`); the instance is the
            // service when the coder adds it.
            service: label(INSTANCE_LABEL)
                .map(str::to_owned)
                .or_else(|| {
                    label(NAME_LABEL)
                        .and_then(|n| n.strip_suffix("-run"))
                        .map(str::to_owned)
                })
                .filter(|s| !s.is_empty()),
            // The full id is the annotation; the label is its hash and is never read as the id. An id the line
            // could not carry (empty, whitespace, outside `[A-Za-z0-9._:/-]`, over 128 bytes) is no id at all.
            run: p
                .annotations
                .get(RUN_ID_ANNOTATION)
                .map(String::as_str)
                .filter(|r| is_line_text(r))
                .map(str::to_owned),
        },
        (Some(AGENT_MANAGED_BY), Some(c)) if AGENT_COMPONENTS.contains(&c) => Kind::Agent,
        _ => Kind::Skip,
    }
}

/// The weight in quarter-units from the annotation `agents.vymalo.com/size-weight`, which `SizeWeight`'s `Display`
/// writes as the decimal grid value (`0.25`, `0.5`, `1`, `2`, `4`, `8`). Anything else, or a value off the grid,
/// is `None`.
pub fn weight_quarters(annotations: &BTreeMap<String, String>) -> Option<u32> {
    let text = annotations.get(SIZE_WEIGHT_ANNOTATION)?;
    let quarters = match text.as_str() {
        "0.25" => 1,
        "0.5" => 2,
        other => other.parse::<u32>().ok()?.checked_mul(4)?,
    };
    WEIGHT_GRID.contains(&quarters).then_some(quarters)
}

/// The node type from the required node affinity the operator injects (`labelKey In admitted`, AD-066): the one
/// value every required term admits for `label_key`. `None` when no key is configured, when a term has no `In`
/// on the key (it would admit other node types), or when the terms together admit more than one value. Nothing
/// is read from a Node: no `ClusterRole`.
pub fn node_type(affinity: Option<&Value>, label_key: &str) -> Option<String> {
    if label_key.is_empty() {
        return None;
    }
    let terms = affinity?
        .pointer("/requiredDuringSchedulingIgnoredDuringExecution/nodeSelectorTerms")?
        .as_array()?;
    if terms.is_empty() {
        return None;
    }
    let mut admitted: BTreeSet<&str> = BTreeSet::new();
    for term in terms {
        let mut here: Option<BTreeSet<&str>> = None;
        for expr in term.get("matchExpressions")?.as_array()? {
            if expr["key"] != label_key || expr["operator"] != "In" {
                continue;
            }
            let values: BTreeSet<&str> = expr["values"]
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .collect();
            here = Some(match here {
                Some(prev) => prev.intersection(&values).copied().collect(),
                None => values,
            });
        }
        admitted.extend(here?);
    }
    let mut it = admitted.into_iter();
    match (it.next(), it.next()) {
        (Some(one), None) => Some(one.to_owned()),
        _ => None,
    }
}

/// The minutes a pod ran in, and whether that is all of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ran {
    /// The half-open range of minutes since the Unix epoch that are over (see [`minutes`]).
    pub range: std::ops::Range<u64>,
    /// Whether the range reaches the pod's end: the pod is over and so is its last minute. A pod that is still
    /// running, or whose last minute is not over yet, is not complete.
    pub complete: bool,
}

/// Why a pod makes no minutes although it is not Pending.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unmetered {
    /// It finished (Succeeded or Failed) and says when nowhere.
    NoEnd,
    /// No app container ever started.
    NoStart,
}

/// The whole minutes a pod ran in, or `None` when it is Pending, or [`Unmetered`].
///
/// **A minute counts if the pod was Running at any instant in it, and is sent only when it is over**: the newest
/// minute is the one that ended at or before `now - skew` (`skew` covers the difference between this clock and the
/// API server's). The end is **exclusive** and times have second resolution: a pod that finished at 12:03:00 did not
/// run in 12:03. A pod ends at `finished_at` (the last `finishedAt`, once every app container has finished) and, when
/// that is absent, at `deleted_at` (`deletionTimestamp` is the *end* of the grace period, so it is usually in the
/// future, and a pod whose end is after `now - skew` is counted only up to `now - skew`). **Under-billing is the rule, never over-billing.**
pub fn minutes(p: &PodFacts, now: i64, skew: i64) -> Result<Option<Ran>, Unmetered> {
    if p.phase == "Pending" || p.phase.is_empty() {
        return Ok(None);
    }
    let Some(start) = p.started_at else {
        return Err(Unmetered::NoStart);
    };
    let end = p.finished_at.or(p.deleted_at);
    if matches!(p.phase.as_str(), "Succeeded" | "Failed") && end.is_none() {
        return Err(Unmetered::NoEnd);
    }
    let end = end.map(|e| e.max(start));
    let first = to_minute(start);
    let over = to_minute(now.saturating_sub(skew));
    let closed_at = match end {
        Some(e) if e <= now.saturating_sub(skew) => {
            Some(to_minute(e.saturating_sub(1)).max(first) + 1)
        }
        _ => None,
    };
    let end_exclusive = closed_at.map_or(over, |c| c.min(over));
    let complete = closed_at.is_some_and(|c| c <= over);
    let range = if first < end_exclusive {
        first..end_exclusive
    } else {
        first..first
    };
    Ok(Some(Ran { range, complete }))
}

pub(crate) fn to_minute(secs: i64) -> u64 {
    u64::try_from(secs.div_euclid(60)).unwrap_or(0)
}

/// What is due of a pod's minutes: `skipped` older than the backfill bound, and `send` the ones to send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Due {
    /// The minutes to send, in order.
    pub send: std::ops::Range<u64>,
    /// How many were too old to send.
    pub skipped: u64,
}

/// What of `ran` is still to do, given the pod's `cursor` (the first minute not yet sent, if any) at `now`.
pub fn due(ran: &std::ops::Range<u64>, cursor: Option<u64>, now: i64) -> Due {
    let from = cursor.map_or(ran.start, |c| c.max(ran.start));
    let oldest = to_minute(now).saturating_sub(BACKFILL_MINUTES);
    let start = from.max(oldest).min(ran.end);
    Due {
        skipped: start.saturating_sub(from),
        send: start..ran.end.max(start),
    }
}

#[cfg(test)]
mod tests;
