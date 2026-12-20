//! `operator run`: the composition root. The controllers are generic over a runtime provider and a
//! store provisioner (AD-020); this is the one place that names the types.
//!
//! Every setting comes from one configuration file (ANR-962, AD-064), read and validated by [`crate::config`] before this
//! module runs. `POD_NAME`, `POD_NAMESPACE` and `HOSTNAME` are still the environment's: they are the downward API's
//! identity of this replica, not settings of a deployment.

use anyhow::Result;

/// The election this replica runs in (K7a), as `run` composed it.
#[cfg(feature = "runtime-kubernetes")]
#[derive(Clone, Debug)]
pub struct LeaderSettings {
    /// The namespace of the Lease.
    pub namespace: String,
    /// The name of the Lease.
    pub name: String,
    /// What this replica writes as the lease's `holderIdentity`.
    pub candidate: aap_ports::CandidateId,
    /// The lease, the renewal and the retry.
    pub timings: aap_leader_kubernetes::Timings,
}

/// The name of this pod, for the `reportingInstance` of the Events and the lease's `holderIdentity`: `POD_NAME`, which the
/// chart sets from the downward API. Not a setting of the configuration file: two replicas with the same identity would
/// renew each other's lease, which is no election at all.
#[cfg(feature = "runtime-kubernetes")]
fn instance() -> Option<String> {
    std::env::var("POD_NAME")
        .ok()
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
}

/// The identity this replica writes as the lease's holder (K7a): `POD_NAME`, else `HOSTNAME`, else a refusal.
#[cfg(feature = "runtime-kubernetes")]
fn candidate_id(instance: Option<&str>, hostname: Option<&str>) -> Result<aap_ports::CandidateId> {
    let name = instance
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .or_else(|| hostname.map(str::trim).filter(|name| !name.is_empty()));
    match name {
        Some(name) => Ok(aap_ports::CandidateId::new(name)),
        None => anyhow::bail!(
            "leaderElection.enabled is set, and neither POD_NAME nor HOSTNAME names this replica: the Lease's holderIdentity would be empty, and two replicas would look like one"
        ),
    }
}

/// `HOSTNAME`, if the environment has one.
#[cfg(feature = "runtime-kubernetes")]
fn hostname() -> Option<String> {
    std::env::var("HOSTNAME").ok()
}

// What `run` composes needs a runtime provider; without one the settings are parsed and unused.
#[cfg(feature = "runtime-kubernetes")]
impl crate::config::Settings {
    /// The election this replica is a candidate of (K7a), from the file's `leaderElection` block: off is `None` and the
    /// operator is an [`AlwaysLeader`](aap_ports::AlwaysLeader); on, the namespace is the block's, else the **primary**
    /// (the first of `watch.namespaces`, where the operator's `Role` is), and the holder identity is `POD_NAME`, else
    /// `HOSTNAME`.
    ///
    /// # Errors
    ///
    /// The file was validated already; this refuses only a replica that cannot name itself.
    fn leader_election(&self) -> Result<Option<LeaderSettings>> {
        if !self.leader.enabled {
            return Ok(None);
        }
        let namespace = self
            .leader
            .namespace
            .clone()
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "leaderElection.enabled is set and leaderElection.namespace names no namespace, and watch.namespaces names none either: the Lease needs the namespace the operator's Role is in"
                )
            })?;
        let timings = aap_leader_kubernetes::Timings {
            lease: std::time::Duration::from_secs(self.leader.lease_secs),
            renew: std::time::Duration::from_secs(self.leader.renew_secs),
            retry: std::time::Duration::from_secs(self.leader.retry_secs),
        };
        timings
            .check()
            .map_err(|why| anyhow::anyhow!("leaderElection: {why}"))?;
        let candidate = candidate_id(instance().as_deref(), hostname().as_deref())?;
        Ok(Some(LeaderSettings {
            namespace,
            name: self.leader.name.clone(),
            candidate,
            timings,
        }))
    }

    /// What the controllers are told, from the file.
    fn options(
        &self,
        registry: bool,
        registry_full: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> aap_controller::Options {
        aap_controller::Options {
            watch_namespaces: self.namespaces.clone(),
            registry: if registry {
                aap_controller::RegistryMode::Enabled
            } else {
                aap_controller::RegistryMode::Disabled
            },
            registry_full,
            resync: aap_controller::Resync {
                settled: self.reconcile.resync,
                pending: self.reconcile.resync_pending,
                ..aap_controller::Resync::default()
            },
            concurrency: self.reconcile.concurrency,
            pass_timeout: self.reconcile.timeout,
            instance: instance(),
            default_agent_image: self.defaults.agent_image.clone(),
            agent_runtime_class: self.defaults.agent_runtime_class.clone(),
            run_pods: self.run_pods.clone(),
            cache_claims: self.defaults.cache_allowed_claims.iter().cloned().collect(),
            max_access_tier: self.defaults.max_access_tier,
            revisions_keep: self.revisions_keep,
            retention: aap_controller::Retention {
                after_delete: (self.retention_after_delete_days > 0).then(|| {
                    std::time::Duration::from_secs(
                        self.retention_after_delete_days
                            .saturating_mul(24 * 60 * 60),
                    )
                }),
                ..aap_controller::Retention::default()
            },
            probe: aap_controller::Probe {
                enabled: self.tool_probe.enabled,
                timeout: self.tool_probe.timeout,
            },
            // What the agents' specs carry for the activity listener (ANR-1030b); `None` while `activity.enabled` is off.
            activity: self.activity.externals.clone(),
            sleep_poll: aap_controller::DEFAULT_POLL,
            // The activator that fronts sleeping agents (AD-058 P3a-2, AD-087): the file's `activator.labels`, which
            // `activity.enabled` requires, so no agent sleeps without something to wake it.
            activator: self
                .activator
                .as_ref()
                .map(|activator| aap_controller::Activator {
                    selector: aap_ports::Selector {
                        match_labels: activator.labels.clone(),
                        match_expressions: Vec::new(),
                    },
                }),
        }
    }
}

