//! `MemoryObjects`: the dashboard's custom resources kept in memory.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde_json::Value;

use super::Cell;
use crate::testkit::{EventSeed, Foreign, ObjectsUnderTest};
use crate::{
    ARGO_TRACKING_ANNOTATION, Agent, AgentDraft, AgentEvent, AgentEvents, AgentObjects,
    Attribution, ETag, EventType, FieldError, Kind, MANAGED_BY_DASHBOARD, MANAGED_BY_LABEL,
    ObjectsError, OfferedSecret, Precondition, ResourceVersion, SharedDraft, SharedKind, Stored,
    config_name, universe_extends,
};

#[derive(Default)]
struct State {
    objects: BTreeMap<(Kind, String), Stored>,
    /// The last version each object has had, kept after the object is deleted: a name that comes back does
    /// not repeat a version.
    versions: BTreeMap<(Kind, String), u64>,
    offered: BTreeSet<OfferedSecret>,
    declined: BTreeSet<OfferedSecret>,
    /// Values a Secret of the backend holds. Nothing reads them: they are there so that a case can show
    /// that no answer of the port carries one.
    values: BTreeMap<(String, String), String>,
    /// The services that have the operator's finalizer: a delete of one leaves it deleting.
    finalized: BTreeSet<String>,
    /// The events of each agent, in the order they were planted.
    events: BTreeMap<String, Vec<(AgentEvent, Option<String>)>>,
    unavailable: bool,
}

impl State {
    fn up(&self) -> Result<(), ObjectsError> {
        if self.unavailable {
            return Err(ObjectsError::Unavailable(
                "the in-memory object store is switched off".into(),
            ));
        }
        Ok(())
    }

    /// The next version of the object `kind` `name`. **Per object**, not global (an API server's are
    /// global, but a version is opaque and only equal to itself): two objects often have the same one, so
    /// that a token that did not bind the object it was read from would be the token of another.
    fn fresh_version(&mut self, kind: Kind, name: &str) -> ResourceVersion {
        let n = self.versions.entry((kind, name.to_owned())).or_default();
        *n += 1;
        ResourceVersion::new(n.to_string())
    }

    fn get(&self, kind: Kind, name: &str) -> Option<&Stored> {
        self.objects.get(&(kind, name.to_owned()))
    }

    /// The agent whose service is `name`: its config is the one the service names.
    fn agent(&self, name: &str) -> Option<Agent> {
        let service = self.get(Kind::AgentService, name)?.clone();
        let config = config_name(&service.spec)
            .and_then(|c| self.get(Kind::AgentConfig, c))
            .cloned();
        Some(Agent { service, config })
    }

    /// Write `spec` as the dashboard: the object is created, or changed when the spec is not what it
    /// holds. The labels it already has stay, and the label of the dashboard is there afterwards. The
    /// status is never touched.
    fn write(&mut self, namespace: &str, kind: Kind, name: &str, spec: &Value) -> Stored {
        let version = self.fresh_version(kind, name);
        let key = (kind, name.to_owned());
        match self.objects.get_mut(&key) {
            Some(o) => {
                let relabel = o.labels.get(MANAGED_BY_LABEL).map(String::as_str)
                    != Some(MANAGED_BY_DASHBOARD);
                if &o.spec != spec || relabel {
                    if &o.spec != spec {
                        o.generation += 1;
                    }
                    o.spec = spec.clone();
                    o.labels
                        .insert(MANAGED_BY_LABEL.to_owned(), MANAGED_BY_DASHBOARD.to_owned());
                    o.version = version;
                }
                o.clone()
            }
            None => {
                let stored = Stored {
                    uid: format!("{kind}-{name}-{}", version.as_str()),
                    kind,
                    namespace: namespace.to_owned(),
                    name: name.to_owned(),
                    version,
                    generation: 1,
                    labels: BTreeMap::from([(
                        MANAGED_BY_LABEL.to_owned(),
                        MANAGED_BY_DASHBOARD.to_owned(),
                    )]),
                    annotations: BTreeMap::new(),
                    spec: spec.clone(),
                    status: None,
                    deleting: false,
                };
                self.objects.insert(key, stored.clone());
                stored
            }
        }
    }

