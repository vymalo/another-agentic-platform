//! `operator activator`: the activator of AD-058 and AD-087, in the operator's binary (same image, same release).
//!
//! It serves the router of `aap-activator` for **one namespace**, over the Kubernetes adapters of `aap-activator-kubernetes`: a
//! request for a sleeping agent is held while the operator wakes it, and forwarded once the agent is `Ready`.
//!
//! The configuration is one YAML file, as the operator's is (ANR-962, AD-064): a typed struct with `deny_unknown_fields`, a
//! required `version: 1`, no secret in it, its JSON Schema committed as `activator.config.schema.json` (`operator
//! activator-schema` prints it, and a test fails when the two differ). `operator activator --check` reads it, says whether the
//! activator can work with it, and exits: 0, or 78 (`EX_CONFIG`) when it is refused, and 1 when it cannot be read.
//!
//! **There is no authentication here** (AD-058): the agent checks the caller's token, and the request is forwarded with its headers
//! untouched. The activator is safe only behind a NetworkPolicy that admits the callers that may reach the agents.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use axum::Router;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::get;
use serde::Deserialize;

use crate::config::{LoadError, LogFormat, LogSection, is_dns_label};

/// The version of the file this binary reads. A file that says another one is refused.
pub const VERSION: u32 = 1;

/// The path the chart mounts the file at, and the default of `--config`.
pub const DEFAULT_PATH: &str = "/etc/aap-activator/config.yaml";

/// The file, as it is read. [`validate`](Config::validate) says whether the activator can work with it.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    /// 1. Required: a file of another shape is not read as this one.
    pub version: u32,
    /// The one namespace this activator serves: the agents it wakes, forwards to and keeps cards of are the `AgentService`s of
    /// this namespace, and a `Host` that names another is refused. Required (a DNS label).
    pub namespace: String,
    /// The two ports.
    #[serde(default)]
    pub listen: ListenSection,
    /// How agents are named and reached.
    #[serde(default)]
    pub hosts: HostsSection,
    /// The router's settings, all provisional (ANR-Q135).
    #[serde(default)]
    pub router: RouterSection,
    /// The cards kept for sleeping agents.
    #[serde(default)]
    pub cards: CardsSection,
    /// The log.
    #[serde(default)]
    pub log: LogSection,
}

/// `listen`: the two ports, on every address.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListenSection {
    /// Where the activator serves the agents' traffic: every path and method. 8080 by default.
    #[serde(default = "default_port")]
    pub port: u16,
    /// Where `/metrics`, `/healthz` and `/readyz` are served. 9090 by default.
    #[serde(default = "default_metrics_port")]
    pub metrics_port: u16,
}

impl Default for ListenSection {
    fn default() -> Self {
        Self {
            port: default_port(),
            metrics_port: default_metrics_port(),
        }
    }
}

fn default_port() -> u16 {
    8080
}

fn default_metrics_port() -> u16 {
    9090
}

/// `hosts`: how a request names an agent, and where an agent is reached.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostsSection {
    /// A request's `Host` must be `<name>.<namespace>` followed by exactly this (`.svc` by default, as the agents' own URLs are
    /// `http://<name>.<namespace>.svc:8080/`; `.svc.cluster.local` for callers that use the full name). Empty: no suffix. A
    /// leading `.` is added if missing. Provisional (ANR-Q135).
    #[serde(default = "default_suffix")]
    pub host_suffix: String,
    /// The cluster suffix of the address an agent is forwarded to, `<name>-direct.<namespace><clusterSuffix>` (`.svc` by default).
    #[serde(default = "default_suffix")]
    pub cluster_suffix: String,
    /// The port the agents serve A2A on: 8080 by default (the A2A image's own).
    #[serde(default = "default_port")]
    pub a2a_port: u16,
}

impl Default for HostsSection {
    fn default() -> Self {
        Self {
            host_suffix: default_suffix(),
            cluster_suffix: default_suffix(),
            a2a_port: default_port(),
        }
    }
}

fn default_suffix() -> String {
    ".svc".to_owned()
}

