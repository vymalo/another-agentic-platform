//! What a reconciler is given.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use aap_api::{AgentRoute, AgentService};
use aap_ports::{
    Classify, ErrorClass, GithubAppSource, NoGithubAppSource, NoRevisionActivity, OwnerHandle,
    RevisionActivity,
};
use aap_trace::Tracer;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;
use kube::Client;
use kube::runtime::controller::Action;
use kube::runtime::events::{Recorder, Reporter};
use kube::runtime::reflector::Store;

use crate::cell::Cell;
use crate::metrics::Metrics;
use crate::options::Options;

/// The finalizer of an `AgentService` (§59a, "Finalizer and deletion").
pub const FINALIZER: &str = "agents.vymalo.com/runtime";

/// The field manager of everything the controller applies: the status of both kinds.
pub const FIELD_MANAGER: &str = "aap-operator";

/// How the controller gets the opaque `OwnerHandle` of the object it reconciles. The handle's
/// encoding is the runtime provider's (`aap_runtime_kubernetes::owner_handle` for the Kubernetes
/// one), so the composition root, which knows both, passes the function: the controller never looks
/// inside a handle and has no dependency on a provider.
pub type OwnerOf = Arc<dyn Fn(&AgentService) -> OwnerHandle + Send + Sync>;

/// The time of a pass. A function so a test can fix it.
pub type Clock = Arc<dyn Fn() -> Time + Send + Sync>;

/// The real clock.
pub fn system_clock() -> Clock {
    Arc::new(|| Time(k8s_openapi::jiff::Timestamp::now()))
}

/// Consecutive failures of each object, for the back-off of the error policy.
#[derive(Debug, Default)]
pub(crate) struct Retries {
    failures: Cell<HashMap<String, u32>>,
}

impl Retries {
    /// Count one more failure of `key` and say how many in a row there have been.
    pub(crate) fn failed(&self, key: &str) -> u32 {
        self.failures.with(|map| {
            let n = map.entry(key.to_owned()).or_insert(0);
            *n = n.saturating_add(1);
            *n
        })
    }

    /// A pass succeeded.
    pub(crate) fn succeeded(&self, key: &str) {
        self.failures.with(|map| _ = map.remove(key));
    }
}

/// How long to wait after the `attempt`th failure in a row with an error of this class.
///
/// * `Transient` and `Conflict`: 5 s, doubling, at most 5 minutes (the API server or the backend
///   is the next thing to change, so look soon, and not in a storm).
/// * `NotFound`: 5 s. Something we expected is not there yet.
/// * `Internal`: 30 s, doubling, at most 10 minutes: a bug or the operator's own RBAC, which a person
///   fixes, and retrying fast only fills the log.
/// * `Invalid`, `Unsupported`: the same input never succeeds, so wait for the object to change, with
///   a long timer as the only other way out.
pub fn backoff(class: ErrorClass, attempt: u32) -> Duration {
    let doubled = |base: u64, cap: u64| {
        Duration::from_secs(
            base.saturating_mul(1u64 << attempt.saturating_sub(1).min(20))
                .min(cap),
        )
    };
    match class {
        ErrorClass::Transient | ErrorClass::Conflict => doubled(5, 300),
        ErrorClass::NotFound => Duration::from_secs(5),
        ErrorClass::Internal => doubled(30, 600),
        _ => Duration::from_secs(600),
    }
}

/// What the `AgentService` reconciler needs: the API, the two providers, and the settings.
///
/// Generic over the providers (AD-020): the controller never names a provider type.
pub struct Context<R, S> {
    pub(crate) client: Client,
    pub(crate) runtime: R,
    pub(crate) store: S,
    pub(crate) owner: OwnerOf,
    pub(crate) options: Options,
    pub(crate) metrics: Arc<Metrics>,
    pub(crate) recorder: Recorder,
    pub(crate) clock: Clock,
    pub(crate) retries: Retries,
    pub(crate) tracer: Tracer,
    pub(crate) sleepers: Arc<crate::Sleepers>,
    pub(crate) revision_activity: Arc<dyn RevisionActivity>,
    /// Where the App of an agent whose config says `github.identity` is found (ADR 0131). The default finds none.
    pub(crate) github_apps: Arc<dyn GithubAppSource>,
    /// The drain is on: a source was set. A draining revision is then kept up, and looked at sooner.
    pub(crate) drain: bool,
    /// The cache of the namespace's `AgentRoute`s, when the operator runs a route provider (AD-090): what
    /// `status.routes` is read from. None: no route is listed.
    pub(crate) routes: Option<Store<AgentRoute>>,
}

impl<R, S> Context<R, S> {
    /// A context with the real clock and a fresh set of counters.
    pub fn new(client: Client, runtime: R, store: S, owner: OwnerOf, options: Options) -> Self {
        let recorder = Recorder::new(
            client.clone(),
            Reporter {
                controller: FIELD_MANAGER.to_owned(),
                instance: options.instance.clone(),
            },
        );
        Self {
            client,
            runtime,
            store,
            owner,
            options,
            metrics: Arc::new(Metrics::new()),
            recorder,
            clock: system_clock(),
            retries: Retries::default(),
            tracer: Tracer::off(),
            sleepers: Arc::new(crate::Sleepers::default()),
            revision_activity: Arc::new(NoRevisionActivity),
            github_apps: Arc::new(NoGithubAppSource),
            drain: false,
            routes: None,
        }
    }