/// The HTTP activity source (AD-058 P2c), or `None` while `activity.enabled` is off. **Fail closed**: enabled, the bearer is
/// read now and a reference that gives nothing (a missing or unreadable file, an empty or unset variable, a blank text) is an
/// error at start, never a source that asks with no bearer. `--check` does not come here: it holds only the reference's shape.
///
/// # Errors
///
/// The bearer cannot be read or is blank, or the HTTP client cannot be built.
pub fn activity_source(
    activity: &crate::config::Activity,
) -> anyhow::Result<Option<aap_activity_http::HttpActivity>> {
    use aap_trace_otlp::SecretRef;
    use anyhow::Context;
    if !activity.enabled {
        if activity.token.is_some() {
            tracing::warn!(
                "activity.token is set but activity.enabled is not: no agent is asked about its work"
            );
        }
        return Ok(None);
    }
    let reference = activity
        .token
        .as_ref()
        .context("activity.token: required while activity.enabled is true: the agents refuse a request with no bearer")?;
    let refused = |why: String| {
        anyhow::Error::new(crate::config::ReferenceRefused(format!(
            "activity.token {reference:?}: {why}"
        )))
    };
    let text = match reference {
        SecretRef::File(path) => std::fs::read_to_string(path)
            .map_err(|e| refused(format!("the file cannot be read ({})", e.kind())))?,
        SecretRef::Env(name) => {
            std::env::var(name).map_err(|_| refused("the variable is not set".to_owned()))?
        }
    };
    // Validate the bearer at start (the source below asks for it again at each poll); the value is not kept here.
    aap_activity_http::Token::new(&text).map_err(|_| refused("the bearer is empty".to_owned()))?;
    // An agent splits `ACTIVITY_BEARER_TOKENS` on commas: a bearer with one would never match any of its pieces.
    if text.trim().contains(',') {
        return Err(refused(
            "the bearer contains a comma: an agent splits its list of bearers on commas".to_owned(),
        ));
    }
    // The bearer is re-read when its file changes (ANR-1192): a rotated Secret needs no restart. Seeded with the text
    // validated here, so a file that vanishes before the first poll still answers.
    let live = std::sync::Arc::new(crate::token::TokenFile::new(reference.clone()));
    live.seed(&text);
    let asked = std::sync::Arc::clone(&live);
    let source =
        aap_activity_http::HttpActivity::in_cluster(activity.port, activity.timeout, None)?
            // `activity.enabled` requires the activator, which holds the service's name: the poll asks `<name>-direct`.
            .direct_polls()
            .with_token_source(move || {
                asked
                    .get()
                    .and_then(|text| aap_activity_http::Token::new(&text).ok())
            });
    Ok(Some(source))
}

/// The store provisioner of this build: with `store-cnpg`, the one that makes a CloudNativePG cluster and
/// also serves a referenced Secret (it passes the whole suite of `aap-ports`, so the controller sees one
/// type); without it, referenced Secrets alone, and a cluster is refused as not installed. Either is wrapped by the shared
/// PostgreSQL store (AD-024, amended): with `sharedPostgres` in the file it makes a database and a role of their own for a service
/// that asks, and without it that kind is refused as one this operator cannot make.
#[cfg(all(feature = "runtime-kubernetes", feature = "store-cnpg"))]
fn inner_store(client: &kube::Client) -> aap_store_cnpg::CnpgStore {
    aap_store_cnpg::CnpgStore::new(client.clone())
}

#[cfg(all(feature = "runtime-kubernetes", not(feature = "store-cnpg")))]
fn inner_store(_client: &kube::Client) -> aap_store_secret::SecretStore {
    aap_store_secret::SecretStore::new()
}

#[cfg(feature = "runtime-kubernetes")]
type Store = aap_store_postgres::SharedPostgresStore<
    InnerStore,
    aap_store_postgres::PgAdmin,
    aap_store_postgres::KubeSecrets,
>;

#[cfg(all(feature = "runtime-kubernetes", feature = "store-cnpg"))]
type InnerStore = aap_store_cnpg::CnpgStore;

#[cfg(all(feature = "runtime-kubernetes", not(feature = "store-cnpg")))]
type InnerStore = aap_store_secret::SecretStore;

#[cfg(feature = "runtime-kubernetes")]
fn store(client: &kube::Client, shared: Option<&crate::config::SharedPostgres>) -> Store {
    let inner = inner_store(client);
    match shared {
        None => Store::without_cluster(inner),
        Some(shared) => Store::new(
            inner,
            aap_store_postgres::PgAdmin::new(aap_store_postgres::AdminTarget {
                uri_file: shared.admin_uri_file.clone(),
                ca_file: shared.admin_ca_file.clone(),
            }),
            aap_store_postgres::KubeSecrets::new(client.clone()),
            aap_store_postgres::SharedPostgresConfig {
                host: shared.host.clone(),
                port: shared.port,
                ssl: shared.agent_ssl,
                root_cert: shared.agent_root_cert.clone(),
            },
        ),
    }
}

/// The registry's token. **No token configured, no registry** (fail closed): the operator keeps reconciling, says so loudly,
/// and every service is `Listed: False`, reason `RegistryDisabled`. **A token configured and unusable is a refusal of the
/// file** (exit 78, as `activity.token`'s is): a missing or empty file, an unset or empty variable. It used to be the same as
/// none, and a deployment whose Secret was misnamed then ran for hours with no registry and a single log line (AD-064).
///
/// # Errors
///
/// [`ReferenceRefused`](crate::config::ReferenceRefused): the reference gives no token. The message names the reference, never
/// a value.
#[cfg(all(feature = "runtime-kubernetes", feature = "registry"))]
fn registry_token(
    registry: &crate::config::Registry,
) -> Result<Option<(aap_registry::Token, String)>> {
    use aap_trace_otlp::SecretRef;
    let Some(reference) = &registry.token else {
        tracing::warn!(
            "no registry.token: the agent registry is not served (it has no token to demand)"
        );
        return Ok(None);
    };
    // The reference, never the value: a file's path and a variable's name are not the token.
    let refused = |why: String| {
        anyhow::Error::new(crate::config::ReferenceRefused(format!(
            "registry.token {reference:?}: {why}"
        )))
    };
    // The text is kept so that the live source can be seeded with what was validated here (ANR-1192).
    let text = match reference {
        SecretRef::File(path) => std::fs::read_to_string(path)
            .map_err(|e| refused(format!("the file cannot be read ({})", e.kind())))?,
        SecretRef::Env(name) => {
            std::env::var(name).map_err(|_| refused("the variable is not set".to_owned()))?
        }
    };
    let token =
        aap_registry::Token::new(&text).ok_or_else(|| refused("the token is empty".to_owned()))?;
    Ok(Some((token, text)))
}

#[cfg(all(feature = "runtime-kubernetes", not(feature = "registry")))]
fn registry_token(registry: &crate::config::Registry) -> Result<Option<()>> {
    if registry.token.is_some() {
        tracing::warn!(
            "registry.token is set, but this build has no `registry` feature: nothing is served on the registry's port"
        );
    }
    Ok(None)
}

/// How often the registry's document is built when nobody asks, so that `RegistryFull` is true to the
/// directory and not to the last request.
#[cfg(all(feature = "runtime-kubernetes", feature = "registry"))]
const REGISTRY_REFRESH: std::time::Duration = std::time::Duration::from_secs(15);

/// Resolves on SIGTERM or SIGINT.
pub(crate) async fn termination() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = term.recv() => {}
                    _ = tokio::signal::ctrl_c() => {}
                }
                return;
            }
            Err(e) => tracing::warn!("no SIGTERM handler: {e}"),
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// The Kubernetes provider the controllers reconcile through. It looks for run pod objects to clear **only with settings
/// for run pods**: that is when the chart gives the operator the rights to read them, and looking without them would fail
/// every reconcile and every delete with `Forbidden` (slice D15a).
#[cfg(feature = "runtime-kubernetes")]
fn kubernetes_runtime(
    client: kube::Client,
    options: &aap_controller::Options,
) -> aap_runtime_kubernetes::KubernetesRuntime {
    let runtime = aap_runtime_kubernetes::KubernetesRuntime::new(client)
        .clearing_run_pods(options.run_pods.is_some());
    match &options.watch_namespaces {
        Some(namespaces) if !namespaces.is_empty() => {
            runtime.watching_namespaces(namespaces.clone())
        }
        // An empty list is no namespace at all: the operator asks the provider for nothing (see `Operator::run`), so
        // the provider is left as it is and its watch is never called.
        _ => runtime,
    }
}