    /// The services other than `service` that name the config `config`, in byte order: what makes the config
    /// shared, which the dashboard never touches.
    fn other_services_naming(&self, config: &str, service: &str) -> Vec<String> {
        self.objects
            .iter()
            .filter(|((kind, name), _)| *kind == Kind::AgentService && name != service)
            .filter(|(_, o)| config_name(&o.spec) == Some(config))
            .map(|((_, name), _)| name.clone())
            .collect()
    }

    /// The agents that name the shared object `name` of `kind`, in byte order.
    fn referenced_by(&self, kind: SharedKind, name: &str) -> Vec<String> {
        let mut by = BTreeSet::new();
        // A universe another universe extends is named by it: deleting it would leave the child unflattenable.
        if kind == SharedKind::ToolUniverse {
            for ((k, other), o) in &self.objects {
                if *k == Kind::ToolUniverse && other != name && universe_extends(&o.spec, name) {
                    by.insert(other.clone());
                }
            }
        }
        for (k, service) in self.objects.keys() {
            if *k != Kind::AgentService {
                continue;
            }
            if let Some(agent) = self.agent(service)
                && agent.names(kind, name)
            {
                by.insert(service.clone());
            }
        }
        by.into_iter().collect()
    }
}

impl State {
    /// The configs the dashboard owns that no service names.
    fn orphans(&self) -> Vec<Stored> {
        let named: BTreeSet<&str> = self
            .objects
            .iter()
            .filter(|((kind, _), _)| *kind == Kind::AgentService)
            .filter_map(|(_, service)| config_name(&service.spec))
            .collect();
        self.objects
            .iter()
            .filter(|((kind, _), _)| *kind == Kind::AgentConfig)
            .filter(|((_, name), config)| {
                config.owner().writable() && !named.contains(name.as_str())
            })
            .map(|(_, config)| config.clone())
            .collect()
    }

    /// The service `name` begins to be deleted: it stays, with a new version and generation, until its finalizer runs.
    fn begin_deleting(&mut self, name: &str) {
        let version = self.fresh_version(Kind::AgentService, name);
        if let Some(service) = self.objects.get_mut(&(Kind::AgentService, name.to_owned()))
            && !service.deleting
        {
            service.deleting = true;
            service.generation += 1;
            service.version = version;
        }
    }
}

fn not_an_object(kind: Kind) -> FieldError {
    FieldError::new(kind, "spec", "a spec is an object")
}

/// [`AgentObjects`] over a map. Cheap to clone: every clone is a handle on the same state.
///
/// It behaves as the contract says and as an API server behaves, up to the validation of the CRDs: the
/// only body it refuses is one that is not an object (and a `configRef` that is not the agent's name).
/// A write that changes nothing keeps the version (a server-side apply of an unchanged object does: *verified 2026-10-16*, `aap-objects-kubernetes`).
#[derive(Clone)]
pub struct MemoryObjects {
    namespace: String,
    state: Arc<Cell<State>>,
}

impl Default for MemoryObjects {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryObjects {
    /// An empty store, in the namespace `aap-test`.
    pub fn new() -> Self {
        Self::in_namespace("aap-test")
    }

    /// An empty store in `namespace`.
    pub fn in_namespace(namespace: impl Into<String>) -> Self {
        Self {
            namespace: namespace.into(),
            state: Arc::new(Cell::new(State::default())),
        }
    }

    /// Every call fails with `Unavailable` while this is on.
    pub fn set_unavailable(&self, on: bool) {
        self.state.with(|s| s.unavailable = on);
    }

    /// An object that is not the dashboard's, as Argo CD or `kubectl` would have made it. An object of that
    /// kind and name that is there is replaced by it.
    pub fn seed_foreign(&self, kind: Kind, name: &str, spec: Value, how: Foreign) {
        self.state.with(|s| {
            let version = s.fresh_version(kind, name);
            let mut labels = BTreeMap::new();
            let mut annotations = BTreeMap::new();
            match how {
                Foreign::Unlabelled => {}
                Foreign::ArgoTracked => {
                    // The label is the dashboard's; the annotation makes the object GitOps's all the same.
                    labels.insert(MANAGED_BY_LABEL.to_owned(), MANAGED_BY_DASHBOARD.to_owned());
                    annotations.insert(
                        ARGO_TRACKING_ANNOTATION.to_owned(),
                        format!("app:agents.vymalo.com/{kind}:{}/{name}", self.namespace),
                    );
                }
            }
            s.objects.insert(
                (kind, name.to_owned()),
                Stored {
                    uid: format!("{kind}-{name}-{}", version.as_str()),
                    kind,
                    namespace: self.namespace.clone(),
                    name: name.to_owned(),
                    version,
                    generation: 1,
                    labels,
                    annotations,
                    spec,
                    status: None,
                    deleting: false,
                },
            );
        })
    }

