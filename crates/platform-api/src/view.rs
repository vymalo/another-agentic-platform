//! What the API answers: the objects of the ports as the dashboard's screens read them.
//!
//! Every answer is an object, never a bare list (a list at the top of a JSON document can be extended by nothing), with
//! camelCase members. The forms are `aap-forms`' own types on the wire; this module adds the state of an agent, which is the
//! page's lifecycle (§60a, *An agent's lifecycle*) read from the objects, and the agents that use a shared object.

use std::collections::BTreeMap;

use aap_api::{AgentConfigStatus, AgentServiceStatus, ServiceState, SharedStatus};
use aap_forms::{AgentKind, AgentView, Loaded, Representation, load_agent};
use aap_ports::{Agent, ObjectsError, Owner, SharedKind, Stored};
use serde::Serialize;
use serde_json::Value;

/// Where an agent is in the lifecycle the Agents screen draws. `InChat` is the page's own check (the orchestrator's list)
/// and is not here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentState {
    /// A change is saved and the operator has not seen it yet: the generation is ahead of `observedGeneration`. An agent
    /// that is already blocked can read `Blocked` before the service pass has seen its newest config edit ([`state_of`]).
    Saving,
    /// The operator did not apply the desired state (a referent is missing, the config is invalid).
    Blocked,
    /// Applied, and the runtime is not ready or has an issue.
    Degraded,
    /// The runtime is ready.
    Ready,
    /// `spec.suspend` is set and the runtime is suspended.
    Suspended,
    /// Being deleted: the operator has not finished with the finalizer.
    Deleting,
}

fn status_of(stored: &Stored) -> Option<AgentServiceStatus> {
    stored
        .status
        .as_ref()
        .and_then(|s| serde_json::from_value(s.clone()).ok())
}

/// Whether the config controller has judged the config as it is now (`AgentConfig.status.observedGeneration`).
fn judged(config: &Stored) -> bool {
    config
        .status
        .as_ref()
        .and_then(|s| serde_json::from_value::<AgentConfigStatus>(s.clone()).ok())
        .and_then(|s| s.observed_generation)
        .is_some_and(|seen| seen >= config.generation)
}

/// The state of an agent, from its two objects.
///
/// A blocked pass does not move `status.config`, which names the generation that was resolved. So for a `Blocked` service
/// the config also counts as seen once the config controller has judged it. That controller is not the service's pass: an
/// agent that is already blocked can read `Blocked` again before the service pass has looked at the newest edit.
pub fn state_of(agent: &Agent) -> AgentState {
    if agent.deleting() {
        return AgentState::Deleting;
    }
    let Some(status) = status_of(&agent.service) else {
        return AgentState::Saving;
    };
    let service_seen = status.observed_generation.unwrap_or(0) >= agent.service.generation;
    // A config edit does not move the service's generation; the operator says which one it resolved.
    let config_seen = match (
        &agent.config,
        status.config.as_ref().and_then(|c| c.observed_generation),
    ) {
        (Some(config), Some(seen)) => {
            seen >= config.generation
                || (status.state == Some(ServiceState::Blocked) && judged(config))
        }
        _ => true,
    };
    if !(service_seen && config_seen) {
        return AgentState::Saving;
    }
    match status.state {
        Some(ServiceState::Ready) => AgentState::Ready,
        Some(ServiceState::Degraded) => AgentState::Degraded,
        Some(ServiceState::Suspended) => AgentState::Suspended,
        Some(ServiceState::Blocked) => AgentState::Blocked,
        None => AgentState::Saving,
    }
}

fn kind_of(agent: &Agent) -> Option<AgentKind> {
    let config = agent.config.as_ref()?;
    match config.spec.pointer("/harness/type")?.as_str()? {
        // An image that serves A2A itself (AD-054, K11b): its kind is the harness's, not a binary's.
        "a2a" => Some(AgentKind::A2a),
        "adam-rs" => match config.spec.pointer("/harness/adam/binary")?.as_str()? {
            // The coder is `adam-agent` over the embedded agent (ADAM_PROFILE=coder).
            "adam-agent"
                if config
                    .spec
                    .pointer("/harness/adam/agent/embedded")
                    .is_some() =>
            {
                Some(AgentKind::Coder)
            }
            "adam-agent" => Some(AgentKind::Folder),
            _ => None,
        },
        _ => None,
    }
}