/// How long the spans still queued have to reach the collector when the operator stops (K5), inside the 30 s of
/// `terminationGracePeriodSeconds`.
#[cfg(feature = "runtime-kubernetes")]
const FLUSH: std::time::Duration = std::time::Duration::from_secs(3);

/// `operator run`. The traces are started first, from the file's `telemetry.otlp` section, before the cluster is asked
/// anything. A reference that cannot be read (a headers file, a certificate) never stops the operator: one warning, by
/// setting, and tracing is off. The spans still queued are flushed on every way out that returns, an error included (not
/// when the main future panics).
#[cfg(feature = "runtime-kubernetes")]
pub async fn run(settings: crate::config::Settings) -> Result<()> {
    let started = aap_trace_otlp::start_section(
        "aap-operator",
        env!("CARGO_PKG_VERSION"),
        settings.telemetry.as_ref(),
    );
    started.warn();
    let tracer = started.tracer;
    flushed(&tracer, run_with(settings, tracer.clone())).await
}

/// Run `body`, then flush the spans still queued: on `Ok` and on `Err` alike.
#[cfg(feature = "runtime-kubernetes")]
async fn flushed<T>(
    tracer: &aap_trace::Tracer,
    body: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    let result = body.await;
    tracer.shutdown(FLUSH).await;
    result
}

/// The controllers, composed: the one place that hands the tracer and the election to the operator, so a test can
/// ask that it did.
#[cfg(feature = "runtime-kubernetes")]
#[allow(clippy::too_many_arguments)]
fn compose<R, S>(
    client: kube::Client,
    runtime: R,
    store: S,
    owner: aap_controller::OwnerOf,
    options: aap_controller::Options,
    tracer: &aap_trace::Tracer,
    leader: std::sync::Arc<dyn aap_ports::LeaderElection>,
    activity: Option<aap_activity_http::HttpActivity>,
    drain: bool,
) -> aap_controller::Operator<R, S>
where
    R: aap_ports::RuntimeProvider + Clone + 'static,
    S: aap_ports::StoreProvisioner + Clone + 'static,
{
    let operator = aap_controller::Operator::new(client, runtime, store, owner, options)
        .with_tracer(tracer.clone())
        .with_leader(leader);
    // The idle loop runs only with a source (AD-058): `activity.enabled` is what makes one.
    // The drain controller (R4b) has its own switch, `drain.enabled`, off by default. On, it asks the revision's own Service
    // with the same client, timeout and bearer: the activity token, never the A2A token. Off: no question, so no revision
    // is retired, none is woken, and the idle loop is as it was.
    match activity {
        Some(source) => {
            let operator = if drain {
                let revisions = aap_activity_http::HttpRevisionActivity::new(&source);
                operator.with_revision_activity(std::sync::Arc::new(revisions))
            } else {
                operator
            };
            operator.with_activity(source)
        }
        None => operator,
    }
}

/// An agent that asks for a GitHub identity (`github.identity`, ADR 0131) finds its App in the Platform API. Without the section
/// such an agent is `ConfigInvalid`, and says what to set.
fn compose_github_apps<R, S>(
    operator: aap_controller::Operator<R, S>,
    section: Option<&crate::config::GithubApps>,
) -> anyhow::Result<aap_controller::Operator<R, S>>
where
    R: aap_ports::RuntimeProvider + Clone + 'static,
    S: aap_ports::StoreProvisioner + Clone + 'static,
{
    use anyhow::Context as _;

    let Some(g) = section else {
        return Ok(operator);
    };
    let source = aap_github_app::HttpGithubAppSource::new(g.url.clone(), g.token_file.clone())
        .context("the GitHub App directory client")?;
    tracing::info!(url = %g.url, "agents may ask for a GitHub identity");
    Ok(operator.with_github_apps(std::sync::Arc::new(source)))
}

/// The route providers of the file (AD-090), made and handed to the operator: `ingress` over the cluster client, `none` as it is.
/// With none named the operator is left as it was, and watches no route.
#[cfg(feature = "runtime-kubernetes")]
fn compose_routes<R, S>(
    operator: aap_controller::Operator<R, S>,
    routes: &std::collections::BTreeMap<String, crate::config::RouteProviderSetting>,
    client: &kube::Client,
) -> anyhow::Result<aap_controller::Operator<R, S>>
where
    R: aap_ports::RuntimeProvider + Clone + 'static,
    S: aap_ports::StoreProvisioner + Clone + 'static,
{
    use crate::config::RouteProviderSetting;
    use anyhow::Context as _;

    if routes.is_empty() {
        return Ok(operator);
    }
    let mut providers = aap_controller::RouteProviders::new();
    for (name, setting) in routes {
        let provider: std::sync::Arc<dyn aap_ports::RouteProvider> = match setting {
            RouteProviderSetting::None => std::sync::Arc::new(aap_ports::NoRouteProvider),
            RouteProviderSetting::Ingress(config) => std::sync::Arc::new(
                aap_route_ingress::IngressRouteProvider::new(client.clone(), config.clone())
                    .map_err(|why| anyhow::anyhow!("routes.providers.{name}: {why}"))
                    .context("a route provider")?,
            ),
        };
        providers = providers.with(name.clone(), provider);
    }
    tracing::info!(providers = %providers.names().join(","), "routes are made real by these providers");
    Ok(operator.with_routes(providers))
}

/// Compose the pod-minute meter onto the operator (ANR-1103, AD-069): `metering.enabled` off gives it nothing and no
/// sink; on, it gets the sink, the account sources (the broker for a run pod, the `AgentService` for an agent's own pod,
/// AD-073) and the settings, and the sink comes back to flush on the way out.
#[cfg(feature = "runtime-kubernetes")]
fn compose_meter<R, S>(
    operator: aap_controller::Operator<R, S>,
    meter: Option<crate::metering::Parts>,
    client: kube::Client,
    home: Option<String>,
) -> (
    aap_controller::Operator<R, S>,
    Option<crate::metering::SharedSink>,
)
where
    R: aap_ports::RuntimeProvider + Clone + 'static,
    S: aap_ports::StoreProvisioner + Clone + 'static,
{
    match meter {
        Some(parts) => {
            // A run pod's account is the broker's; an agent's own pod's is read from its `AgentService` (AD-073).
            let accounts = crate::metering::MeterAccounts::new(
                parts.accounts,
                aap_usage_kubernetes::AgentAccounts::new(client.clone()),
            );
            let operator = operator
                .with_meter(parts.sink.clone(), accounts)
                .with_meter_config(parts.config);
            // The facts of a pod that vanished with minutes not known delivered are kept in ConfigMaps in the
            // operator's own namespace (not the tenants'), so a crash or a failover loses none (ANR-1198).
            let operator = match home {
                Some(home) => operator
                    .with_meter_tombstones(aap_controller::KubeTombstones::new(client, &home)),
                None => {
                    tracing::warn!(
                        "watch.namespaces names none: the meter keeps the facts of vanished pods in memory only"
                    );
                    operator
                }
            };
            (operator, Some(parts.sink))
        }
        None => (operator, None),
    }
}

