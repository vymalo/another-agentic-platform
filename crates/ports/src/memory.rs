//! In-memory implementations of the traits. They pass their own conformance suites
//! (`tests/memory.rs`), serve the controller's unit tests, and are the reference a real provider is
//! read against. Cheap to clone: every clone is a handle on the same state.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use futures::StreamExt;
use futures::stream::BoxStream;
use tokio::sync::{broadcast, watch};

use crate::{
    AgentDirectory, Capabilities, DeleteOutcome, DirectoryEntry, DirectoryError, Endpoint,
    EnvValue, Issue, IssueReason, Phase, ReleaseOutcome, RuntimeError, RuntimeId, RuntimeProvider,
    RuntimeSpec, RuntimeStatus, StoreCapabilities, StoreError, StoreId, StoreKind,
    StoreProvisioner, StoreSpec, StoreState, StoreStatus, Surface, VolumeSource, cnpg_connection,
};

mod activator;
mod activity;
mod auth;
mod leader;
mod objects;
mod revision_activity;
mod route;

pub use activator::{
    Forwarded, MemoryCards, MemoryReleases, MemoryUpstream, MemoryWaker, Scripted, Sequence, Step,
    WakeScript,
};
pub use activity::MemoryActivity;
pub use auth::MemoryAuthenticator;
pub use leader::{MemoryElection, MemoryTimings};
pub use objects::MemoryObjects;
pub use revision_activity::MemoryRevisionActivity;
pub use route::MemoryRouteProvider;

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// The state of a fake: a `watch` channel used as a cell. The fakes are driven from synchronous setters and readers as
/// well as from the async methods of the port, so no async lock can hold their state; `send_modify` changes the value in
/// place from any thread, with no receiver and no wait, and no lock of std's is involved.
pub(crate) struct Cell<T>(watch::Sender<T>);

impl<T> Cell<T> {
    pub(crate) fn new(value: T) -> Self {
        Self(watch::Sender::new(value))
    }

    /// Runs `f` on the state and gives back what it returns. Never held across an await.
    #[allow(clippy::expect_used)] // `send_modify` calls its closure exactly once, so `out` is set
    pub(crate) fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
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

/// Every plain-text value a provider would write to its backend for `spec`: literal variables,
/// commands, arguments, file contents and names. **A secret reference is not plain text**: it is how
/// a secret travels, so its name and key are not in the result.
pub fn plain_text(spec: &RuntimeSpec) -> Vec<String> {
    let mut out = Vec::new();
    for w in &spec.workloads {
        out.push(w.name.clone());
        for c in std::iter::once(&w.container).chain(&w.sidecars) {
            out.push(c.image.clone());
            out.extend(c.command.iter().cloned());
            out.extend(c.args.iter().cloned());
            for e in &c.env {
                if let EnvValue::Literal(v) = &e.value {
                    out.push(v.clone());
                }
            }
            for m in &c.mounts {
                out.push(m.path.clone());
            }
        }
        for v in &w.volumes {
            out.push(v.name.clone());
            if let VolumeSource::SecretFile { file, .. } | VolumeSource::ExternalFile { file, .. } =
                &v.source
            {
                out.push(file.clone());
            }
        }
    }
    for f in &spec.file_sets {
        out.push(f.name.clone());
        for (path, content) in &f.files {
            out.push(path.clone());
            out.push(content.clone());
        }
    }
    out
}

fn persistent_volumes(spec: &RuntimeSpec) -> Vec<String> {
    let mut names = BTreeSet::new();
    for w in &spec.workloads {
        for v in &w.volumes {
            if matches!(v.source, VolumeSource::Persistent(_)) {
                names.insert(v.name.clone());
            }
        }
    }
    names.into_iter().collect()
}

// ---------------------------------------------------------------- runtime

struct RuntimeEntry {
    spec: RuntimeSpec,
    suspended: bool,
    forced: Option<(Phase, Vec<Issue>)>,
}

struct RuntimeState {
    runtimes: BTreeMap<RuntimeId, RuntimeEntry>,
    retained: BTreeMap<RuntimeId, i64>,
    now: Option<i64>,
    foreign: BTreeSet<RuntimeId>,
    unavailable: bool,
    can_suspend: bool,
}

struct RuntimeInner {
    state: Cell<RuntimeState>,
    changes: broadcast::Sender<RuntimeId>,
}

/// A [`RuntimeProvider`] that keeps the specs it is given. It is instantly ready.
#[derive(Clone)]
pub struct MemoryRuntime {
    inner: Arc<RuntimeInner>,
}

impl Default for MemoryRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryRuntime {
    /// An empty provider that can suspend.
    pub fn new() -> Self {
        let (changes, _) = broadcast::channel(256);
        Self {
            inner: Arc::new(RuntimeInner {
                state: Cell::new(RuntimeState {
                    runtimes: BTreeMap::new(),
                    retained: BTreeMap::new(),
                    now: None,
                    foreign: BTreeSet::new(),
                    unavailable: false,
                    can_suspend: true,
                }),
                changes,
            }),
        }
    }