/// `router`: the limits of the activator's router. Every default is the router's own, and every one is provisional.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RouterSection {
    /// The largest request body held in memory while the agent wakes; a larger one is `413`. 1 MiB by default.
    #[serde(default = "default_max_body")]
    pub max_body_bytes: usize,
    /// The upper bound of a wake, in seconds: 300, the CRD's maximum for `scaling.wakeTimeout`, so that the agent's own (sooner)
    /// answer is what decides.
    #[serde(default = "default_wake_timeout")]
    pub wake_timeout_secs: u64,
    /// How long the agent may take to start answering, in seconds; past it the answer is `504`. 120 by default.
    #[serde(default = "default_forward_timeout")]
    pub forward_timeout_secs: u64,
    /// How long a request body may take to arrive, in seconds; past it the answer is `408`. 30 by default.
    #[serde(default = "default_body_read_timeout")]
    pub body_read_timeout_secs: u64,
    /// How long a streamed answer may go without a chunk, in seconds; past it the stream ends. 120 by default.
    #[serde(default = "default_stream_idle_timeout")]
    pub stream_idle_timeout_secs: u64,
    /// An optional bound on a stream's total time, in seconds. Absent: none, because a long A2A task may stream for hours; a
    /// front shared by many agents should set it.
    #[serde(default)]
    pub max_stream_duration_secs: Option<u64>,
    /// How many requests may be held or forwarded at once; past it the answer is `503` and no wake is started. 256 by default.
    #[serde(default = "default_max_in_flight")]
    pub max_in_flight: usize,
    /// The seconds the `Retry-After` header says. 10 by default.
    #[serde(default = "default_retry_after")]
    pub retry_after_secs: u32,
    /// The largest card kept from a card request that took the wake path; a larger answer is `502`. 1 MiB by default.
    #[serde(default = "default_max_body")]
    pub max_card_bytes: usize,
}

impl Default for RouterSection {
    fn default() -> Self {
        Self {
            max_body_bytes: default_max_body(),
            wake_timeout_secs: default_wake_timeout(),
            forward_timeout_secs: default_forward_timeout(),
            body_read_timeout_secs: default_body_read_timeout(),
            stream_idle_timeout_secs: default_stream_idle_timeout(),
            max_stream_duration_secs: None,
            max_in_flight: default_max_in_flight(),
            retry_after_secs: default_retry_after(),
            max_card_bytes: default_max_body(),
        }
    }
}

fn default_max_body() -> usize {
    1024 * 1024
}

fn default_wake_timeout() -> u64 {
    300
}

fn default_forward_timeout() -> u64 {
    120
}

fn default_body_read_timeout() -> u64 {
    30
}

fn default_stream_idle_timeout() -> u64 {
    120
}

fn default_max_in_flight() -> usize {
    256
}

fn default_retry_after() -> u32 {
    10
}

/// `cards`: the agent cards kept in memory, so that discovery needs no running agent.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CardsSection {
    /// How often an awake agent's card is fetched again, in seconds. 300 by default.
    #[serde(default = "default_refresh")]
    pub refresh_secs: u64,
}

impl Default for CardsSection {
    fn default() -> Self {
        Self {
            refresh_secs: default_refresh(),
        }
    }
}

fn default_refresh() -> u64 {
    300
}

/// A configuration the activator can work with.
#[derive(Debug)]
pub struct Settings {
    /// The namespace served.
    pub namespace: String,
    /// The agents' traffic.
    pub listen: SocketAddr,
    /// Metrics and health.
    pub metrics: SocketAddr,
    /// The cluster suffix of an agent's `-direct` address.
    pub cluster_suffix: String,
    /// The A2A port of the agents.
    pub a2a_port: u16,
    /// How often an awake agent's card is fetched again.
    pub card_refresh: Duration,
    /// The router's settings.
    pub router: aap_activator::Settings,
    /// The `tracing` filter.
    pub log_filter: String,
    /// How a line of the log is written.
    pub log_format: LogFormat,
}

impl Config {
    /// Read a file's text.
    ///
    /// # Errors
    ///
    /// The text is not YAML, or is not this file: a key it does not have, a value of the wrong type, a missing key.
    pub fn parse(text: &str) -> Result<Self> {
        serde_yaml::from_str(text).context("the configuration is not valid")
    }