/// Give the pod-minute lines still queued their moment to reach the collector, and say how many did not (ANR-1103).
#[cfg(feature = "runtime-kubernetes")]
async fn flush_meter(sink: Option<crate::metering::SharedSink>) {
    if let Some(sink) = sink {
        let report = sink.0.shutdown(crate::metering::FLUSH).await;
        if report.unsent > 0 {
            tracing::warn!(
                unsent = report.unsent,
                "pod-minute lines were still queued when the operator stopped"
            );
        }
    }
}

#[cfg(feature = "runtime-kubernetes")]
async fn run_with(settings: crate::config::Settings, tracer: aap_trace::Tracer) -> Result<()> {
    use std::sync::Arc;

    use aap_api::AgentService;
    use aap_controller::OwnerOf;
    use aap_runtime_kubernetes::owner_handle;
    use anyhow::Context;
    use kube::{Resource, ResourceExt};
    use tokio::sync::watch;

    let leader = settings.leader_election()?;
    let registry_full = Arc::new(std::sync::atomic::AtomicBool::new(false));
    // Built and checked now so a bad setting stops the start; the idle controller (P2b) is what polls it.
    let activity = activity_source(&settings.activity)?;
    let token = registry_token(&settings.registry)?;
    // The pod-minute meter (ANR-1103): off unless `metering.enabled`; on, its bearer is read now and a bad one stops the start,
    // before the cluster is reached. The agent source needs the cluster client, so it is composed below, after it.
    let meter = crate::metering::parts(settings.metering.as_ref())?;
    // AD-063 (ANR-1656), slice G2: the deployment states where a run's signer asks for its certificate and nothing renders it
    // yet (G4 renders the sidecar and the audience token). Said once at start, so a deployment that configured signing is not
    // left believing its runs are signed. The broker's URL and the audience are not printed.
    if let Some(signing) = &settings.signing {
        tracing::info!(
            sidecar_image = %signing.sidecar_image,
            sidecar_resources = signing.sidecar_resources.is_some(),
            broker_configured = !signing.issuer_url.is_empty(),
            audience_configured = !signing.audience.is_empty(),
            "signing is configured and nothing renders it yet: the run-signer sidecar and the audience token are slice G4"
        );
    }
    let options = settings.options(token.is_some(), registry_full.clone());
    if options.watch_namespaces.is_none() {
        tracing::warn!(
            "watch.namespaces names no namespace: the operator watches every namespace, which needs a ClusterRole this chart does not make"
        );
    }
    tracing::info!(
        namespaces = options
            .watch_namespaces
            .as_ref()
            .map_or_else(|| "(all)".to_owned(), |n| n.join(",")),
        default_agent_image = options.default_agent_image.as_deref().unwrap_or("(none)"),
        agent_runtime_class = options.agent_runtime_class.as_deref().unwrap_or("(none)"),
        run_pod_size_classes = options
            .run_pods
            .as_ref()
            .map_or_else(|| "(no run pods)".to_owned(), |s| s.class_names().join(",")),
        tool_probe = options.probe.enabled,
        activity = activity.is_some(),
        metering = meter.is_some(),
        shared_postgres = settings.shared_postgres.is_some(),
        "starting the operator {}",
        env!("CARGO_PKG_VERSION")
    );

    // Everything below is the composition: a Kubernetes runtime, the store, the controllers.
    let client = kube::Client::try_default()
        .await
        .context("connecting to the cluster (in-cluster configuration, or KUBECONFIG)")?;
    let runtime = kubernetes_runtime(client.clone(), &options);
    // The encoding of an owner is the runtime provider's, so this is where it is made (the
    // controller never looks inside a handle).
    let owner: OwnerOf = Arc::new(|svc: &AgentService| {
        owner_handle(
            AgentService::api_version(&()),
            AgentService::kind(&()),
            svc.name_any(),
            svc.metadata.uid.clone().unwrap_or_default(),
        )
    });
    let store = Arc::new(store(&client, settings.shared_postgres.as_ref()));
    // The election (K7a): the one replica that holds the lease is the one whose passes write. The candidate id is
    // POD_NAME, else HOSTNAME; without either, the election refuses to start (a holderIdentity of "" would make two
    // replicas look like one), while a lone operator with no election needs no name at all.
    let election: std::sync::Arc<dyn aap_ports::LeaderElection> = match &leader {
        Some(leader) => {
            let lease = aap_leader_kubernetes::LeaseElection::new(
                client.clone(),
                &leader.namespace,
                &leader.name,
                leader.candidate.clone(),
            )
            .with_timings(leader.timings)
            .map_err(|why| anyhow::anyhow!("the leader election's timings: {why}"))?;
            tracing::info!(
                lease = %format!("{}/{}", leader.namespace, leader.name),
                candidate = leader.candidate.as_str(),
                lease_secs = leader.timings.lease.as_secs(),
                renew_secs = leader.timings.renew.as_secs(),
                retry_secs = leader.timings.retry.as_secs(),
                "leader election on: every replica serves, and only the lease holder's passes write"
            );
            Arc::new(lease)
        }
        None => {
            tracing::info!(
                "no leader election: this replica is the only one, and every pass writes"
            );
            let candidate = candidate_id(instance().as_deref(), hostname().as_deref())
                .unwrap_or_else(|_| aap_ports::CandidateId::new("operator"));
            Arc::new(aap_ports::AlwaysLeader::new(candidate))
        }
    };
    let meter_client = client.clone();
    let routes_client = client.clone();
    // The operator's own namespace, where its `Role` is: the first namespace it watches (the chart's primary).
    let meter_home = options
        .watch_namespaces
        .as_ref()
        .and_then(|n| n.first().cloned());
    let operator = compose(
        client,
        runtime,
        store,
        owner,
        options,
        &tracer,
        election.clone(),
        activity,
        settings.drain,
    );
    let operator = compose_github_apps(operator, settings.github_apps.as_ref())?;
    let operator = compose_routes(operator, &settings.routes, &routes_client)?;
    // The meter sends only while this replica leads (`Operator::run` gates it); the sink is kept to flush on the way out.
    let (operator, meter_sink) = compose_meter(operator, meter, meter_client, meter_home);

    #[cfg(feature = "registry")]
    let registry_server = token.map(|(token, text)| {
        let mut registry = aap_registry::Registry::new(operator.directory(), token)
            .with_full_flag(registry_full.clone());
        // The demanded bearer is re-read when its file changes (ANR-1192): a rotated Secret needs no restart. Seeded with
        // the text validated here, so a file that vanishes before the first request still answers.
        if let Some(reference) = settings.registry.token.clone() {
            let live = std::sync::Arc::new(crate::token::TokenFile::new(reference));
            live.seed(&text);
            let asked = std::sync::Arc::clone(&live);
            registry = registry.with_token_source(move || {
                asked.get().and_then(|text| aap_registry::Token::new(&text))
            });
        }
        if let Some(anchor) = settings.registry.public_url.clone() {
            registry = registry.with_anchor(anchor);
        }
        Arc::new(registry)
    });

    let (stop, stopped) = watch::channel(false);
    let signalled = |mut rx: watch::Receiver<bool>| async move {
        // A dropped sender is a stop as well.
        let _ = rx.wait_for(|stop| *stop).await;
    };
    let health = tokio::spawn(crate::serve::serve(
        settings.listen.health,
        crate::serve::health(operator.readiness()),
        signalled(stopped.clone()),
    ));
    let metrics = tokio::spawn(crate::serve::serve(
        settings.listen.metrics,
        crate::serve::metrics_with_meter(
            operator.metrics(),
            aap_trace::TraceMetrics::of(&tracer),
            meter_sink.as_ref().map(|s| s.0.stats()),
        ),
        signalled(stopped.clone()),
    ));

    // The registry: served on its port, and its document built on a timer besides, so that the flag the
    // controller reads (`RegistryFull`) follows the directory when nobody asks.
    #[cfg(feature = "registry")]
    let registry = tokio::spawn({
        let registry = registry_server.clone();
        let addr = settings.listen.registry;
        let stopped = stopped.clone();
        async move {
            let Some(registry) = registry else {
                // Not served: the select below must not end on this arm.
                return std::future::pending::<Result<()>>().await;
            };
            let refresh = {
                let registry = registry.clone();
                tokio::spawn(async move {
                    loop {
                        // The result is the flag's and the log's: nobody is waiting for it.
                        let _ = registry.document().await;
                        tokio::time::sleep(REGISTRY_REFRESH).await;
                    }
                })
            };
            let served = crate::serve::serve(addr, registry.router(), signalled(stopped)).await;
            refresh.abort();
            served
        }
    });
    #[cfg(not(feature = "registry"))]
    let registry = tokio::spawn(std::future::pending::<Result<()>>());

    // The signal, once: the log, the flag, and the stop that every task listens to. It is a task of its own so
    // that the campaign below can share the same signal.
    let asked = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _signal = tokio::spawn({
        let asked = asked.clone();
        let stop = stop.clone();
        async move {
            termination().await;
            asked.store(true, std::sync::atomic::Ordering::Release);
            tracing::info!("shutting down");
            let _ = stop.send(true);
        }
    });

    let controllers = operator.run(signalled(stopped.clone()));
    tokio::pin!(controllers);
    // The campaign (K7a) is a task of the same shutdown: on SIGTERM the holder releases the lease, so the next
    // replica does not wait for it to expire.
    let campaign = election.run(Box::pin(signalled(stopped.clone())));
    tokio::pin!(campaign);
    let mut campaign_done = false;
    let mut controllers_done = false;

    // The servers fail fast (a port in use is a deployment mistake); the controllers and the campaign end when
    // told to.
    let result = tokio::select! {
        () = &mut controllers => {
            controllers_done = true;
            if asked.load(std::sync::atomic::Ordering::Acquire) {
                Ok(())
            } else {
                Err(anyhow::anyhow!("the controllers stopped without being asked to"))
            }
        }
        () = &mut campaign => {
            campaign_done = true;
            if asked.load(std::sync::atomic::Ordering::Acquire) {
                Ok(())
            } else {
                Err(anyhow::anyhow!("the leader election stopped without being asked to"))
            }
        }
        r = health => r.context("the health server task").and_then(|r| r).and(Err(anyhow::anyhow!("the health server stopped"))),
        r = metrics => r.context("the metrics server task").and_then(|r| r).and(Err(anyhow::anyhow!("the metrics server stopped"))),
        r = registry => r.context("the registry task").and_then(|r| r).and(Err(anyhow::anyhow!("the registry stopped"))),
    };
    // Stop whatever still serves, and give the campaign its bounded moment to release the lease, then the controllers
    // their grace to let the passes in flight finish. The campaign arm wins on a shutdown (the election's run returns
    // with the stop), so without this drain every SIGTERM would drop the controllers mid-pass.
    let _ = stop.send(true);
    if asked.load(std::sync::atomic::Ordering::Acquire) {
        drain(
            campaign_done,
            &mut campaign,
            controllers_done,
            &mut controllers,
        )
        .await;
    }
    // The lines still queued get their moment to reach the collector (a clean stop or not: the sink holds minutes).
    flush_meter(meter_sink).await;
    result
}