    /// What a create that failed between its two writes leaves: a dashboard-owned `AgentConfig` named
    /// `name` and no `AgentService`.
    pub fn seed_orphan_config(&self, name: &str, spec: &Value) {
        self.state.with(|s| {
            s.write(&self.namespace, Kind::AgentConfig, name, spec);
        })
    }

    /// An object removed as an administrator would, with no precondition and whatever its finalizers.
    pub fn remove(&self, kind: Kind, name: &str) {
        self.state.with(|s| {
            s.objects.remove(&(kind, name.to_owned()));
            if kind == Kind::AgentService {
                s.finalized.remove(name);
            }
        })
    }

    /// The operator's finalizer is on the service `name`: a delete of it leaves it deleting until
    /// [`run_finalizer`](Self::run_finalizer).
    pub fn seed_finalizer(&self, name: &str) {
        self.state.with(|s| {
            if s.finalized.insert(name.to_owned()) {
                let version = s.fresh_version(Kind::AgentService, name);
                if let Some(service) = s.objects.get_mut(&(Kind::AgentService, name.to_owned())) {
                    service.version = version;
                }
            }
        })
    }

    /// The service `name` is being deleted by somebody else (`kubectl delete`): it has the finalizer and is deleting.
    pub fn seed_terminating(&self, name: &str) {
        self.seed_finalizer(name);
        self.state.with(|s| s.begin_deleting(name));
    }

    /// The finalizer on the service `name` ran: a service that was being deleted goes, the config stays.
    pub fn run_finalizer(&self, name: &str) {
        self.state.with(|s| {
            if s.finalized.remove(name) {
                let deleting = s
                    .get(Kind::AgentService, name)
                    .is_some_and(|service| service.deleting);
                if deleting {
                    s.objects.remove(&(Kind::AgentService, name.to_owned()));
                } else {
                    let version = s.fresh_version(Kind::AgentService, name);
                    if let Some(service) = s.objects.get_mut(&(Kind::AgentService, name.to_owned()))
                    {
                        service.version = version;
                    }
                }
            }
        })
    }

    /// The status the operator would have written.
    pub fn set_status(&self, kind: Kind, name: &str, status: Value) {
        self.state.with(|s| {
            let version = s.fresh_version(kind, name);
            if let Some(o) = s.objects.get_mut(&(kind, name.to_owned())) {
                o.status = Some(status);
                o.version = version;
            }
        })
    }

    /// An ExternalSecret that carries the offer label.
    pub fn offer(&self, secret: &str, key: &str, external_secret: &str) {
        self.state.with(|s| {
            s.offered.insert(OfferedSecret {
                secret: secret.to_owned(),
                key: Some(key.to_owned()),
                external_secret: external_secret.to_owned(),
            })
        });
    }

    /// An ExternalSecret that carries the offer label and fetches with `dataFrom`: the Secret is offered with
    /// no key listed.
    pub fn offer_any_key(&self, secret: &str, external_secret: &str) {
        self.state.with(|s| {
            s.offered.insert(OfferedSecret {
                secret: secret.to_owned(),
                key: None,
                external_secret: external_secret.to_owned(),
            })
        });
    }

    /// An ExternalSecret without the offer label: it exists and is not offered.
    pub fn decline(&self, secret: &str, key: &str, external_secret: &str) {
        self.state.with(|s| {
            s.declined.insert(OfferedSecret {
                secret: secret.to_owned(),
                key: Some(key.to_owned()),
                external_secret: external_secret.to_owned(),
            })
        });
    }

    /// An event about an object of the agent `agent`, as a backend would hold it.
    pub fn seed_event(&self, agent: &str, event: &EventSeed) {
        self.state.with(|s| {
            s.events.entry(agent.to_owned()).or_default().push((
                AgentEvent::new(
                    EventType::parse(&event.event_type),
                    &event.reason,
                    &event.message,
                    (&event.object_kind, &event.object_name),
                    event.count,
                    &event.first_seen,
                    &event.last_seen,
                ),
                event.object_uid.clone(),
            ))
        });
    }