fn text(v: &Value, pointer: &str) -> Option<String> {
    v.pointer(pointer)
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn texts(v: &Value, pointer: &str) -> Option<Vec<String>> {
    v.pointer(pointer).and_then(Value::as_array).map(|a| {
        a.iter()
            .filter_map(|e| e.as_str().map(str::to_owned))
            .collect()
    })
}

/// A row of the Agents screen.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSummary {
    /// The agent's name.
    pub name: String,
    /// `registry.title`.
    pub title: Option<String>,
    /// `description`.
    pub description: Option<String>,
    /// A coder or a folder agent; `None` when the config is missing or is neither.
    pub kind: Option<AgentKind>,
    /// Where the agent is in its lifecycle.
    pub state: AgentState,
    /// The conditions the operator wrote (`ConfigResolved`, `StoreReady`, `RuntimeReady`, `Listed`, `Ready`), as they are:
    /// the first false one is the reason to show.
    pub conditions: Vec<Value>,
    /// `spec.suspend`.
    pub suspend: bool,
    /// `registry.tags`.
    pub tags: Vec<String>,
    /// `access.audience`: absent is administrators only.
    pub audience: Option<Vec<String>>,
    /// Who may write it.
    pub managed_by: Owner,
    /// Whether the operator is deleting it.
    pub deleting: bool,
    /// `status.config.digest`.
    pub config_digest: Option<String>,
}

/// The row of `agent`.
pub fn summary(agent: &Agent) -> AgentSummary {
    let spec = &agent.service.spec;
    let status = agent.service.status.as_ref();
    AgentSummary {
        name: agent.name().to_owned(),
        title: text(spec, "/registry/title"),
        description: text(spec, "/description"),
        kind: kind_of(agent),
        state: state_of(agent),
        conditions: status
            .and_then(|s| s.get("conditions"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        suspend: spec
            .pointer("/suspend")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        tags: texts(spec, "/registry/tags").unwrap_or_default(),
        audience: texts(spec, "/access/audience"),
        managed_by: agent.owner(),
        deleting: agent.deleting(),
        config_digest: status.and_then(|s| text(s, "/config/digest")),
    }
}

/// One agent: its row, the form or the reasons there is none, and the status as the operator wrote it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentDetail {
    /// The row.
    #[serde(flatten)]
    pub summary: AgentSummary,
    /// The form and the deployment's part its objects hold, or why no form says the objects.
    pub representation: Representation<AgentView>,
    /// `AgentService.status`, whole.
    pub status: Option<Value>,
    /// `AgentConfig.status`, whole.
    pub config_status: Option<Value>,
}

/// The detail of `agent`.
pub fn detail(agent: &Agent) -> AgentDetail {
    let Loaded { representation, .. } = load_agent(agent);
    AgentDetail {
        summary: summary(agent),
        representation,
        status: agent.service.status.clone(),
        config_status: agent.config.as_ref().and_then(|c| c.status.clone()),
    }
}

/// A model or a tool server, with the agents that use it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedDetail<F: Serialize> {
    /// The object's name.
    pub name: String,
    /// `spec.title`.
    pub title: Option<String>,
    /// Who may write it.
    pub managed_by: Owner,
    /// Whether it is being deleted.
    pub deleting: bool,
    /// The agents that name it, in byte order: GitOps's agents count.
    pub used_by: Vec<String>,
    /// How many agents name it, GitOps's included: what a person who may not read agents is told instead of their
    /// names.
    pub used_by_count: usize,
    /// What the operator observed (K2): who uses it as the operator counts them (at most 64 names and a count of the
    /// rest), whether it is valid and whether its agents are ready. Read from the object the answer already holds, as
    /// the status type says it, so a member that is not in the type is not passed on. `None` before the operator wrote
    /// one, or when what is there does not read as a status. Absent for a GitOps-managed object too if the operator
    /// has not reached it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<SharedStatus>,
    /// The form, or why there is none.
    pub representation: Representation<F>,
}

/// The status the operator wrote on a shared object, as [`SharedStatus`]: nothing the type does not name goes out.
pub fn shared_status_of(stored: &Stored) -> Option<SharedStatus> {
    stored
        .status
        .as_ref()
        .and_then(|s| serde_json::from_value(s.clone()).ok())
}

/// The status with the names of agents taken out, for a person who may not read agents (`403` on the agents' routes; an
/// error answer hides them too): `usedBy` is emptied, `usedByMore` goes with it (the count is `usedByCount`), and the
/// message of a condition that lists agents is replaced by one that lists none. A reason and a count stay.
pub fn without_agent_names(mut status: SharedStatus) -> SharedStatus {
    status.used_by = Vec::new();
    status.used_by_more = 0;
    for condition in &mut status.conditions {
        if condition.type_ == aap_api::condition_type::AGENTS_READY
            && condition.reason == aap_api::reason::SOME_NOT_READY
        {
            condition.message = "some of the agents that name it are not ready".to_owned();
        }
    }
    status
}