/// Give whatever the winning arm of the shutdown left running its bounded moment: the campaign releases the lease
/// ([`LEASE_RELEASE_WAIT`]; the release itself is bounded to two seconds), then the controllers finish their passes
/// ([`CONTROLLER_DRAIN_WAIT`]).
///
/// The campaign arm wins a shutdown — [`AlwaysLeader`](aap_ports::AlwaysLeader)'s `run` **is** the shutdown — so
/// without this drain every SIGTERM would drop the controllers mid-pass. A future that does not end within its
/// bound is dropped, which is what the pod's own grace would do anyway.
#[cfg(feature = "runtime-kubernetes")]
async fn drain(
    campaign_done: bool,
    campaign: &mut (impl std::future::Future<Output = ()> + Unpin),
    controllers_done: bool,
    controllers: &mut (impl std::future::Future<Output = ()> + Unpin),
) {
    if !campaign_done {
        let _ = tokio::time::timeout(LEASE_RELEASE_WAIT, &mut *campaign).await;
    }
    if !controllers_done {
        let _ = tokio::time::timeout(CONTROLLER_DRAIN_WAIT, &mut *controllers).await;
    }
}

/// How long the campaign may take to release the lease once the operator has stopped, inside the 30 s of
/// `terminationGracePeriodSeconds`: the release itself is bounded to two seconds.
#[cfg(feature = "runtime-kubernetes")]
const LEASE_RELEASE_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// How long the controllers get to finish their passes once the stop is sent: the shards' own grace is five seconds.
#[cfg(feature = "runtime-kubernetes")]
const CONTROLLER_DRAIN_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

#[cfg(not(feature = "runtime-kubernetes"))]
pub async fn run(settings: crate::config::Settings) -> Result<()> {
    let _ = settings;
    anyhow::bail!(
        "this build has no runtime provider: rebuild with `--features runtime-kubernetes` (the default)"
    )
}

#[cfg(all(test, feature = "runtime-kubernetes"))]
#[allow(clippy::expect_used)] // a test may
mod tests {
    use super::*;

    /// A client that is never used: building one makes no request.
    fn client() -> kube::Client {
        let config = kube::Config::new("http://127.0.0.1:9".parse().expect("a URL"));
        kube::Client::try_from(config).expect("a client")
    }

    /// The settings a file gives, as `operator run` reads them.
    fn settings(yaml: &str) -> crate::config::Settings {
        crate::config::Config::parse(yaml)
            .expect("a configuration")
            .validate()
            .expect("a configuration the operator can work with")
    }