    /// A Secret that holds `value` under `key`. Nothing in the store reads it.
    pub fn plant_secret_value(&self, secret: &str, key: &str, value: &str) {
        self.state.with(|s| {
            s.values
                .insert((secret.to_owned(), key.to_owned()), value.to_owned())
        });
    }
}

impl AgentObjects for MemoryObjects {
    async fn list_agents(&self) -> Result<Vec<Agent>, ObjectsError> {
        self.state.with(|s| {
            s.up()?;
            let names: Vec<String> = s
                .objects
                .keys()
                .filter(|(k, _)| *k == Kind::AgentService)
                .map(|(_, n)| n.clone())
                .collect();
            Ok(names.iter().filter_map(|n| s.agent(n)).collect())
        })
    }

    async fn get_agent(&self, name: &str) -> Result<Option<Agent>, ObjectsError> {
        self.state.with(|s| {
            s.up()?;
            Ok(s.agent(name))
        })
    }

    async fn put_agent(
        &self,
        draft: &AgentDraft,
        when: &Precondition,
    ) -> Result<Agent, ObjectsError> {
        self.state.with(|s| {
            s.up()?;
            let name = draft.name.as_str();

            let mut invalid = Vec::new();
            if !draft.service.is_object() {
                invalid.push(not_an_object(Kind::AgentService));
            }
            if !draft.config.is_object() {
                invalid.push(not_an_object(Kind::AgentConfig));
            }
            if draft.service.is_object() && config_name(&draft.service) != Some(name) {
                invalid.push(FieldError::new(
                    Kind::AgentService,
                    "spec.configRef.name",
                    format!("must be {name:?}: the config of an agent has the agent's name"),
                ));
            }
            if !invalid.is_empty() {
                return Err(ObjectsError::Invalid(invalid));
            }

            // Every refusal is decided here, before the first write: a refused write changes neither object.
            let service_in_place = s.get(Kind::AgentService, name).cloned();
            let config_in_place = s.get(Kind::AgentConfig, name).cloned();
            match when {
                Precondition::DoesNotExist => {
                    // A service that is being deleted is refused below, as `Deleting`.
                    if service_in_place.as_ref().is_some_and(|s| !s.deleting) {
                        return Err(ObjectsError::AlreadyExists {
                            kind: Kind::AgentService,
                            name: name.to_owned(),
                        });
                    }
                }
                Precondition::Matches(_) if service_in_place.is_none() => {
                    return Err(ObjectsError::NotFound {
                        kind: Kind::AgentService,
                        name: name.to_owned(),
                    });
                }
                Precondition::Matches(_) => {}
            }
            for object in service_in_place.iter().chain(&config_in_place) {
                if !object.owner().writable() {
                    return Err(ObjectsError::NotOwned {
                        kind: object.kind,
                        name: object.name.clone(),
                    });
                }
            }
            for object in service_in_place.iter().chain(&config_in_place) {
                if object.deleting {
                    return Err(ObjectsError::Deleting {
                        kind: object.kind,
                        name: object.name.clone(),
                    });
                }
            }
            let by = s.other_services_naming(name, name);
            if !by.is_empty() {
                return Err(ObjectsError::Referenced {
                    kind: Kind::AgentConfig,
                    name: name.to_owned(),
                    by,
                });
            }
            if let Precondition::Matches(etag) = when
                && s.agent(name).map(|a| a.etag()).as_ref() != Some(etag)
            {
                return Err(ObjectsError::PreconditionFailed);
            }

            s.write(&self.namespace, Kind::AgentConfig, name, &draft.config);
            s.write(&self.namespace, Kind::AgentService, name, &draft.service);
            s.agent(name)
                .ok_or_else(|| ObjectsError::Internal("an agent just written is not there".into()))
        })
    }