    /// Whether the activator can work with this file, and the settings if it can.
    ///
    /// # Errors
    ///
    /// The first setting that is wrong, named.
    pub fn validate(self) -> Result<Settings> {
        if self.version != VERSION {
            bail!(
                "version: {} is not the version of this file ({VERSION})",
                self.version
            );
        }
        let namespace = self.namespace.trim();
        if !is_dns_label(namespace) {
            bail!(
                "namespace: {namespace:?} is not a namespace: a namespace is a DNS label (lowercase letters, digits and '-', starting and ending with a letter or a digit, at most 63 characters)"
            );
        }
        for (key, port) in [
            ("listen.port", self.listen.port),
            ("listen.metricsPort", self.listen.metrics_port),
            ("hosts.a2aPort", self.hosts.a2a_port),
        ] {
            if port == 0 {
                bail!("{key}: 0 is not a port");
            }
        }
        if self.listen.port == self.listen.metrics_port {
            bail!(
                "listen.port and listen.metricsPort are both on port {}: the activator's listeners each need a port of its own",
                self.listen.port
            );
        }
        let host_suffix = suffix("hosts.hostSuffix", &self.hosts.host_suffix)?;
        let cluster_suffix = suffix("hosts.clusterSuffix", &self.hosts.cluster_suffix)?;
        let r = &self.router;
        for (key, value) in [
            ("router.maxBodyBytes", r.max_body_bytes as u64),
            ("router.wakeTimeoutSecs", r.wake_timeout_secs),
            ("router.forwardTimeoutSecs", r.forward_timeout_secs),
            ("router.bodyReadTimeoutSecs", r.body_read_timeout_secs),
            ("router.streamIdleTimeoutSecs", r.stream_idle_timeout_secs),
            ("router.maxInFlight", r.max_in_flight as u64),
            ("router.retryAfterSecs", u64::from(r.retry_after_secs)),
            ("router.maxCardBytes", r.max_card_bytes as u64),
            ("cards.refreshSecs", self.cards.refresh_secs),
        ] {
            if value == 0 {
                bail!("{key}: at least 1");
            }
        }
        if r.max_stream_duration_secs == Some(0) {
            bail!("router.maxStreamDurationSecs: at least 1 (leave it out for no bound)");
        }
        if self.log.filter.trim().is_empty() {
            bail!("log.filter is empty: a `tracing` filter such as info is expected");
        }
        tracing_subscriber::EnvFilter::try_new(&self.log.filter)
            .map_err(|why| anyhow::anyhow!("log.filter is not a `tracing` filter ({why})"))?;
        let all = [0, 0, 0, 0];
        Ok(Settings {
            namespace: namespace.to_owned(),
            listen: SocketAddr::from((all, self.listen.port)),
            metrics: SocketAddr::from((all, self.listen.metrics_port)),
            cluster_suffix,
            a2a_port: self.hosts.a2a_port,
            card_refresh: Duration::from_secs(self.cards.refresh_secs),
            router: aap_activator::Settings {
                max_body_bytes: r.max_body_bytes,
                wake_timeout: Duration::from_secs(r.wake_timeout_secs),
                forward_timeout: Duration::from_secs(r.forward_timeout_secs),
                body_read_timeout: Duration::from_secs(r.body_read_timeout_secs),
                stream_idle_timeout: Duration::from_secs(r.stream_idle_timeout_secs),
                max_stream_duration: r.max_stream_duration_secs.map(Duration::from_secs),
                max_in_flight: r.max_in_flight,
                host_suffix: (!host_suffix.is_empty()).then_some(host_suffix),
                retry_after_secs: r.retry_after_secs,
                max_card_bytes: r.max_card_bytes,
                namespace: Some(namespace.to_owned()),
                ..aap_activator::Settings::default()
            },
            log_filter: self.log.filter,
            log_format: self.log.format,
        })
    }
}

/// A DNS suffix: empty, or `.`-separated labels of lowercase letters, digits and `-`, with the leading `.` added.
fn suffix(key: &str, text: &str) -> Result<String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(String::new());
    }
    let labels = text.trim_start_matches('.');
    if labels.is_empty() || !labels.split('.').all(is_dns_label) {
        bail!(
            "{key}: {text:?} is not a DNS suffix such as .svc or .svc.cluster.local (lowercase labels separated by dots)"
        );
    }
    Ok(format!(".{labels}"))
}

/// The JSON Schema of the file, generated from the types and committed as `activator.config.schema.json`; a test fails when the
/// two differ. `deny_unknown_fields` is what makes `additionalProperties: false` at every level.
///
/// # Errors
///
/// The schema cannot be written as JSON (it always can: this is a `Result` so that the caller says so rather than panicking).
pub fn schema() -> Result<String> {
    let schema = schemars::schema_for!(Config);
    let mut text = serde_json::to_string_pretty(&schema)
        .context("writing the activator configuration's schema")?;
    text.push('\n');
    Ok(text)
}

/// Read, parse and validate the file at `path`.
///
/// # Errors
///
/// [`LoadError::Unreadable`] when the file cannot be read, [`LoadError::Refused`] when it is refused.
pub fn load(path: &Path) -> Result<Settings, LoadError> {
    let text = crate::config::read(path)?;
    Config::parse(&text)
        .and_then(Config::validate)
        .with_context(|| format!("the configuration file {}", path.display()))
        .map_err(LoadError::Refused)
}