/// For every shared object of `kind`, the agents that name it.
pub fn users(
    agents: &[Agent],
    kind: SharedKind,
    objects: &[Stored],
) -> BTreeMap<String, Vec<String>> {
    let mut by: BTreeMap<String, Vec<String>> = objects
        .iter()
        .map(|o| (o.name.clone(), Vec::new()))
        .collect();
    for agent in agents {
        for (name, users) in &mut by {
            if agent.names(kind, name) {
                users.push(agent.name().to_owned());
            }
        }
    }
    for users in by.values_mut() {
        users.sort();
        users.dedup();
    }
    by
}

/// The agents that name one shared object.
pub fn users_of(agents: &[Agent], kind: SharedKind, name: &str) -> Vec<String> {
    let mut names: Vec<String> = agents
        .iter()
        .filter(|a| a.names(kind, name))
        .map(|a| a.name().to_owned())
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The `NotOwned` or `Deleting` the port would give for a write to `agent`, found from a read: a write that is
/// refused for these reasons is refused before its form is looked at, as the port would refuse it.
pub fn refusal_of(agent: &Agent) -> Option<ObjectsError> {
    for object in std::iter::once(&agent.service).chain(&agent.config) {
        if !object.owner().writable() {
            return Some(ObjectsError::NotOwned {
                kind: object.kind,
                name: object.name.clone(),
            });
        }
    }
    for object in std::iter::once(&agent.service).chain(&agent.config) {
        if object.deleting {
            return Some(ObjectsError::Deleting {
                kind: object.kind,
                name: object.name.clone(),
            });
        }
    }
    None
}

/// The same for a shared object.
pub fn refusal_of_shared(object: &Stored) -> Option<ObjectsError> {
    if !object.owner().writable() {
        return Some(ObjectsError::NotOwned {
            kind: object.kind,
            name: object.name.clone(),
        });
    }
    if object.deleting {
        return Some(ObjectsError::Deleting {
            kind: object.kind,
            name: object.name.clone(),
        });
    }
    None
}

/// The title of a shared object.
pub fn title_of(object: &Stored) -> Option<String> {
    text(&object.spec, "/title")
}

/// A row of an agent's revisions: what tells one revision from another at a glance. The phase (`Current`, `Draining`,
/// `Retired`) is **not** here: it is the service's (`status.revisions` of `GET /v1/agents/{name}`), and this object does not
/// repeat what changes (AD-088).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RevisionSummary {
    /// `<service>-r<n>`.
    pub name: String,
    /// The agent this is a revision of (`spec.serviceRef.name`).
    pub service: String,
    /// `n`, from 1.
    pub number: u64,
    /// The `AgentConfig` the revision was cut from (`spec.source.configRef.name`). It may have changed or gone since.
    pub config_ref: Option<String>,
    /// `spec.resolved.digest`: the `sha256:<hex>` of what the revision resolved to.
    pub digest: Option<String>,
    /// `spec.resolved.harness.type`.
    pub harness: Option<String>,
    /// `spec.resolved.image`.
    pub image: Option<String>,
    /// The conditions the operator wrote (`Reproducible`), as they are. Empty before the operator judged the revision.
    pub conditions: Vec<Value>,
}

/// The row of one `AgentRevision`.
pub fn revision_summary(revision: &Stored) -> RevisionSummary {
    let spec = &revision.spec;
    RevisionSummary {
        name: revision.name.clone(),
        service: text(spec, "/serviceRef/name").unwrap_or_default(),
        number: spec
            .pointer("/number")
            .and_then(Value::as_u64)
            .unwrap_or_default(),
        config_ref: text(spec, "/source/configRef/name"),
        digest: text(spec, "/resolved/digest"),
        harness: text(spec, "/resolved/harness/type"),
        image: text(spec, "/resolved/image"),
        conditions: revision
            .status
            .as_ref()
            .and_then(|s| s.get("conditions"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
    }
}

/// One revision: its row, the spec the operator recorded, and the status it wrote.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RevisionDetail {
    /// The row.
    #[serde(flatten)]
    pub summary: RevisionSummary,
    /// `spec.source`: the config the revision came from, and its generation then.
    pub source: Option<Value>,
    /// `spec.resolved`: the digests and the identity of what the revision resolved to.
    pub resolved: Option<Value>,
    /// `spec.config`: the `AgentConfig` spec the revision ran, with its references read. Free-form here: the operator reads it as
    /// an `AgentConfig` spec. It holds no Secret value, only the names of Secret keys (AD-024).
    pub config: Option<Value>,
    /// `AgentRevision.status`, whole.
    pub status: Option<Value>,
}

/// The detail of one `AgentRevision`.
pub fn revision_detail(revision: &Stored) -> RevisionDetail {
    let spec = &revision.spec;
    RevisionDetail {
        summary: revision_summary(revision),
        source: spec.get("source").cloned(),
        resolved: spec.get("resolved").cloned(),
        config: spec.get("config").cloned(),
        status: revision.status.clone(),
    }
}