    /// Fix the clock that stamps a retained delete (seconds since the Unix epoch); without it, the system's.
    pub fn set_now(&self, unix_seconds: i64) {
        self.inner.state.with(|s| s.now = Some(unix_seconds));
    }

    /// A provider without the `suspend` capability.
    pub fn without_suspend(self) -> Self {
        self.inner.state.with(|s| s.can_suspend = false);
        self
    }

    /// Every call fails with `Unavailable` while this is on.
    pub fn set_unavailable(&self, on: bool) {
        self.inner.state.with(|s| s.unavailable = on);
    }

    /// An object that is not ours holds the name of `id`: `ensure` changes nothing and reports
    /// `NameConflict` (the adoption guard).
    pub fn set_foreign(&self, id: &RuntimeId, foreign: bool) {
        self.inner.state.with(|s| {
            if foreign {
                s.foreign.insert(id.clone());
            } else {
                s.foreign.remove(id);
            }
        })
    }

    /// Report this phase and these issues for `id` instead of the computed ones, as a backend
    /// does when a pod crash-loops. `None` goes back to computing.
    pub fn force_status(&self, id: &RuntimeId, forced: Option<(Phase, Vec<Issue>)>) {
        self.inner.state.with(|s| {
            if let Some(e) = s.runtimes.get_mut(id) {
                e.forced = forced;
            }
        });
        let _ = self.inner.changes.send(id.clone());
    }

    /// The spec of the last `ensure` of `id`.
    pub fn spec(&self, id: &RuntimeId) -> Option<RuntimeSpec> {
        self.inner
            .state
            .with(|s| s.runtimes.get(id).map(|e| e.spec.clone()))
    }

    /// The ids that exist.
    pub fn ids(&self) -> Vec<RuntimeId> {
        self.inner
            .state
            .with(|s| s.runtimes.keys().cloned().collect())
    }

    fn status_of(s: &RuntimeState, id: &RuntimeId) -> RuntimeStatus {
        let Some(e) = s.runtimes.get(id) else {
            return RuntimeStatus::absent();
        };
        if let Some((phase, issues)) = &e.forced {
            return RuntimeStatus {
                phase: *phase,
                replicas: 0,
                issues: issues.clone(),
            };
        }
        if e.suspended {
            return RuntimeStatus {
                phase: Phase::Suspended,
                replicas: 0,
                issues: Vec::new(),
            };
        }
        RuntimeStatus {
            phase: Phase::Ready,
            replicas: e.spec.worker_replicas(),
            issues: Vec::new(),
        }
    }

    fn up(s: &RuntimeState) -> Result<(), RuntimeError> {
        if s.unavailable {
            return Err(RuntimeError::Unavailable(
                "the in-memory runtime is switched off".into(),
            ));
        }
        Ok(())
    }