    /// What a pass needs of the operator is the tracer it was composed with: an operator composed with none makes no span.
    #[tokio::test]
    async fn the_operator_is_composed_with_the_tracer() {
        let compose_with = |tracer: &aap_trace::Tracer| {
            compose(
                client(),
                aap_ports::memory::MemoryRuntime::new(),
                aap_ports::memory::MemoryStore::new(),
                std::sync::Arc::new(|_| aap_ports::OwnerHandle::none()),
                aap_controller::Options::default(),
                tracer,
                std::sync::Arc::new(aap_ports::AlwaysLeader::default()),
                None,
                false,
            )
        };
        let (on, _) = aap_trace::Tracer::in_memory(aap_trace::Sampler::AlwaysOn);
        assert!(compose_with(&on).tracer().enabled());
        assert!(!compose_with(&aap_trace::Tracer::off()).tracer().enabled());
    }

    /// ADR 0131: the directory the file names is the one the operator is handed. Delete the call and this fails.
    #[tokio::test]
    async fn the_operator_is_composed_with_the_github_app_directory_the_file_names() {
        let bare = || {
            compose(
                client(),
                aap_ports::memory::MemoryRuntime::new(),
                aap_ports::memory::MemoryStore::new(),
                std::sync::Arc::new(|_| aap_ports::OwnerHandle::none()),
                aap_controller::Options::default(),
                &aap_trace::Tracer::off(),
                std::sync::Arc::new(aap_ports::AlwaysLeader::default()),
                None,
                false,
            )
        };
        assert!(
            !compose_github_apps(bare(), None)
                .expect("composed")
                .has_github_apps()
        );
        let on = settings(
            r#"{"version":1,"githubApps":{"url":"http://aap-api.aap.svc:8080","tokenFile":"/t"}}"#,
        );
        assert!(
            compose_github_apps(bare(), on.github_apps.as_ref())
                .expect("composed")
                .has_github_apps()
        );
    }