/// `/metrics` (the activator's counters, Prometheus text), `/healthz` (the process is up) and `/readyz` (the cards of the
/// namespace have been listed: before that the activator would wake an agent for a card it has not read yet).
pub fn operations(
    metrics: Arc<aap_activator::ActivatorMetrics>,
    cards: aap_activator_kubernetes::KubernetesCards,
) -> Router {
    Router::new()
        .route(
            "/metrics",
            get(
                |State((metrics, _)): State<(
                    Arc<aap_activator::ActivatorMetrics>,
                    aap_activator_kubernetes::KubernetesCards,
                )>| async move {
                    (
                        [(
                            header::CONTENT_TYPE,
                            "text/plain; version=0.0.4; charset=utf-8",
                        )],
                        metrics.render(),
                    )
                },
            ),
        )
        .route("/healthz", get(|| async { "ok\n" }))
        .route(
            "/readyz",
            get(
                |State((_, cards)): State<(
                    Arc<aap_activator::ActivatorMetrics>,
                    aap_activator_kubernetes::KubernetesCards,
                )>| async move {
                    if cards.ready() {
                        (StatusCode::OK, "ready\n")
                    } else {
                        (
                            StatusCode::SERVICE_UNAVAILABLE,
                            "the agents have not been listed yet\n",
                        )
                    }
                    .into_response()
                },
            ),
        )
        .with_state((metrics, cards))
}

/// Serve `router` on `addr` until `stop` says so.
async fn serve(
    addr: SocketAddr,
    router: Router,
    mut stop: tokio::sync::watch::Receiver<bool>,
) -> Result<()> {
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .with_context(|| format!("binding {addr}"))?;
    tracing::info!(%addr, "listening");
    axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            let _ = stop.wait_for(|stopped| *stopped).await;
        })
        .await
        .with_context(|| format!("serving {addr}"))
}

/// How long a stop waits for the connections still open (a streamed answer may never end) inside the 30 s of
/// `terminationGracePeriodSeconds`.
const DRAIN: Duration = Duration::from_secs(25);

/// `operator activator`: connect to the cluster, compose the three adapters with the router, and serve until SIGTERM or SIGINT.
///
/// # Errors
///
/// The cluster cannot be reached, an adapter cannot be built, a port cannot be bound, or a listener or the watch ends.
pub async fn run(settings: Settings) -> Result<()> {
    let client = kube::Client::try_default()
        .await
        .context("connecting to the cluster")?;
    let direct =
        aap_activator_kubernetes::Direct::in_cluster(&settings.cluster_suffix, settings.a2a_port);
    let cards = aap_activator_kubernetes::KubernetesCards::new(client.clone(), direct.clone())
        .context("building the card source's HTTP client")?
        .with_refresh(settings.card_refresh);
    let upstream = aap_activator_kubernetes::KubernetesUpstream::new(direct)
        .context("building the upstream's HTTP client")?;
    let releases = aap_activator_kubernetes::KubernetesReleases::new(client.clone());
    let waker = aap_activator_kubernetes::KubernetesWaker::new(client);
    let activator = aap_activator::Activator::with_releases(
        waker,
        upstream,
        cards.clone(),
        releases,
        settings.router,
    );
    tracing::info!(namespace = %settings.namespace, "the activator serves one namespace");

    let (stop, stopped) = tokio::sync::watch::channel(false);
    let mut watch = tokio::spawn(cards.watch(&settings.namespace));
    let mut traffic = tokio::spawn(serve(settings.listen, activator.router(), stopped.clone()));
    let mut operations = tokio::spawn(serve(
        settings.metrics,
        operations(activator.metrics(), cards),
        stopped,
    ));
    // A task that ends is a failure: the listeners and the watch run until they are told to stop.
    let ended = |name: &str, joined: Result<Result<()>, tokio::task::JoinError>| match joined {
        Ok(Ok(())) => Err(anyhow::anyhow!("the {name} ended")),
        Ok(Err(e)) => Err(e),
        Err(e) => Err(anyhow::anyhow!("the {name} stopped: {e}")),
    };
    let result = tokio::select! {
        () = crate::run::termination() => {
            tracing::info!("stopping");
            Ok(())
        }
        joined = &mut traffic => ended("listener of the agents' traffic", joined),
        joined = &mut operations => ended("listener of the metrics", joined),
        joined = &mut watch => ended("watch of the agents", joined.map(Ok)),
    };
    stop.send_replace(true);
    if result.is_ok()
        && tokio::time::timeout(DRAIN, async {
            let _ = tokio::join!(&mut traffic, &mut operations);
        })
        .await
        .is_err()
    {
        tracing::warn!("connections were still open after {DRAIN:?}: closing them");
    }
    watch.abort();
    traffic.abort();
    operations.abort();
    result
}