    fn notify(&self, id: &RuntimeId) {
        // No subscriber is not a failure: a signal nobody waits for is dropped.
        let _ = self.inner.changes.send(id.clone());
    }
}

impl RuntimeProvider for MemoryRuntime {
    async fn revision_ids(
        &self,
        scope: &str,
        service: &str,
    ) -> Result<Vec<RuntimeId>, RuntimeError> {
        Ok(self
            .ids()
            .into_iter()
            .filter(|id| id.scope() == scope && crate::is_revision_of(service, id.name()))
            .collect())
    }

    async fn applied_digest(&self, id: &RuntimeId) -> Result<Option<String>, RuntimeError> {
        Ok(self.spec(id).map(|s| s.digest))
    }

    fn name(&self) -> &'static str {
        "memory"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            suspend: self.inner.state.with(|s| s.can_suspend),
        }
    }

    async fn ensure(
        &self,
        id: &RuntimeId,
        spec: &RuntimeSpec,
    ) -> Result<RuntimeStatus, RuntimeError> {
        spec.check()?;
        // `true` when the runtime changed: a name conflict changes nothing and signals nothing.
        let (status, changed) = self.inner.state.with(|s| {
            Self::up(s)?;
            if spec.suspend && !s.can_suspend {
                return Err(RuntimeError::Unsupported("suspend"));
            }
            if s.foreign.contains(id) {
                let mut status = Self::status_of(s, id);
                status.issues.push(Issue {
                    role: spec.workloads.first().map_or(crate::Role::All, |w| w.role),
                    reason: IssueReason::NameConflict,
                    message: format!(
                        "an object named {} exists and is not managed by the operator",
                        id.name()
                    ),
                });
                return Ok((status, false));
            }
            s.runtimes.insert(
                id.clone(),
                RuntimeEntry {
                    spec: spec.clone(),
                    suspended: spec.suspend,
                    forced: None,
                },
            );
            s.retained.remove(id);
            Ok((Self::status_of(s, id), true))
        })?;
        if changed {
            self.notify(id);
        }
        Ok(status)
    }

    async fn suspend(&self, id: &RuntimeId) -> Result<RuntimeStatus, RuntimeError> {
        let status = self.inner.state.with(|s| {
            Self::up(s)?;
            if !s.can_suspend {
                return Err(RuntimeError::Unsupported("suspend"));
            }
            let Some(e) = s.runtimes.get_mut(id) else {
                return Err(RuntimeError::NotFound(id.clone()));
            };
            e.suspended = true;
            Ok(Self::status_of(s, id))
        })?;
        self.notify(id);
        Ok(status)
    }

    async fn resume(&self, id: &RuntimeId) -> Result<RuntimeStatus, RuntimeError> {
        let status = self.inner.state.with(|s| {
            Self::up(s)?;
            if !s.can_suspend {
                return Err(RuntimeError::Unsupported("resume"));
            }
            let Some(e) = s.runtimes.get_mut(id) else {
                return Err(RuntimeError::NotFound(id.clone()));
            };
            e.suspended = false;
            Ok(Self::status_of(s, id))
        })?;
        self.notify(id);
        Ok(status)
    }

    async fn delete(
        &self,
        id: &RuntimeId,
        present: crate::DeletionPolicy,
    ) -> Result<DeleteOutcome, RuntimeError> {
        let outcome = self.inner.state.with(|s| {
            Self::up(s)?;
            Ok(match s.runtimes.remove(id) {
                None => DeleteOutcome::default(),
                Some(e) => {
                    // Dropped only if the remembered policy and the present one both say `Delete`.
                    let retained_volumes = match (e.spec.deletion, present) {
                        (crate::DeletionPolicy::Delete, crate::DeletionPolicy::Delete) => {
                            Vec::new()
                        }
                        _ => persistent_volumes(&e.spec),
                    };
                    if !retained_volumes.is_empty() {
                        let now = s.now.unwrap_or_else(unix_now);
                        s.retained.insert(id.clone(), now);
                    }
                    DeleteOutcome {
                        existed: true,
                        retained_volumes,
                    }
                }
            })
        })?;
        if outcome.existed {
            self.notify(id);
        }
        Ok(outcome)
    }

    async fn retained_volumes(
        &self,
        scope: &str,
    ) -> Result<Vec<crate::RetainedVolumes>, RuntimeError> {
        self.inner.state.with(|s| {
            Self::up(s)?;
            Ok(s.retained
                .iter()
                .filter(|(id, _)| id.scope() == scope && !s.runtimes.contains_key(*id))
                .map(|(id, at)| crate::RetainedVolumes {
                    id: id.clone(),
                    retained_at: *at,
                })
                .collect())
        })
    }

    async fn purge_volumes(&self, id: &RuntimeId) -> Result<DeleteOutcome, RuntimeError> {
        self.inner.state.with(|s| {
            Self::up(s)?;
            if s.runtimes.contains_key(id) {
                return Ok(DeleteOutcome::default());
            }
            Ok(DeleteOutcome {
                existed: s.retained.remove(id).is_some(),
                retained_volumes: Vec::new(),
            })
        })
    }

    async fn status(&self, id: &RuntimeId) -> Result<RuntimeStatus, RuntimeError> {
        self.inner.state.with(|s| {
            Self::up(s)?;
            Ok(Self::status_of(s, id))
        })
    }

    async fn endpoint(&self, id: &RuntimeId, surface: Surface) -> Result<Endpoint, RuntimeError> {
        self.inner.state.with(|s| {
            Self::up(s)?;
            // A service's public name is the front of its default revision's workload (`Network::front`): the name has no
            // workload of its own, and the Service answers for the revision that fronts it.
            let Some(e) = s.runtimes.get(id).or_else(|| {
                s.runtimes
                    .iter()
                    .find(|(rid, e)| {
                        rid.scope() == id.scope()
                            && e.spec.network.front.as_deref() == Some(id.name())
                    })
                    .map(|(_, e)| e)
            }) else {
                return Err(RuntimeError::NotFound(id.clone()));
            };
            let base = format!(
                "http://{}.{}.svc:{}/",
                id.name(),
                id.scope(),
                e.spec.network.port
            );
            let card = e
                .spec
                .network
                .card_path
                .as_deref()
                .unwrap_or(crate::DEFAULT_AGENT_CARD_PATH);
            Ok(Endpoint {
                url: match surface {
                    Surface::A2a => base,
                    Surface::AgentCard => format!("{base}{}", card.trim_start_matches('/')),
                },
            })
        })
    }

    fn watch(&self) -> BoxStream<'static, RuntimeId> {
        let rx = self.inner.changes.subscribe();
        futures::stream::unfold(rx, |mut rx| async move {
            loop {
                match rx.recv().await {
                    Ok(id) => return Some((id, rx)),
                    // Missed signals are fine: a signal is never the truth.
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => return None,
                }
            }
        })
        .boxed()
    }
}