    async fn delete_agent(&self, name: &str, when: &ETag) -> Result<(), ObjectsError> {
        self.state.with(|s| {
            s.up()?;
            let Some(agent) = s.agent(name) else {
                return delete_orphan(s, name, when);
            };
            for object in std::iter::once(&agent.service).chain(&agent.config) {
                if !object.owner().writable() {
                    return Err(ObjectsError::NotOwned {
                        kind: object.kind,
                        name: object.name.clone(),
                    });
                }
            }
            if let Some(config) = &agent.config {
                let by = s.other_services_naming(&config.name, name);
                if !by.is_empty() {
                    return Err(ObjectsError::Referenced {
                        kind: Kind::AgentConfig,
                        name: config.name.clone(),
                        by,
                    });
                }
            }
            if *when != agent.etag() {
                return Err(ObjectsError::PreconditionFailed);
            }
            if s.finalized.contains(name) {
                // The operator's finalizer is on the service: it stays, deleting, and so does the config, which the
                // operator reads while it releases the compute and the store.
                s.begin_deleting(name);
                return Ok(());
            }
            s.objects.remove(&(Kind::AgentService, name.to_owned()));
            if let Some(config) = &agent.config {
                s.objects.remove(&(Kind::AgentConfig, config.name.clone()));
            }
            Ok(())
        })
    }

    async fn list_orphans(&self) -> Result<Vec<Stored>, ObjectsError> {
        self.state.with(|s| {
            s.up()?;
            Ok(s.orphans())
        })
    }

    async fn list_shared(&self, kind: SharedKind) -> Result<Vec<Stored>, ObjectsError> {
        self.state.with(|s| {
            s.up()?;
            Ok(s.objects
                .iter()
                .filter(|((k, _), _)| *k == kind.kind())
                .map(|(_, o)| o.clone())
                .collect())
        })
    }

    async fn get_shared(
        &self,
        kind: SharedKind,
        name: &str,
    ) -> Result<Option<Stored>, ObjectsError> {
        self.state.with(|s| {
            s.up()?;
            Ok(s.get(kind.kind(), name).cloned())
        })
    }

    async fn put_shared(
        &self,
        kind: SharedKind,
        draft: &SharedDraft,
        when: &Precondition,
    ) -> Result<Stored, ObjectsError> {
        self.state.with(|s| {
            s.up()?;
            let kind = kind.kind();
            if !draft.spec.is_object() {
                return Err(ObjectsError::Invalid(vec![not_an_object(kind)]));
            }
            let in_place = s.get(kind, &draft.name).cloned();
            match (when, &in_place) {
                (Precondition::DoesNotExist, Some(_)) => {
                    return Err(ObjectsError::AlreadyExists {
                        kind,
                        name: draft.name.clone(),
                    });
                }
                (Precondition::Matches(_), None) => {
                    return Err(ObjectsError::NotFound {
                        kind,
                        name: draft.name.clone(),
                    });
                }
                _ => {}
            }
            if let Some(object) = &in_place {
                if !object.owner().writable() {
                    return Err(ObjectsError::NotOwned {
                        kind,
                        name: draft.name.clone(),
                    });
                }
                if let Precondition::Matches(etag) = when
                    && *etag != object.etag()
                {
                    return Err(ObjectsError::PreconditionFailed);
                }
            }
            Ok(s.write(&self.namespace, kind, &draft.name, &draft.spec))
        })
    }

    async fn delete_shared(
        &self,
        kind: SharedKind,
        name: &str,
        when: &ETag,
    ) -> Result<(), ObjectsError> {
        self.state.with(|s| {
            s.up()?;
            let object =
                s.get(kind.kind(), name)
                    .cloned()
                    .ok_or_else(|| ObjectsError::NotFound {
                        kind: kind.kind(),
                        name: name.to_owned(),
                    })?;
            if !object.owner().writable() {
                return Err(ObjectsError::NotOwned {
                    kind: kind.kind(),
                    name: name.to_owned(),
                });
            }
            if *when != object.etag() {
                return Err(ObjectsError::PreconditionFailed);
            }
            let by = s.referenced_by(kind, name);
            if !by.is_empty() {
                return Err(ObjectsError::Referenced {
                    kind: kind.kind(),
                    name: name.to_owned(),
                    by,
                });
            }
            s.objects.remove(&(kind.kind(), name.to_owned()));
            Ok(())
        })
    }

    async fn offered_secrets(&self) -> Result<Vec<OfferedSecret>, ObjectsError> {
        self.state.with(|s| {
            s.up()?;
            Ok(s.offered.iter().cloned().collect())
        })
    }