    /// ANR-1030b: the activity source the binary builds is the one the operator is composed with. An operator given none has
    /// no idle loop; given one, it has. Delete the `with_activity` or `with_revision_activity` arm of `compose` and this fails.
    #[tokio::test]
    async fn the_operator_is_composed_with_the_activity_source_it_was_built() {
        let compose_with = |activity, drain| {
            compose(
                client(),
                aap_ports::memory::MemoryRuntime::new(),
                aap_ports::memory::MemoryStore::new(),
                std::sync::Arc::new(|_| aap_ports::OwnerHandle::none()),
                aap_controller::Options::default(),
                &aap_trace::Tracer::off(),
                std::sync::Arc::new(aap_ports::AlwaysLeader::default()),
                activity,
                drain,
            )
        };
        assert!(
            !compose_with(None, false).has_activity(),
            "off: no idle loop"
        );
        assert!(
            !compose_with(None, true).has_revision_activity(),
            "no source: nothing to ask over, whatever drain says"
        );

        let dir = std::env::temp_dir().join(format!("aap-compose-activity-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a directory");
        let file = dir.join("token");
        std::fs::write(&file, "a-bearer\n").expect("write");
        let on = settings(&format!(
            "version: 1\nactivity:\n  enabled: true\n  token: {{ file: {} }}\n  agentTokensSecret: {{ name: aap-activity, key: token }}\n  operatorPod: {{ namespace: aap, labels: {{ app: op }} }}\nactivator:\n  labels: {{ app: act }}\n",
            file.display()
        ));
        let source = activity_source(&on.activity)
            .expect("a source")
            .expect("on builds one");
        let composed = compose_with(Some(source.clone()), false);
        assert!(
            composed.has_activity(),
            "on: the idle loop is handed the source"
        );
        assert!(
            !composed.has_revision_activity(),
            "drain off: the drain has its own switch, so the activity source alone retires nothing"
        );
        assert!(
            compose_with(Some(source), true).has_revision_activity(),
            "drain on: the drain controller (R4b) is handed the revision source"
        );
        // And the spec side: the options carry what the agents' specs need.
        let options = on.options(
            false,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );
        assert_eq!(
            options
                .activity
                .as_ref()
                .map(aap_domain::ActivityExternals::port),
            Some(8081)
        );
        // And the activator's pods: the file's labels are the selector the controller routes a sleeping agent's Service to.
        let selector = options
            .activator
            .as_ref()
            .expect("activity.enabled has the activator")
            .selector
            .clone();
        assert_eq!(
            selector.match_labels,
            std::collections::BTreeMap::from([("app".to_owned(), "act".to_owned())])
        );
        assert!(selector.match_expressions.is_empty());
        let off = settings("version: 1\n").options(
            false,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );
        assert!(off.activator.is_none(), "no section, no activator");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// K7a: the election the composition root builds reaches the operator, and an operator with none is a leader.
    #[tokio::test]
    async fn the_operator_is_composed_with_the_election_it_was_given() {
        let compose_with = |leader: std::sync::Arc<dyn aap_ports::LeaderElection>| {
            compose(
                client(),
                aap_ports::memory::MemoryRuntime::new(),
                aap_ports::memory::MemoryStore::new(),
                std::sync::Arc::new(|_| aap_ports::OwnerHandle::none()),
                aap_controller::Options::default(),
                &aap_trace::Tracer::off(),
                leader,
                None,
                false,
            )
        };
        let always = compose_with(std::sync::Arc::new(aap_ports::AlwaysLeader::new(
            aap_ports::CandidateId::new("pod-1"),
        )));
        assert!(always.leader().is_leader(), "AlwaysLeader holds it");
        assert_eq!(always.leader().candidate().as_str(), "pod-1");

        let follower = aap_ports::memory::MemoryElection::new("election", "b");
        let operator = compose_with(std::sync::Arc::new(follower));
        assert!(
            !operator.leader().is_leader(),
            "a candidate whose campaign has not run holds nothing"
        );
    }

    /// K7a: the campaign arm wins a shutdown (`AlwaysLeader`'s `run` **is** the shutdown), and the composition root
    /// still drains what it left running: without it every SIGTERM would drop the controllers mid-pass, and a graceful
    /// stop would leave the lease to expire instead of releasing it.
    #[tokio::test]
    async fn the_shutdown_drains_what_the_winning_arm_left_running() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        // The campaign ended (it won the select); the controllers are still running, and are awaited.
        let finished = Arc::new(AtomicBool::new(false));
        let controllers_finished = finished.clone();
        let mut campaign = std::pin::pin!(std::future::ready(()));
        let mut controllers = std::pin::pin!(async move {
            controllers_finished.store(true, Ordering::Release);
        });
        drain(true, &mut campaign, false, &mut controllers).await;
        assert!(
            finished.load(Ordering::Acquire),
            "the controllers were not drained: the passes in flight would be dropped on every SIGTERM"
        );

        // And the other way round: the controllers ended, and the campaign releases the lease.
        let released = Arc::new(AtomicBool::new(false));
        let campaign_released = released.clone();
        let mut campaign = std::pin::pin!(async move {
            campaign_released.store(true, Ordering::Release);
        });
        let mut controllers = std::pin::pin!(std::future::ready(()));
        drain(false, &mut campaign, true, &mut controllers).await;
        assert!(
            released.load(Ordering::Acquire),
            "the campaign was not drained: the lease would expire instead of being released"
        );
    }

    /// The operator flushes the spans still queued when it ends, whether it ended well or not.
    #[tokio::test]
    async fn the_operator_flushes_its_spans_on_the_way_out() {
        for outcome in [Ok(()), Err(anyhow::anyhow!("the operator failed"))] {
            let exporter = aap_trace::testkit::MemoryExporter::default();
            let tracer = aap_trace::Pipeline::start(
                exporter.clone(),
                aap_trace::Limits::default(),
                aap_trace::Resource::new("test", "0"),
                aap_trace::Sampler::AlwaysOn,
            );
            let failed = outcome.is_err();
            let result = flushed(&tracer, async {
                tracer
                    .root(
                        aap_trace::SpanName::fixed("t").expect("a name"),
                        aap_trace::SpanKind::Internal,
                    )
                    .end();
                outcome
            })
            .await;
            assert_eq!(result.is_err(), failed);
            assert_eq!(exporter.spans().len(), 1, "the span reached the exporter");
        }
    }

    /// A broker on a local port that knows one account, and the paths it was asked for.
    async fn stub_broker() -> (url::Url, std::sync::Arc<tokio::sync::Mutex<Vec<String>>>) {
        use axum::extract::State;
        type Asked = std::sync::Arc<tokio::sync::Mutex<Vec<String>>>;
        async fn answer(State(asked): State<Asked>, uri: axum::http::Uri) -> &'static str {
            asked.lock().await.push(uri.path().to_owned());
            r#"{"accountId":"acct-1"}"#
        }
        let asked = Asked::default();
        let app = axum::Router::new()
            .fallback(answer)
            .with_state(asked.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a local port");
        let address = listener.local_addr().expect("an address");
        tokio::spawn(async move { axum::serve(listener, app).await.expect("the stub serves") });
        let url = format!("http://{address}/").parse().expect("a URL");
        (url, asked)
    }

    /// A metering section that points at a stub broker and a stub collector. The sink's interval is an hour, so
    /// nothing queued reaches the collector on the timer inside a test.
    fn metering(
        broker_url: url::Url,
        token: &std::path::Path,
        collector: &aap_usage_otlp::testkit::TestCollector,
    ) -> crate::config::Metering {
        let mut sink = aap_usage_otlp::UsageOtlpSettings::new(collector.base_url());
        sink.interval = std::time::Duration::from_secs(3600);
        crate::config::Metering {
            source: "m1".into(),
            node_type_label_key: "example.com/node-type".into(),
            period: std::time::Duration::from_secs(10),
            broker_url,
            broker_token: aap_trace_otlp::SecretRef::File(token.to_owned()),
            broker_timeout: std::time::Duration::from_secs(5),
            collector: sink,
        }
    }

    /// The meter's parts for a metering section, with its bearer in a file that is gone again once it was read.
    fn meter_parts(
        name: &str,
        broker_url: url::Url,
        collector: &aap_usage_otlp::testkit::TestCollector,
    ) -> crate::metering::Parts {
        let dir =
            std::env::temp_dir().join(format!("aap-compose-meter-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a directory");
        let file = dir.join("token");
        std::fs::write(&file, "meter-token\n").expect("write");
        let parts = crate::metering::parts(Some(&metering(broker_url, &file, collector)))
            .expect("the meter's parts")
            .expect("on");
        let _ = std::fs::remove_dir_all(&dir);
        parts
    }

    /// An operator as `compose` makes it, with no meter yet.
    fn unmetered()
    -> aap_controller::Operator<aap_ports::memory::MemoryRuntime, aap_ports::memory::MemoryStore>
    {
        compose(
            client(),
            aap_ports::memory::MemoryRuntime::new(),
            aap_ports::memory::MemoryStore::new(),
            std::sync::Arc::new(|_| aap_ports::OwnerHandle::none()),
            aap_controller::Options::default(),
            &aap_trace::Tracer::off(),
            std::sync::Arc::new(aap_ports::AlwaysLeader::default()),
            None,
            false,
        )
    }

    /// ANR-1193: the meter the binary builds is the one the operator is composed with, and the broker half of that
    /// section is a source that asks the stub for a run pod's account. Delete the `with_meter` call of `compose_meter`
    /// and this fails; it does not prove which account source `compose_meter` hands the operator (that is
    /// `metering.rs`'s own routing test, and `has_activity`'s precedent is presence only).
    #[tokio::test(flavor = "multi_thread")]
    async fn the_operator_is_composed_with_the_meter_it_was_built() {
        use aap_usage::AccountSource;

        let operator = unmetered();
        assert!(!operator.has_meter());
        let (operator, sink) = compose_meter(operator, None, client(), None);
        assert!(!operator.has_meter(), "off: no meter");
        assert!(sink.is_none(), "off: nothing to flush");

        let collector = aap_usage_otlp::testkit::TestCollector::start();
        let (broker, asked) = stub_broker().await;
        let parts = meter_parts("composed", broker.clone(), &collector);
        let (operator, sink) =
            compose_meter(operator, Some(parts), client(), Some("aap".to_owned()));
        assert!(operator.has_meter(), "on: the operator is handed the meter");
        assert!(sink.is_some(), "on: the sink comes back to flush");

        // The broker source of the parts, composed by pod kind as `compose_meter` does.
        let parts = meter_parts("accounts", broker, &collector);
        let accounts =
            crate::metering::MeterAccounts::new(parts.accounts, aap_usage::MemoryAccounts::new());
        let run = aap_usage::PodRef::Run {
            service: "coder".into(),
            run: "r1".into(),
        };
        assert_eq!(accounts.account(&run).await, Ok(Some("acct-1".to_owned())));
        assert_eq!(*asked.lock().await, ["/internal/runs/r1/account"]);
    }

    /// ANR-1193: a line still queued when the operator stops reaches the collector.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_meter_sink_is_flushed_on_the_way_out() {
        use aap_usage::UsageSink;

        let collector = aap_usage_otlp::testkit::TestCollector::start();
        let (broker, _) = stub_broker().await;
        let parts = meter_parts("flushed", broker, &collector);
        let (_operator, sink) =
            compose_meter(unmetered(), Some(parts), client(), Some("aap".to_owned()));
        let sink = sink.expect("a sink");
        // An interval's first tick is immediate: let the sink's task take it while its queue is still empty.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;

        let event = aap_usage::testkit::event("aap-operator", "pod-1", 100);
        sink.send(event.clone()).await.expect("queued");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(
            collector.events().is_empty(),
            "nothing is sent before the interval, so only the flush can deliver here"
        );

        flush_meter(Some(sink)).await;
        let taken: Vec<String> = collector.events().into_iter().map(|e| e.event_id).collect();
        assert_eq!(taken, [event.event_id]);
    }

    #[tokio::test]
    async fn the_provider_looks_for_run_pods_to_clear_only_with_settings_for_them() {
        let mut options = aap_controller::Options::default();
        assert!(
            !kubernetes_runtime(client(), &options).is_clearing_run_pods(),
            "without settings the operator has no right to read an account, a quota or a binding: it must not look"
        );
        options.run_pods = Some(aap_domain::RunPodSettings::offering(["standard"]));
        assert!(kubernetes_runtime(client(), &options).is_clearing_run_pods());
        options.watch_namespaces = Some(vec!["agents".to_owned()]);
        assert!(
            kubernetes_runtime(client(), &options).is_clearing_run_pods(),
            "and watching one namespace changes nothing of it"
        );
    }

    /// The namespaces the runtime provider watches are the ones the file gives (K6b), and none is every namespace.
    #[tokio::test]
    async fn the_runtime_provider_watches_the_namespaces_the_operator_was_given() {
        let mut options = aap_controller::Options::default();
        assert!(
            kubernetes_runtime(client(), &options)
                .watched_namespaces()
                .is_empty()
        );
        options.watch_namespaces = Some(vec!["agents".to_owned(), "other".to_owned()]);
        assert_eq!(
            kubernetes_runtime(client(), &options).watched_namespaces(),
            ["agents", "other"]
        );
    }

    /// K7a: the election is off by default; on, its namespace is the primary when the file names none, and its timings are
    /// the file's. (The candidate is this pod's, which the test of [`candidate_id`] holds; a process has one `POD_NAME`.)
    #[test]
    fn the_leader_election_is_off_by_default_and_takes_the_primary_namespace() {
        let off = settings("version: 1\nwatch: { namespaces: [agents] }\n");
        assert!(!off.leader.enabled, "off: the operator is the only replica");
        assert!(
            off.leader_election()
                .expect("off is not an error")
                .is_none()
        );

        let on = settings(
            "version: 1\nwatch: { namespaces: [agents] }\nleaderElection: { enabled: true }\n",
        );
        assert_eq!(on.leader.name, "aap-operator");
        assert_eq!(
            on.leader.namespace.as_deref(),
            Some("agents"),
            "the primary"
        );
        assert_eq!(
            (
                on.leader.lease_secs,
                on.leader.renew_secs,
                on.leader.retry_secs
            ),
            (15, 10, 2),
            "the client-go defaults, and the ones the chart's values.yaml holds"
        );

        let named = settings(
            "version: 1\nwatch: { namespaces: [agents] }\nleaderElection: { enabled: true, namespace: ops, leaseSecs: 30, renewSecs: 20, retrySecs: 3 }\n",
        );
        assert_eq!(named.leader.namespace.as_deref(), Some("ops"));
        assert_eq!(
            (
                named.leader.lease_secs,
                named.leader.renew_secs,
                named.leader.retry_secs
            ),
            (30, 20, 3)
        );
    }

    /// K7a: the candidate's identity is `POD_NAME`, else `HOSTNAME`, else a refusal.
    #[test]
    fn the_candidate_is_the_pod_name_then_the_hostname() {
        assert_eq!(
            candidate_id(Some("pod-7"), Some("host"))
                .expect("the pod name wins")
                .as_str(),
            "pod-7"
        );
        assert_eq!(
            candidate_id(None, Some("host"))
                .expect("the hostname")
                .as_str(),
            "host"
        );
        assert_eq!(
            candidate_id(Some("  "), Some("host"))
                .expect("a blank pod name is none")
                .as_str(),
            "host"
        );
        let error = candidate_id(None, None).expect_err("no identity");
        let text = format!("{error:#}");
        assert!(text.contains("POD_NAME"), "{text}");
        assert!(text.contains("HOSTNAME"), "{text}");
        assert!(
            candidate_id(Some(" "), Some("")).is_err(),
            "two blank names are none"
        );
    }

    /// Ruling 5 of ANR-962, and AD-064 (changed on upgrade): `--check` holds a reference's shape, and the start reads it and
    /// fails closed. No `registry.token` is no registry; a token that is configured and cannot be used (a missing or empty file,
    /// an unset or empty variable) refuses the file, which is exit 78, never a registry that demands nothing.
    #[cfg(all(feature = "runtime-kubernetes", feature = "registry"))]
    #[test]
    fn a_registry_token_that_is_configured_and_unusable_refuses_the_file() {
        use aap_trace_otlp::SecretRef;
        let registry = |token: Option<SecretRef>| crate::config::Registry {
            public_url: None,
            token,
        };
        assert!(
            registry_token(&registry(None))
                .expect("none is no registry")
                .is_none(),
            "no reference is no registry, and not a refusal"
        );
        let refused = |token: SecretRef| {
            let error = registry_token(&registry(Some(token))).expect_err("a refusal");
            assert!(crate::config::is_reference_refused(&error), "{error:#}");
            assert!(format!("{error:#}").contains("registry.token"), "{error:#}");
        };
        let dir = std::env::temp_dir().join(format!("aap-registry-token-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a directory");
        let file = dir.join("token");
        refused(SecretRef::File(file.clone())); // missing
        std::fs::write(&file, " \n").expect("write");
        refused(SecretRef::File(file.clone())); // empty
        refused(SecretRef::Env("AAP_TEST_NO_SUCH_REGISTRY_TOKEN".to_owned())); // unset
        std::fs::write(&file, "registry-bearer\n").expect("write");
        assert!(
            registry_token(&registry(Some(SecretRef::File(file))))
                .expect("a readable file")
                .is_some()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_activity_source_is_off_by_default_and_fails_closed_without_a_token() {
        let off = settings("version: 1\n");
        assert!(
            activity_source(&off.activity)
                .expect("off is fine")
                .is_none()
        );

        let dir = std::env::temp_dir().join(format!("aap-activity-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a directory");
        let file = dir.join("token");
        let on = |token: &str| {
            settings(&format!(
                "version: 1\nactivity:\n  enabled: true\n  token: {token}\n  agentTokensSecret: {{ name: aap-activity, key: token }}\n  operatorPod: {{ namespace: aap, labels: {{ app: op }} }}\nactivator:\n  labels: {{ app: act }}\n"
            ))
        };

        let text = format!(
            "{:#}",
            activity_source(&on(&format!("{{ file: {} }}", file.display())).activity)
                .expect_err("missing file")
        );
        assert!(text.contains("activity.token"), "{text}");
        assert!(text.contains("cannot be read"), "{text}");

        std::fs::write(&file, " \n").expect("write");
        assert!(
            activity_source(&on(&format!("{{ file: {} }}", file.display())).activity).is_err(),
            "a blank token is refused"
        );

        std::fs::write(&file, "one,two\n").expect("write");
        let text = format!(
            "{:#}",
            activity_source(&on(&format!("{{ file: {} }}", file.display())).activity)
                .expect_err("a comma")
        );
        assert!(text.contains("comma"), "{text}");
        assert!(
            !text.contains("one,two"),
            "the bearer is never in the message"
        );

        std::fs::write(&file, "s3cret-bearer\n").expect("write");
        let source = activity_source(&on(&format!("{{ file: {} }}", file.display())).activity)
            .expect("a token")
            .expect("a source");
        assert!(
            !format!("{source:?}").contains("s3cret"),
            "the token never prints"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