impl crate::testkit::RuntimeUnderTest for MemoryRuntime {
    async fn materialised(&self, id: &RuntimeId) -> Vec<String> {
        self.inner.state.with(|s| {
            s.runtimes
                .get(id)
                .map(|e| plain_text(&e.spec))
                .unwrap_or_default()
        })
    }
}

// ------------------------------------------------------------------ store

struct StoreInner {
    stores: BTreeMap<StoreId, StoreSpec>,
    retained: BTreeMap<StoreId, i64>,
    now: Option<i64>,
    can_cnpg: bool,
    cnpg_installed: bool,
    cluster_ready: bool,
}

/// A [`StoreProvisioner`] that keeps the specs it is given. A cluster is ready at once.
#[derive(Clone)]
pub struct MemoryStore {
    state: Arc<Cell<StoreInner>>,
}

impl Default for MemoryStore {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryStore {
    /// An empty provisioner that serves both kinds.
    pub fn new() -> Self {
        Self {
            state: Arc::new(Cell::new(StoreInner {
                stores: BTreeMap::new(),
                retained: BTreeMap::new(),
                now: None,
                can_cnpg: true,
                cnpg_installed: true,
                cluster_ready: true,
            })),
        }
    }

    /// Fix the clock that stamps a retained release (seconds since the Unix epoch); without it, the system's.
    pub fn set_now(&self, unix_seconds: i64) {
        self.state.with(|s| s.now = Some(unix_seconds));
    }