    /// Ask `source` whether a draining revision has open runs (R4b), and **turn the drain on**: a draining revision is kept
    /// at one ready replica at least, so that it can answer, and the service is looked at again soon while one drains.
    /// The default has no answer and the drain is off, so no revision is retired and none is woken.
    #[must_use]
    pub fn with_revision_activity(mut self, source: Arc<dyn RevisionActivity>) -> Self {
        self.revision_activity = source;
        self.drain = true;
        self
    }

    /// List in `status.routes` the routes `routes` holds that name the service (AD-090). Off by default: the status has no
    /// `routes`.
    #[must_use]
    pub fn with_routes(mut self, routes: Store<AgentRoute>) -> Self {
        self.routes = Some(routes);
        self
    }

    /// The names of the routes of `namespace` that name the agent `agent`, sorted.
    pub(crate) fn routes_naming(&self, namespace: &str, agent: &str) -> Vec<String> {
        self.routes
            .as_ref()
            .map(|routes| crate::route::routes_naming(routes, namespace, agent))
            .unwrap_or_default()
    }

    /// Find the App of an agent that asks for a GitHub identity (`github.identity`) in `source`.
    #[must_use]
    pub fn with_github_apps(mut self, source: Arc<dyn GithubAppSource>) -> Self {
        self.github_apps = source;
        self
    }

    /// Share the idle loop's proposals (AD-058, P3a-1): its marks are what this reconcile turns into `status.sleep`, and
    /// the one place it forgets them. Who is asleep is the object's status, not this.
    #[must_use]
    pub fn with_sleepers(mut self, sleepers: Arc<crate::Sleepers>) -> Self {
        self.sleepers = sleepers;
        self
    }

    /// Make a span of every pass with `tracer` (K5). Off by default.
    #[must_use]
    pub fn with_tracer(mut self, tracer: Tracer) -> Self {
        self.tracer = tracer;
        self
    }

    /// Count into `metrics` instead of a private set.
    #[must_use]
    pub fn with_metrics(mut self, metrics: Arc<Metrics>) -> Self {
        self.metrics = metrics;
        self
    }

    /// Take the time from `clock`.
    #[must_use]
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    /// The counters.
    pub fn metrics(&self) -> &Arc<Metrics> {
        &self.metrics
    }
}

/// What the `AgentConfig` reconciler needs.
pub struct ConfigContext {
    pub(crate) client: Client,
    pub(crate) metrics: Arc<Metrics>,
    pub(crate) clock: Clock,
    pub(crate) retries: Retries,
    pub(crate) pass_timeout: Duration,
    pub(crate) tracer: Tracer,
}

impl ConfigContext {
    /// A context with the real clock and the default limit on a pass.
    pub fn new(client: Client, metrics: Arc<Metrics>) -> Self {
        Self {
            client,
            metrics,
            clock: system_clock(),
            retries: Retries::default(),
            pass_timeout: crate::options::PASS_TIMEOUT,
            tracer: Tracer::off(),
        }
    }

    /// Make a span of every pass with `tracer` (K5). Off by default.
    #[must_use]
    pub fn with_tracer(mut self, tracer: Tracer) -> Self {
        self.tracer = tracer;
        self
    }

    /// Cut a pass short after `limit` ([`Options::pass_timeout`](crate::Options::pass_timeout) for the
    /// services).
    #[must_use]
    pub fn with_pass_timeout(mut self, limit: Duration) -> Self {
        self.pass_timeout = limit;
        self
    }

    /// Take the time from `clock`.
    #[must_use]
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }
}

/// The action for a failed pass, and the book-keeping that goes with it.
pub(crate) fn failed(
    controller: &'static str,
    key: &str,
    retries: &Retries,
    metrics: &Metrics,
    err: &(impl Classify + std::fmt::Display),
) -> Action {
    let class = err.class();
    let attempt = retries.failed(key);
    let wait = backoff(class, attempt);
    metrics.inc(
        crate::metrics::name::RECONCILES,
        &[("controller", controller), ("result", "error")],
    );
    metrics.inc(
        crate::metrics::name::ERRORS,
        &[
            ("controller", controller),
            ("class", crate::error::class_label(class)),
        ],
    );
    if class == ErrorClass::Conflict {
        // A lost race (a pass on a stale cache) is expected when objects change in bursts, and the
        // change that beat us is already on its way as a watch event.
        tracing::info!(controller, object = key, attempt, retry_in = ?wait, "reconcile lost a race: {err}");
    } else {
        tracing::warn!(controller, object = key, class = ?class, attempt, retry_in = ?wait, "reconcile failed: {err}");
    }
    Action::requeue(wait)
}