    async fn agent_events(&self, name: &str) -> Result<AgentEvents, ObjectsError> {
        self.state.with(|s| {
            s.up()?;
            let Some(agent) = s.agent(name) else {
                return Err(ObjectsError::NotFound {
                    kind: Kind::AgentService,
                    name: name.to_owned(),
                });
            };
            let mut events = Vec::new();
            for (event, uid) in s.events.get(name).cloned().unwrap_or_default() {
                let current = match event.object.kind.as_str() {
                    "AgentService" => Some(agent.service.uid.as_str()),
                    "AgentConfig" => agent.config.as_ref().map(|c| c.uid.as_str()),
                    _ => None,
                };
                match (uid, current) {
                    // The event is about an object made again under the name: it is not this agent's.
                    (Some(seen), Some(now)) if seen != now => {}
                    (Some(_), Some(_)) => events.push(event.attributed(Attribution::Uid)),
                    _ => events.push(event),
                }
            }
            Ok(AgentEvents {
                events: crate::newest_first(events),
                incomplete: false,
            })
        })
    }

    async fn list_revisions(&self, service: &str) -> Result<Vec<Stored>, ObjectsError> {
        self.state.with(|s| {
            s.up()?;
            if s.get(Kind::AgentService, service).is_none() {
                return Err(ObjectsError::NotFound {
                    kind: Kind::AgentService,
                    name: service.to_owned(),
                });
            }
            Ok(crate::revisions_of(
                service,
                s.objects
                    .iter()
                    .filter(|((kind, _), _)| *kind == Kind::AgentRevision)
                    .map(|(_, o)| o.clone()),
            ))
        })
    }

    async fn get_revision(
        &self,
        service: &str,
        revision: &str,
    ) -> Result<Option<Stored>, ObjectsError> {
        self.state.with(|s| {
            s.up()?;
            Ok(s.get(Kind::AgentRevision, revision)
                .filter(|o| crate::is_revision_object(service, o))
                .cloned())
        })
    }
}

/// A delete of a name whose service is absent: the orphan config of that name, or nothing.
fn delete_orphan(s: &mut State, name: &str, when: &ETag) -> Result<(), ObjectsError> {
    let not_found = || ObjectsError::NotFound {
        kind: Kind::AgentService,
        name: name.to_owned(),
    };
    let config = s
        .get(Kind::AgentConfig, name)
        .cloned()
        .ok_or_else(not_found)?;
    if !config.owner().writable() {
        return Err(ObjectsError::NotOwned {
            kind: Kind::AgentConfig,
            name: name.to_owned(),
        });
    }
    let by = s.other_services_naming(name, "");
    if !by.is_empty() {
        return Err(ObjectsError::Referenced {
            kind: Kind::AgentConfig,
            name: name.to_owned(),
            by,
        });
    }
    if *when != config.etag() {
        return Err(ObjectsError::PreconditionFailed);
    }
    s.objects.remove(&(Kind::AgentConfig, name.to_owned()));
    Ok(())
}

impl ObjectsUnderTest for MemoryObjects {
    async fn seed_foreign(&self, kind: Kind, name: &str, spec: Value, how: Foreign) {
        Self::seed_foreign(self, kind, name, spec, how);
    }

    async fn seed_orphan_config(&self, name: &str, spec: Value) {
        Self::seed_orphan_config(self, name, &spec);
    }

    async fn seed_finalizer(&self, name: &str) {
        Self::seed_finalizer(self, name);
    }

    async fn seed_terminating(&self, name: &str) {
        Self::seed_terminating(self, name);
    }

    async fn run_finalizer(&self, name: &str) {
        Self::run_finalizer(self, name);
    }

    async fn set_status(&self, kind: Kind, name: &str, status: Value) {
        Self::set_status(self, kind, name, status);
    }

    async fn offer(&self, secret: &str, key: &str, external_secret: &str) {
        Self::offer(self, secret, key, external_secret);
    }

    async fn offer_any_key(&self, secret: &str, external_secret: &str) {
        Self::offer_any_key(self, secret, external_secret);
    }

    async fn decline(&self, secret: &str, key: &str, external_secret: &str) {
        Self::decline(self, secret, key, external_secret);
    }

    async fn plant_secret_value(&self, secret: &str, key: &str, value: &str) {
        Self::plant_secret_value(self, secret, key, value);
    }

    async fn seed_event(&self, agent: &str, event: &EventSeed) {
        Self::seed_event(self, agent, event);
    }

    async fn unreachable(&self) -> Option<Self> {
        let off = Self::in_namespace(self.namespace.clone());
        off.set_unavailable(true);
        Some(off)
    }
}