    /// A provisioner that serves the Secret kind only.
    pub fn without_cnpg(self) -> Self {
        self.state.with(|s| s.can_cnpg = false);
        self
    }

    /// Whether the CloudNativePG API is there: without it `ensure` of a cluster is `NotInstalled`.
    pub fn set_cnpg_installed(&self, installed: bool) {
        self.state.with(|s| s.cnpg_installed = installed);
    }

    /// Whether a cluster reports ready.
    pub fn set_cluster_ready(&self, ready: bool) {
        self.state.with(|s| s.cluster_ready = ready);
    }

    /// The spec of the last `ensure` of `id`.
    pub fn spec(&self, id: &StoreId) -> Option<StoreSpec> {
        self.state.with(|s| s.stores.get(id).cloned())
    }
}

impl StoreProvisioner for MemoryStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities {
            cnpg: self.state.with(|s| s.can_cnpg),
            shared_postgres: true,
        }
    }

    async fn ensure(&self, id: &StoreId, spec: &StoreSpec) -> Result<StoreStatus, StoreError> {
        spec.check()?;
        self.state.with(|s| {
            let status = match &spec.kind {
                StoreKind::Secret(secret) => StoreStatus {
                    state: StoreState::SecretReferenced,
                    connection: secret.clone(),
                },
                StoreKind::SharedPostgres(shared) => StoreStatus {
                    state: StoreState::DatabaseReady,
                    connection: shared.secret.clone(),
                },
                StoreKind::CnpgRef(r) => {
                    if !s.can_cnpg {
                        return Err(StoreError::Unsupported("a CloudNativePG reference"));
                    }
                    if !s.cnpg_installed {
                        return Err(StoreError::NotInstalled {
                            what: "CloudNativePG",
                        });
                    }
                    StoreStatus {
                        state: if s.cluster_ready {
                            StoreState::ClusterReady
                        } else {
                            StoreState::ClusterNotReady
                        },
                        connection: r.secret.clone(),
                    }
                }
                StoreKind::Cnpg(_) => {
                    if !s.can_cnpg {
                        return Err(StoreError::Unsupported("a CloudNativePG cluster"));
                    }
                    if !s.cnpg_installed {
                        return Err(StoreError::NotInstalled {
                            what: "CloudNativePG",
                        });
                    }
                    StoreStatus {
                        state: if s.cluster_ready {
                            StoreState::ClusterReady
                        } else {
                            StoreState::ClusterNotReady
                        },
                        connection: cnpg_connection(id.name()),
                    }
                }
            };
            s.retained.remove(id);
            s.stores.insert(id.clone(), spec.clone());
            Ok(status)
        })
    }

    async fn release(
        &self,
        id: &StoreId,
        present: crate::DeletionPolicy,
    ) -> Result<ReleaseOutcome, StoreError> {
        self.state.with(|s| {
            let now = s.now.unwrap_or_else(unix_now);
            Ok(match s.stores.remove(id) {
                None => ReleaseOutcome::default(),
                Some(spec) => {
                    // Only an operator-owned cluster holds data of ours.
                    let holds_data =
                        matches!(spec.kind, StoreKind::Cnpg(_) | StoreKind::SharedPostgres(_))
                            || matches!(&spec.kind, StoreKind::CnpgRef(r) if r.database.is_none());
                    // Dropped only if the remembered policy and the present one both say `Delete`.
                    let retained = holds_data
                        && (spec.deletion == crate::DeletionPolicy::Retain
                            || present == crate::DeletionPolicy::Retain);
                    if retained {
                        s.retained.insert(id.clone(), now);
                    }
                    ReleaseOutcome {
                        existed: true,
                        retained,
                    }
                }
            })
        })
    }

    async fn retained(&self, scope: &str) -> Result<Vec<crate::RetainedStore>, StoreError> {
        self.state.with(|s| {
            Ok(s.retained
                .iter()
                .filter(|(id, _)| id.scope() == scope && !s.stores.contains_key(*id))
                .map(|(id, at)| crate::RetainedStore {
                    id: id.clone(),
                    retained_at: *at,
                })
                .collect())
        })
    }

    async fn purge(&self, id: &StoreId) -> Result<ReleaseOutcome, StoreError> {
        self.state.with(|s| {
            if s.stores.contains_key(id) {
                return Ok(ReleaseOutcome::default());
            }
            Ok(ReleaseOutcome {
                existed: s.retained.remove(id).is_some(),
                retained: false,
            })
        })
    }
}

impl crate::testkit::StoreUnderTest for MemoryStore {
    async fn materialised(&self, id: &StoreId) -> Vec<String> {
        // A store writes references and sizes; a cluster's name is the only plain text.
        self.state.with(|s| {
            s.stores
                .get(id)
                .map(|spec| match &spec.kind {
                    StoreKind::Secret(_) | StoreKind::CnpgRef(_) => Vec::new(),
                    StoreKind::SharedPostgres(_) => vec![id.name().to_owned()],
                    StoreKind::Cnpg(c) => {
                        let mut v = vec![format!("{}-db", id.name()), c.size.clone()];
                        v.extend(c.storage_class.clone());
                        v
                    }
                })
                .unwrap_or_default()
        })
    }
}

// -------------------------------------------------------------- directory

struct DirectoryInner {
    entries: BTreeMap<(String, String), DirectoryEntry>,
    ready: bool,
}

/// An [`AgentDirectory`] over entries it is given.
#[derive(Clone)]
pub struct MemoryDirectory {
    inner: Arc<Cell<DirectoryInner>>,
}

impl Default for MemoryDirectory {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryDirectory {
    /// An empty, ready directory.
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Cell::new(DirectoryInner {
                entries: BTreeMap::new(),
                ready: true,
            })),
        }
    }

    /// Whether the directory has synced: before it has, reads fail with `NotReady`.
    pub fn set_ready(&self, ready: bool) {
        self.inner.with(|s| s.ready = ready);
    }

    /// Add or replace an entry.
    pub fn put(&self, entry: DirectoryEntry) {
        self.inner.with(|s| {
            s.entries
                .insert((entry.scope.clone(), entry.name.clone()), entry)
        });
    }

    /// Remove an entry.
    pub fn remove(&self, scope: &str, name: &str) {
        self.inner
            .with(|s| s.entries.remove(&(scope.to_owned(), name.to_owned())));
    }
}

impl AgentDirectory for MemoryDirectory {
    async fn list(&self) -> Result<Vec<DirectoryEntry>, DirectoryError> {
        self.inner.with(|s| {
            if !s.ready {
                return Err(DirectoryError::NotReady);
            }
            Ok(s.entries.values().cloned().collect())
        })
    }

    async fn get(&self, scope: &str, name: &str) -> Result<Option<DirectoryEntry>, DirectoryError> {
        self.inner.with(|s| {
            if !s.ready {
                return Err(DirectoryError::NotReady);
            }
            Ok(s.entries.get(&(scope.to_owned(), name.to_owned())).cloned())
        })
    }
}

impl crate::testkit::DirectoryUnderTest for MemoryDirectory {
    async fn put(&self, entry: DirectoryEntry) {
        Self::put(self, entry);
    }

    async fn remove(&self, scope: &str, name: &str) {
        Self::remove(self, scope, name);
    }
}
