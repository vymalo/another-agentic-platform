//! The configuration file of `operator run` (ANR-962, AD-064): one YAML document, read at start, and refused whole when
//! anything in it is wrong.
//!
//! **There is no secret in it.** The registry's token, the tracing headers and everything else that is secret is a
//! reference ([`SecretRef`](aap_trace_otlp::SecretRef)): a file a Secret is mounted at, or a variable. An unknown key is
//! refused at every level (`deny_unknown_fields` throughout), so that a misspelt key stops the operator at start and does
//! not leave a setting on its default; `version` is required and must be 1, so that a file of another shape says so.
//!
//! `operator run --check` loads and validates the file, and resolves no reference it names (a Secret is mounted in the pod,
//! not on the machine that checks the chart): it exits 0, or [`EXIT_CONFIG`] when the file is refused.

use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use aap_api::AccessTierCap;
use aap_domain::{ContainerResources, RunPodSettings};
use aap_trace_otlp::{OtlpSection, SecretRef};
use anyhow::{Context, Result, bail};
use serde::Deserialize;

/// The version of the file this binary reads. A file that says another one is refused.
pub const VERSION: u32 = 1;

/// `EX_CONFIG` of `sysexits.h`: `operator run --check` exits with it when the file is refused, and `operator run` too.
pub const EXIT_CONFIG: u8 = 78;

/// The path the chart mounts the file at, and the default of `--config`.
pub const DEFAULT_PATH: &str = "/etc/aap-operator/config.yaml";

/// The file, as it is read. [`validate`](Config::validate) says whether the operator can work with it.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    /// 1. Required: a file of another shape is not read as this one.
    pub version: u32,
    /// Where the three listeners are.
    #[serde(default)]
    pub listen: ListenSection,
    /// Which namespaces are watched.
    #[serde(default)]
    pub watch: WatchSection,
    /// The timers of a pass and the number of passes at once.
    #[serde(default)]
    pub reconcile: ReconcileSection,
    /// The agent registry.
    #[serde(default)]
    pub registry: RegistrySection,
    /// What an agent gets when its config names nothing.
    #[serde(default)]
    pub defaults: DefaultsSection,
    /// The deployment's settings for run pods (slice D15a). Absent: this operator has no run pods.
    #[serde(default)]
    pub run_pods: Option<RunPodSettings>,
    /// Probing the MCP servers of `ToolProvider`s (K3b).
    #[serde(default)]
    pub tool_probe: ToolProbeSection,
    /// What the operator keeps of a deleted agent's store (ANR-770).
    #[serde(default)]
    pub retention: RetentionSection,
    /// Asking each agent what work it holds (AD-058 P2c).
    #[serde(default)]
    pub activity: ActivitySection,
    /// The drain of a release's old revisions (R4b): its own switch, off by default.
    #[serde(default)]
    pub drain: DrainSection,
    /// How many `AgentRevision` snapshots of a released service the operator keeps (AD-088).
    #[serde(default)]
    pub revisions: RevisionsSection,
    /// Where an agent that asks for a GitHub identity finds its App (ADR 0131). Absent: none can.
    #[serde(default)]
    pub github_apps: Option<GithubAppsSection>,
    /// The activator that fronts sleeping agents (AD-058, AD-087): where its pods are. **Required while `activity.enabled`**: an
    /// agent that sleeps must have something to wake it. Absent: no activator, and no agent's Service ever routes to one.
    #[serde(default)]
    pub activator: Option<ActivatorSection>,
    /// Signing a run's model calls (AD-063, ANR-1656): the deployment's half. Absent, or with no `issuerUrl`: this
    /// deployment signs nothing and nothing of it is rendered.
    #[serde(default)]
    pub signing: Option<SigningSection>,
    /// The providers an `AgentRoute` may name (AD-090): `routes.providers.<name>`. Absent or empty: the operator watches no route.
    #[serde(default)]
    pub routes: RoutesSection,
    /// The `Lease` of a leader election (K7a).
    #[serde(default)]
    pub leader_election: LeaderElectionSection,
    /// The pod-minute meter (ANR-1103, AD-069): off by default.
    #[serde(default)]
    pub metering: MeteringSection,
    /// The one shared PostgreSQL cluster a service may ask for a database on (`store.postgres.shared`, AD-024 amended). Absent: this
    /// operator has none, and a service that asks is `StoreReady: False`.
    #[serde(default)]
    pub shared_postgres: Option<SharedPostgresSection>,
    /// The log.
    #[serde(default)]
    pub log: LogSection,
    /// Traces (K5): the `telemetry.otlp` section, as the `OTEL_*` variables would say it.
    #[serde(default)]
    pub telemetry: TelemetrySection,
}

/// `listen`: the three ports.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListenSection {
    /// Where `/healthz` and `/readyz` are served.
    #[serde(default = "default_health")]
    pub health: SocketAddr,
    /// Where `/metrics` is served.
    #[serde(default = "default_metrics")]
    pub metrics: SocketAddr,
    /// Where the agent registry is served (only with a token). `HOST`/`PORT` fill it when the file leaves it out.
    #[serde(default = "registry")]
    pub registry: SocketAddr,
}

impl Default for ListenSection {
    fn default() -> Self {
        Self {
            health: default_health(),
            metrics: default_metrics(),
            // The env-aware one: an absent `listen` block must take `HOST`/`PORT` too, not only an absent
            // `listen.registry` key (ANR-1564).
            registry: registry(),
        }
    }
}

fn default_health() -> SocketAddr {
    SocketAddr::from(([0, 0, 0, 0], 8081))
}

fn default_metrics() -> SocketAddr {
    SocketAddr::from(([0, 0, 0, 0], 9090))
}

fn default_registry() -> SocketAddr {
    SocketAddr::from(([0, 0, 0, 0], 8080))
}

/// The registry's listener: the file's `listen.registry` when it says one, else `HOST` and `PORT` (ANR-1564, AD-064
/// amended), else the default. `serde` calls this only when the key is **absent**, which is the precedence the card
/// asks for: a file that names it — even the default address — wins.
fn registry() -> SocketAddr {
    host_and_port()
        .ok()
        .flatten()
        .unwrap_or_else(default_registry)
}

/// `HOST` and `PORT`, the pair a platform that randomises a listen address sets: **both or neither**, and a pair that
/// does not make an address is refused at load rather than silently ignored. An IPv6 host is bracketed (`::` becomes
/// `[::]:8080`). The API's `config.rs` carries the same helper: the two binaries share no crate.
pub fn host_and_port() -> Result<Option<SocketAddr>, String> {
    let (Ok(host), Ok(port)) = (std::env::var("HOST"), std::env::var("PORT")) else {
        return Ok(None);
    };
    let (host, port) = (host.trim(), port.trim());
    if host.is_empty() || port.is_empty() {
        return Ok(None);
    }
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    format!("{host}:{port}").parse().map(Some).map_err(|_| {
        format!("HOST and PORT are set but do not make a listen address: {host} and {port}")
    })
}

/// `watch`: the namespaces.
#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WatchSection {
    /// The namespaces to watch, in order: **the first is the primary**, which names the cluster-scoped objects of run
    /// pods and the API's `defaults.namespace`. Empty: every namespace, which needs a `ClusterRole` the chart does not make.
    #[serde(default)]
    pub namespaces: Vec<String>,
}

/// `reconcile`: the timers and the concurrency.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReconcileSection {
    /// Services reconciled at the same time, per controller and per watched namespace. At least 1.
    #[serde(default = "default_concurrency")]
    pub concurrency: u16,
    /// Seconds one pass over one object may take.
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
    /// Seconds between looks at a service that is Ready or Suspended.
    #[serde(default = "default_resync")]
    pub resync_secs: u64,
    /// Seconds between looks at a service that is rolling out, unwell, or held by a foreign object.
    #[serde(default = "default_resync_pending")]
    pub resync_pending_secs: u64,
}

impl Default for ReconcileSection {
    fn default() -> Self {
        Self {
            concurrency: default_concurrency(),
            timeout_secs: default_timeout(),
            resync_secs: default_resync(),
            resync_pending_secs: default_resync_pending(),
        }
    }
}

fn default_concurrency() -> u16 {
    4
}

fn default_timeout() -> u64 {
    60
}

fn default_resync() -> u64 {
    300
}

fn default_resync_pending() -> u64 {
    15
}

/// `registry`: the agent registry.
#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RegistrySection {
    /// The URL of the registry document itself, sent as its `anchor`. Absent or empty: no `anchor`.
    #[serde(default)]
    pub public_url: Option<String>,
    /// The file (or variable) that holds the bearer token. **No token, no registry**: nothing is served on its port and
    /// every service is `Listed: False`, reason `RegistryDisabled` (fail closed). Read once, at start.
    #[serde(default, deserialize_with = "token_ref")]
    pub token: Option<SecretRef>,
}

/// `registry.token`, with the key in the message when the value is not a reference: a string there may be the token, so
/// the message never quotes it.
fn token_ref<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<SecretRef>, D::Error> {
    use serde::de::Error as _;
    Option::<SecretRef>::deserialize(deserializer)
        .map_err(|_| D::Error::custom("token: a reference is { file: /path } or { env: NAME }"))
}

/// `defaults`: what an agent that names nothing gets.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DefaultsSection {
    /// The image of an agent whose `AgentConfig` names none (AD-029): `repository:tag@sha256:…`.
    #[serde(default)]
    pub agent_image: Option<String>,
    /// The `RuntimeClass` of every agent's own pod (K14a, AD-052): the name of an object the cluster administrator made.
    #[serde(default)]
    pub agent_runtime_class: Option<String>,
    /// The claims the deployment allows as an agent's package cache (K1). Empty: no agent may have one.
    #[serde(default)]
    pub cache_allowed_claims: Vec<String>,
    /// The highest access tier an `AgentConfig` may ask for (K1).
    #[serde(default)]
    pub max_access_tier: AccessTierCap,
}

impl Default for DefaultsSection {
    fn default() -> Self {
        Self {
            agent_image: None,
            agent_runtime_class: None,
            cache_allowed_claims: Vec::new(),
            max_access_tier: AccessTierCap::Auto,
        }
    }
}

/// `toolProbe`: the MCP probe of a `ToolProvider`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolProbeSection {
    /// Probe the servers (`initialize` and `tools/list`) and write the reachability and tool names into the provider's
    /// status. Off: no request is made and the status has no `Reachable` condition.
    #[serde(default)]
    pub enabled: bool,
    /// How long one probe may take, in seconds (1 to 60).
    #[serde(default = "default_probe_timeout")]
    pub timeout_secs: u64,
}

impl Default for ToolProbeSection {
    fn default() -> Self {
        Self {
            enabled: false,
            timeout_secs: default_probe_timeout(),
        }
    }
}

fn default_probe_timeout() -> u64 {
    5
}

/// `signing`: where a run's signer asks for its certificate, the audience of its projected token, and the image that signs
/// (AD-063, ANR-1656). Nothing renders it yet: slice G4 does, and the deployment states it here first so that a chart can
/// render it and `--check` can refuse a half-set block.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SigningSection {
    /// The credential broker's base URL: the signer posts to `{url}/internal/runs/{run}/certificate`. An absolute `http`
    /// or `https` URL, with no query, no fragment and no credentials. Set with `audience` and `sidecarImage` or not at all.
    #[serde(default)]
    pub issuer_url: Option<String>,
    /// The audience of the projected service-account token the signer presents, so that the broker's `TokenReview` can
    /// tell which agent asks. 1 to 256 bytes, no white space at its ends.
    #[serde(default)]
    pub audience: Option<String>,
    /// The `run-signer` image (adam-rs `bin/run-signer`), pinned by tag and digest like `defaults.agentImage`.
    #[serde(default)]
    pub sidecar_image: Option<String>,
    /// The sidecar's CPU and memory. Absent: the chart's defaults.
    #[serde(default)]
    pub sidecar_resources: Option<ContainerResources>,
}

/// `activity`: the HTTP activity source (AD-058 P2c), which asks each agent `GET /internal/activity` for the idle controller.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActivitySection {
    /// Build the source. **Off by default**: no request is made. On, `token` is required, because the agents refuse a request
    /// without their bearer.
    #[serde(default)]
    pub enabled: bool,
    /// The port agents serve `/internal/activity` on: 1024 to 65535, never 8080 (the A2A port). 8081 by default.
    #[serde(default = "default_activity_port")]
    pub port: u16,
    /// How long one question may take, in seconds (1 to 30). An agent that does not answer by then counts as busy.
    #[serde(default = "default_activity_timeout")]
    pub timeout_secs: u64,
    /// The bearer the agents accept, by reference (a mounted Secret key). Read once at start, never logged. **One token for the
    /// whole deployment** (ANR-Q142): it must not contain a comma, because an agent splits its list of bearers on commas.
    #[serde(default, deserialize_with = "token_ref")]
    pub token: Option<SecretRef>,
    /// The Secret key the **agents' pods** read the same bearer from (`ACTIVITY_BEARER_TOKENS`). The operator never reads a
    /// Secret (AD-024): a Secret of this name must exist in every namespace it watches, with this key. Required while
    /// `enabled`, refused otherwise.
    #[serde(default)]
    pub agent_tokens_secret: Option<AgentTokensSecret>,
    /// Where the operator's own pods are, so an agent's NetworkPolicy lets exactly them reach the listener. Required while
    /// `enabled`, refused otherwise.
    #[serde(default)]
    pub operator_pod: Option<OperatorPod>,
}

/// `drain`: retire a release's old revision once the agent says it has no open runs (AD-059, R4b). **Off by default**, and not
/// the same switch as `activity.enabled`: that one makes the idle loop, this one makes the drain controller.
///
/// On, a revision that left its release (`Draining`) is kept at one ready replica at least, is asked on its own Service
/// (`GET /internal/activity/revision`, with the activity bearer) and is deleted on a positive "drained" and never on a
/// guess, and its service is looked at again every `reconcile.resyncPendingSecs`. The agents' listener, bearer and
/// NetworkPolicy are the `activity` block's, so `activity.enabled` is required.
#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DrainSection {
    /// Run the drain controller. Needs `activity.enabled`: it asks over the activity listener, with its bearer.
    #[serde(default)]
    pub enabled: bool,
}

/// `routes` (AD-090): how an `AgentRoute` is made real. A route names one provider of this file by its key (`providerRef.name`);
/// a provider is **not** an object of the cluster, so what a route may reach is the operator's file and nobody else's.
#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RoutesSection {
    /// The providers, at most 16, each under a name that is a DNS label. None: no route is watched, and a route is left as it was made.
    #[serde(default)]
    pub providers: std::collections::BTreeMap<String, RouteProviderSection>,
}

/// What a route provider is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RouteProviderKind {
    /// An `Ingress` per route and an additive `NetworkPolicy`.
    Ingress,
    /// Judge the route and expose nothing: its `Programmed` is `False`, reason `NotExposed`.
    None,
}

/// One entry of `routes.providers`. Every key but `kind` is the `ingress` provider's: a `none` provider takes none.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RouteProviderSection {
    /// `ingress` or `none`. Gateway API is not built.
    pub kind: RouteProviderKind,
    /// `spec.ingressClassName` of every Ingress. Absent: the cluster's default class.
    #[serde(default)]
    pub ingress_class_name: Option<String>,
    /// Annotations put on every Ingress this provider makes (a controller's TLS issuer, say). A route cannot add one. A key that
    /// carries configuration into the controller (it has `snippet` in it) is refused.
    #[serde(default)]
    pub annotations: std::collections::BTreeMap<String, String>,
    /// Whether a route may say `visibility.public: true`. **Off by default**: a public route is then `Accepted: False`.
    #[serde(default)]
    pub allow_public: bool,
    /// The pods of the ingress controller, which the route's NetworkPolicy admits to the agent's pods, and only beside a
    /// policy the agent has. None: no policy is made.
    #[serde(default)]
    pub peers: Vec<RoutePeerSection>,
}

/// A peer of a route's NetworkPolicy: the ingress controller's pods. At least one selector is set.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RoutePeerSection {
    /// Labels of the namespace the pods run in.
    #[serde(default)]
    pub namespace_labels: std::collections::BTreeMap<String, String>,
    /// Labels of the pods.
    #[serde(default)]
    pub pod_labels: std::collections::BTreeMap<String, String>,
}

/// A route provider, as the file stated it and `validate` checked it.
#[derive(Clone, Debug)]
pub enum RouteProviderSetting {
    /// The `none` provider.
    None,
    /// The `ingress` provider.
    Ingress(aap_route_ingress::IngressConfig),
}

/// The most providers the file names: a route names one, and a longer list is a template gone wrong.
const MAX_ROUTE_PROVIDERS: usize = 16;

/// `revisions`: the retention of the `AgentRevision` snapshots the operator writes for a service that has `spec.release` (AD-088).
///
/// The operator keeps the newest `keep` of a service, and, besides them, every revision a release channel names and every one that
/// is still draining. It deletes the others.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RevisionsSection {
    /// How many of the newest snapshots of one service to keep, 1 to 500.
    #[serde(default = "default_revisions_keep")]
    #[schemars(range(min = 1, max = 500))]
    pub keep: u32,
}

impl Default for RevisionsSection {
    fn default() -> Self {
        Self {
            keep: default_revisions_keep(),
        }
    }
}

fn default_revisions_keep() -> u32 {
    20
}

/// `githubApps`: where an agent that asks for a GitHub identity (`github.identity`, ADR 0131) finds its App: the Platform
/// API's `/github-app/resolve-for`. Absent: no agent can ask, and one that does is `ConfigInvalid` and says why.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GithubAppsSection {
    /// The Platform API's origin, `http(s)://host[:port]`, no path.
    pub url: String,
    /// A file with the bearer the operator asks with, read at each question (a rotated Secret needs no restart). The token
    /// holds the permission `github-app:resolve` and nothing else.
    pub token_file: String,
}

/// [`GithubAppsSection`], checked. The file is read at each question, not here.
#[derive(Clone, Debug)]
pub struct GithubApps {
    /// The Platform API's origin.
    pub url: url::Url,
    /// The token's file.
    pub token_file: std::path::PathBuf,
}

fn github_apps(section: Option<GithubAppsSection>) -> Result<Option<GithubApps>> {
    let Some(s) = section else { return Ok(None) };
    let url = url::Url::parse(s.url.trim())
        .ok()
        .filter(|u| {
            matches!(u.scheme(), "http" | "https")
                && u.host_str().is_some()
                && u.path() == "/"
                && u.query().is_none()
                && u.fragment().is_none()
        })
        .ok_or_else(|| {
            anyhow::anyhow!(
                "githubApps.url: {:?} is not an http:// or https:// origin with no path",
                s.url
            )
        })?;
    let token_file = std::path::PathBuf::from(s.token_file.trim());
    if !token_file.is_absolute() {
        bail!(
            "githubApps.tokenFile: {} is not an absolute path (the chart mounts it)",
            token_file.display()
        );
    }
    Ok(Some(GithubApps { url, token_file }))
}

/// `activator`: the pods of the activator that fronts a sleeping agent, as an agent's NetworkPolicy and Service name them. The
/// activator is the `activator` command of this binary, in the namespace it serves (one per namespace, ANR-Q135).
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActivatorSection {
    /// Labels every one of the activator's pods carries: the selector of the agent's own Service while it sleeps, and the
    /// peer its NetworkPolicy admits to `<name>-direct`. Never empty: an empty selector selects every pod of the namespace.
    pub labels: std::collections::BTreeMap<String, String>,
}

/// `activity.agentTokensSecret`: a key of a Secret, by name.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentTokensSecret {
    /// The Secret's name.
    pub name: String,
    /// The key that holds the bearer.
    pub key: String,
}

/// `activity.operatorPod`: the operator's pods, as an agent's NetworkPolicy names them.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OperatorPod {
    /// The operator's namespace.
    pub namespace: String,
    /// Labels every one of the operator's pods carries. Never empty: an empty selector admits every pod of the namespace.
    pub labels: std::collections::BTreeMap<String, String>,
}

impl Default for ActivitySection {
    fn default() -> Self {
        Self {
            enabled: false,
            port: default_activity_port(),
            timeout_secs: default_activity_timeout(),
            token: None,
            agent_tokens_secret: None,
            operator_pod: None,
        }
    }
}

fn default_activity_port() -> u16 {
    8081
}

fn default_activity_timeout() -> u64 {
    3
}

/// `sharedPostgres`: the cluster that holds one database and one role for each agent that asks for `store.postgres.shared`.
///
/// The file holds no credential: the administrator's connection string is in a file of the operator's own pod (a Secret the chart
/// mounts), so the operator needs no right to read a Secret (AD-024).
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SharedPostgresSection {
    /// The absolute path of the file that holds the administrator's connection string, read at each connection. The role needs
    /// `CREATEDB` and `CREATEROLE`, and in PostgreSQL 16 or later may make a database owned by a role it made (the cluster's
    /// superuser does).
    #[serde(default)]
    pub admin_uri_file: Option<String>,
    /// The absolute path of a file of root certificates (PEM). Set: the operator's connection to the cluster uses TLS and checks the
    /// server's certificate against them. Absent: no TLS.
    #[serde(default)]
    pub admin_ca_file: Option<String>,
    /// The host of the cluster's read-write service as an agent's pod resolves it, written in each agent's connection string.
    #[serde(default)]
    pub host: Option<String>,
    /// Its port.
    #[serde(default = "default_pg_port")]
    pub port: u16,
    /// `disable` or `verify-full`: the `sslmode` of each agent's connection string. `verify-full` needs a root certificate the
    /// agent's pod can read: see `agentSslRootCert`.
    #[serde(default = "default_pg_ssl")]
    pub agent_ssl_mode: String,
    /// The `sslrootcert` of each agent's connection string: a path in the agent's pod, or `system` for the system's roots. Only
    /// with `verify-full`.
    #[serde(default)]
    pub agent_ssl_root_cert: Option<String>,
}

fn default_pg_port() -> u16 {
    5432
}

fn default_pg_ssl() -> String {
    "disable".to_owned()
}

/// `sharedPostgres`, checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedPostgres {
    /// The file of the administrator's connection string.
    pub admin_uri_file: std::path::PathBuf,
    /// The file of root certificates for the operator's own connection, when it uses TLS.
    pub admin_ca_file: Option<std::path::PathBuf>,
    /// The host in an agent's connection string.
    pub host: String,
    /// The port in it.
    pub port: u16,
    /// Its `sslmode`.
    pub agent_ssl: aap_store_postgres::SslMode,
    /// Its `sslrootcert`.
    pub agent_root_cert: Option<String>,
}

/// `metering`: the pod-minute meter (ANR-1103, AD-069). **Off by default**, and then nothing here is read or asked.
///
/// On, the operator sends one usage line per pod and whole minute to the OpenTelemetry Collector, for the account the
/// orchestrator's broker names for the run. The file holds no secret: the broker's bearer is a reference.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MeteringSection {
    /// Run the meter. On, `broker` and `collector` are required and `runPods.nodeType` must admit exactly one value.
    #[serde(default)]
    pub enabled: bool,
    /// The `source` of every line: a constant of the deployment, the same on every replica (`[A-Za-z0-9._:/-]`, at most 128).
    #[serde(default = "default_metering_source")]
    pub source: String,
    /// How often the meter looks at the pods, in seconds (5 to 300).
    #[serde(default = "default_metering_period")]
    pub period_secs: u64,
    /// The orchestrator's broker, which says which account a run belongs to.
    #[serde(default)]
    pub broker: MeteringBrokerSection,
    /// The OpenTelemetry Collector the lines go to (OTLP/HTTP JSON logs).
    #[serde(default)]
    pub collector: MeteringCollectorSection,
}

impl Default for MeteringSection {
    fn default() -> Self {
        Self {
            enabled: false,
            source: default_metering_source(),
            period_secs: default_metering_period(),
            broker: MeteringBrokerSection::default(),
            collector: MeteringCollectorSection::default(),
        }
    }
}

fn default_metering_source() -> String {
    "aap-operator".to_owned()
}

fn default_metering_period() -> u64 {
    30
}

/// `metering.broker`: the route `GET <url>/internal/runs/<run>/account`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MeteringBrokerSection {
    /// The broker's base URL (`http://broker.ns.svc:8080`): `http` or `https`, no credentials, query or fragment.
    #[serde(default)]
    pub url: Option<String>,
    /// The meter's bearer, by reference (a mounted Secret key). Read once at start, never logged.
    #[serde(default, deserialize_with = "token_ref")]
    pub token: Option<SecretRef>,
    /// One question's time limit, in seconds (1 to 60).
    #[serde(default = "default_broker_timeout")]
    pub timeout_secs: u64,
}

impl Default for MeteringBrokerSection {
    fn default() -> Self {
        Self {
            url: None,
            token: None,
            timeout_secs: default_broker_timeout(),
        }
    }
}

fn default_broker_timeout() -> u64 {
    5
}

/// `metering.collector`: the OTLP/HTTP endpoint (`<endpoint>/v1/logs`) and the sink's bounds.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MeteringCollectorSection {
    /// The collector's base URL (`http://collector.ns.svc:4318`). `http` is allowed: it is in the cluster behind a NetworkPolicy.
    #[serde(default)]
    pub endpoint: Option<String>,
    /// A PEM bundle that is the only trust for an `https` endpoint. Absent: the platform roots.
    #[serde(default)]
    pub ca_file: Option<String>,
    /// Lines the queue holds before the meter is told to wait (1 to 1000000).
    #[serde(default = "default_collector_queue")]
    pub queue: usize,
    /// Lines in one POST (1 to 10000).
    #[serde(default = "default_collector_batch")]
    pub batch: usize,
    /// How long a part batch waits before it is sent, in seconds (1 to 3600).
    #[serde(default = "default_collector_interval")]
    pub interval_secs: u64,
    /// One POST's time limit, in seconds (1 to 300).
    #[serde(default = "default_collector_timeout")]
    pub timeout_secs: u64,
}

impl Default for MeteringCollectorSection {
    fn default() -> Self {
        Self {
            endpoint: None,
            ca_file: None,
            queue: default_collector_queue(),
            batch: default_collector_batch(),
            interval_secs: default_collector_interval(),
            timeout_secs: default_collector_timeout(),
        }
    }
}

fn default_collector_queue() -> usize {
    4096
}

fn default_collector_batch() -> usize {
    512
}

fn default_collector_interval() -> u64 {
    5
}

fn default_collector_timeout() -> u64 {
    10
}

/// `retention`: what a deleted agent leaves behind.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RetentionSection {
    /// Days the database and volumes of a deleted agent (`deletionPolicy: Retain`) are kept before they are deleted.
    /// `0` keeps them for ever and turns the sweep off.
    #[serde(default = "default_retention")]
    pub after_delete_days: u64,
}

impl Default for RetentionSection {
    fn default() -> Self {
        Self {
            after_delete_days: default_retention(),
        }
    }
}

fn default_retention() -> u64 {
    90
}

/// `leaderElection`: the `Lease` every replica campaigns for (K7a).
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LeaderElectionSection {
    /// Elect one replica to write. Off: this replica is the only one, and every pass writes.
    #[serde(default)]
    pub enabled: bool,
    /// The name of the `Lease`.
    #[serde(default = "default_lease_name")]
    pub name: String,
    /// The namespace of the `Lease`. Absent: the primary namespace, the first of `watch.namespaces`.
    #[serde(default)]
    pub namespace: Option<String>,
    /// How long the lease lives, in seconds: a holder that has not renewed for this long may be replaced.
    #[serde(default = "default_lease_secs")]
    pub lease_secs: u64,
    /// How often the holder renews the lease, in seconds.
    #[serde(default = "default_renew_secs")]
    pub renew_secs: u64,
    /// How often a replica that is not the holder tries, in seconds.
    #[serde(default = "default_retry_secs")]
    pub retry_secs: u64,
}

impl Default for LeaderElectionSection {
    fn default() -> Self {
        Self {
            enabled: false,
            name: default_lease_name(),
            namespace: None,
            lease_secs: default_lease_secs(),
            renew_secs: default_renew_secs(),
            retry_secs: default_retry_secs(),
        }
    }
}

fn default_lease_name() -> String {
    "aap-operator".to_owned()
}

fn default_lease_secs() -> u64 {
    15
}

fn default_renew_secs() -> u64 {
    10
}

fn default_retry_secs() -> u64 {
    2
}

/// How a log line is written (`log.format`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    /// One JSON object per line, with no colour. The default.
    #[default]
    Json,
    /// The human-readable line, with colour.
    Text,
}

/// `log`: the filter and the format of the log.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LogSection {
    /// A `tracing` filter, such as `info,kube=warn,aap_controller=debug`. `info` when absent.
    #[serde(default = "default_filter")]
    pub filter: String,
    /// `json` (one object per line, no colour) or `text`. `json` when absent.
    #[serde(default)]
    pub format: LogFormat,
}

impl Default for LogSection {
    fn default() -> Self {
        Self {
            filter: default_filter(),
            format: LogFormat::default(),
        }
    }
}

fn default_filter() -> String {
    "info".to_owned()
}

/// `telemetry`: the traces.
#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TelemetrySection {
    /// The OTLP/HTTP endpoint and what to send with it. Absent: no span is made.
    #[serde(default)]
    pub otlp: Option<OtlpSection>,
}

/// A configuration the operator can work with.
#[derive(Debug)]
pub struct Settings {
    /// Where the three listeners are.
    pub listen: Listen,
    /// The namespaces to watch, in order; `None` is every namespace.
    pub namespaces: Option<Vec<String>>,
    /// The timers and the concurrency.
    pub reconcile: Reconcile,
    /// The registry.
    pub registry: Registry,
    /// What an agent that names nothing gets.
    pub defaults: Defaults,
    /// The run pods' settings, when the deployment has them.
    pub run_pods: Option<RunPodSettings>,
    /// The MCP probe.
    pub tool_probe: ToolProbe,
    /// Days a deleted agent's store is kept (`0`: for ever).
    pub retention_after_delete_days: u64,
    /// The activity source.
    pub activity: Activity,
    /// Whether the drain controller runs (`drain.enabled`).
    pub drain: bool,
    /// How many snapshots of a released service are kept (`revisions.keep`).
    pub revisions_keep: usize,
    /// Where the App of an agent that asks for a GitHub identity is found, when the file names it.
    pub github_apps: Option<GithubApps>,
    /// The labels of the activator's pods, when the deployment has one (AD-087).
    pub activator: Option<Activator>,
    /// Signing a run's model calls (AD-063, ANR-1656). `None`: this deployment signs nothing.
    pub signing: Option<Signing>,
    /// The election.
    pub leader: Leader,
    /// The route providers, by the name a route's `providerRef` gives (AD-090). Empty: no route controller runs.
    pub routes: std::collections::BTreeMap<String, RouteProviderSetting>,
    /// The pod-minute meter, when `metering.enabled` is set.
    pub metering: Option<Metering>,
    /// The shared PostgreSQL cluster, when the file names one.
    pub shared_postgres: Option<SharedPostgres>,
    /// The `tracing` filter.
    pub log_filter: String,
    /// How a line of the log is written.
    pub log_format: LogFormat,
    /// The traces, as the section says them (no header read yet).
    pub telemetry: Option<OtlpSection>,
}

/// Signing, as the file stated it and `validate` checked it (AD-063, ANR-1656).
#[derive(Clone, Debug)]
pub struct Signing {
    /// The broker's base URL (`RUN_CERT_ISSUER_URL`).
    pub issuer_url: String,
    /// The audience of the projected token the signer presents (`VolumeSource::AudienceToken`).
    pub audience: String,
    /// The `run-signer` image.
    pub sidecar_image: String,
    /// The sidecar's CPU and memory.
    pub sidecar_resources: Option<ContainerResources>,
}

/// The three listeners.
#[derive(Clone, Copy, Debug)]
pub struct Listen {
    pub health: SocketAddr,
    pub metrics: SocketAddr,
    pub registry: SocketAddr,
}

/// The timers of a pass and the number of passes at once.
#[derive(Clone, Copy, Debug)]
pub struct Reconcile {
    pub concurrency: u16,
    pub timeout: Duration,
    pub resync: Duration,
    pub resync_pending: Duration,
}

/// The registry.
#[derive(Clone, Debug)]
pub struct Registry {
    pub public_url: Option<String>,
    pub token: Option<SecretRef>,
}

/// What an agent that names nothing gets.
#[derive(Clone, Debug)]
pub struct Defaults {
    pub agent_image: Option<String>,
    pub agent_runtime_class: Option<String>,
    pub cache_allowed_claims: Vec<String>,
    pub max_access_tier: AccessTierCap,
}

/// The MCP probe.
#[derive(Clone, Copy, Debug)]
pub struct ToolProbe {
    pub enabled: bool,
    pub timeout: Duration,
}

/// The activity source.
#[derive(Clone, Debug)]
pub struct Activity {
    pub enabled: bool,
    pub port: u16,
    pub timeout: Duration,
    pub token: Option<SecretRef>,
    /// What the agents' specs carry (port, Secret key, the operator's pods): `Some` exactly when `enabled`.
    pub externals: Option<aap_domain::ActivityExternals>,
}

/// The activator's pods, checked: at least one label, each with a key and a value.
#[derive(Clone, Debug)]
pub struct Activator {
    pub labels: std::collections::BTreeMap<String, String>,
}

/// The meter's settings, checked: only built when `metering.enabled` is true.
#[derive(Clone, Debug)]
pub struct Metering {
    /// The `source` of every line.
    pub source: String,
    /// The node label whose value is the node type (`runPods.nodeType.labelKey`).
    pub node_type_label_key: String,
    /// How often the pods are looked at.
    pub period: Duration,
    /// The broker's base URL.
    pub broker_url: url::Url,
    /// The broker's bearer, by reference.
    pub broker_token: SecretRef,
    /// One question's time limit.
    pub broker_timeout: Duration,
    /// The collector, with the sink's bounds.
    pub collector: aap_usage_otlp::UsageOtlpSettings,
}

/// The election, with the timings still as the file gave them (the provider's `Timings` needs the runtime feature).
#[derive(Clone, Debug)]
pub struct Leader {
    pub enabled: bool,
    pub name: String,
    pub namespace: Option<String>,
    pub lease_secs: u64,
    pub renew_secs: u64,
    pub retry_secs: u64,
}

impl Config {
    /// Read a file's text.
    ///
    /// # Errors
    ///
    /// The text is not YAML, or is not this file: a key it does not have, a value of the wrong type, a missing block.
    pub fn parse(text: &str) -> Result<Self> {
        serde_yaml::from_str(text).context("the configuration is not valid")
    }

    /// Whether the operator can work with this file, and the settings if it can.
    ///
    /// # Errors
    ///
    /// The first setting that is wrong, named: a version that is not 1, a name that is not a DNS label, an image with
    /// white space, timings the election cannot honour, run pods whose settings fail their checks, a filter `tracing`
    /// does not parse, a trace section the exporter could not use.
    /// `signing`: the three required keys are set together or the block is absent, and each says what it must (AD-063,
    /// ANR-1656). Nothing renders it yet (slice G4), so a deployment can state it and a chart can render it without any
    /// pod changing.
    fn signing_settings(&self) -> Result<Option<Signing>> {
        let Some(section) = &self.signing else {
            return Ok(None);
        };
        // An empty block says nothing, as an absent one does (and all three blank is a template's, nothing filled in). A block
        // that names only its resources is not empty: it is a deployment that set a sidecar's limits and no sidecar.
        let nothing_named = section
            .issuer_url
            .as_deref()
            .is_none_or(|v| v.trim().is_empty())
            && section
                .audience
                .as_deref()
                .is_none_or(|v| v.trim().is_empty())
            && section
                .sidecar_image
                .as_deref()
                .is_none_or(|v| v.trim().is_empty());
        if nothing_named {
            if section.sidecar_resources.is_some() {
                bail!(
                    "signing.sidecarResources: resources are set and issuerUrl, audience and sidecarImage are not, so no sidecar exists to give them to"
                );
            }
            return Ok(None);
        }
        let (Some(url), Some(audience), Some(image)) = (
            &section.issuer_url,
            &section.audience,
            &section.sidecar_image,
        ) else {
            bail!(
                "signing: issuerUrl, audience and sidecarImage are set together or not at all (a block with some of them is a deployment that believes it signs and does not)"
            );
        };
        let (url, audience, image) = (url.trim(), audience.trim(), image.trim());
        if url.is_empty() || audience.is_empty() || image.is_empty() {
            bail!(
                "signing: issuerUrl, audience and sidecarImage are each non-empty when the block is set"
            );
        }
        if !(url.starts_with("http://") || url.starts_with("https://"))
            || url.contains(char::is_whitespace)
            || url.contains('?')
            || url.contains('#')
        {
            bail!(
                "signing.issuerUrl: {url:?} is not an absolute http or https URL without a query, a fragment or white space"
            );
        }
        if audience.len() > 256 || audience.contains(char::is_whitespace) {
            bail!(
                "signing.audience: 1 to 256 bytes with no white space (a token audience, such as a broker's URL)"
            );
        }
        // The chart refuses anything but `repository:tag@sha256:<64 lowercase hex>`, and the operator's own `--check` must not
        // be laxer: the signer holds the run's key, so a moving reference would swap the signer under a run.
        if !is_pinned_image(image) {
            bail!(
                "signing.sidecarImage: {image:?} is not repository:tag@sha256:<64 lowercase hex>: the run-signer holds the run's key, and a moving reference would swap the signer under a run (the chart refuses the same)"
            );
        }
        Ok(Some(Signing {
            issuer_url: url.to_owned(),
            audience: audience.to_owned(),
            sidecar_image: image.to_owned(),
            sidecar_resources: section.sidecar_resources.clone(),
        }))
    }

    pub fn validate(self) -> Result<Settings> {
        if self.version != VERSION {
            bail!(
                "version: {} is not the version of this file ({VERSION})",
                self.version
            );
        }
        // A `HOST`/`PORT` pair that does not parse is refused here, so `--check` and the start say so (ANR-1564).
        host_and_port().map_err(|why| anyhow::anyhow!("{why}"))?;
        check_listeners(&self.listen, self.registry.token.is_some())?;
        let metering = self.metering_settings()?;
        let shared_postgres = self.shared_postgres_settings()?;
        // Read before any field is moved out of `self` (the leader election's block is taken by value below).
        let signing = self.signing_settings()?;

        let mut namespaces: Vec<String> = Vec::new();
        for name in &self.watch.namespaces {
            check_label("watch.namespaces", name)?;
            if namespaces.iter().any(|n| n == name) {
                bail!(
                    "watch.namespaces: {name:?} is given twice: a namespace is watched once, by one set of controllers"
                );
            }
            namespaces.push(name.clone());
        }
        let namespaces = (!namespaces.is_empty()).then_some(namespaces);

        let reconcile = self.reconcile;
        for (key, value) in [
            ("reconcile.concurrency", u64::from(reconcile.concurrency)),
            ("reconcile.timeoutSecs", reconcile.timeout_secs),
            ("reconcile.resyncSecs", reconcile.resync_secs),
            ("reconcile.resyncPendingSecs", reconcile.resync_pending_secs),
        ] {
            if value == 0 {
                bail!("{key}: at least 1");
            }
        }

        let defaults = self.defaults;
        let agent_image = match defaults.agent_image.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(image) => {
                if image.contains(char::is_whitespace) {
                    bail!(
                        "defaults.agentImage: {image:?} has white space in it: an image reference such as repository:tag@sha256:… is expected"
                    );
                }
                // ANR-1700: the chart refuses anything but `repository:tag@sha256:<64 lowercase hex>` here, and `--check`
                // must not be laxer about what is genuinely dangerous. The compatibility answer is (c), the owner's card's
                // third option: a **bare repository** (no tag, no digest), `:latest` and a malformed digest are refused; an
                // explicit tag with no digest is accepted, because the kind tests run the stub image `aap-stub:ci`, which
                // no registry digest describes. Written into the operator's README, and the owner may tighten it to (a).
                if !is_pinned_image(image) && !image_is_tag_only(image) {
                    bail!(
                        "defaults.agentImage: {image:?} is not repository:tag@sha256:<64 lowercase hex> and is not an explicit tag either: a bare repository, `:latest` and a malformed digest are refused, because an agent that names no image runs this one and a moving reference would roll every such agent when it moves"
                    );
                }
                Some(image.to_owned())
            }
        };
        let agent_runtime_class = match defaults.agent_runtime_class.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(class) => {
                if !aap_domain::is_dns_subdomain(class) {
                    bail!(
                        "defaults.agentRuntimeClass: {class:?} is not the name of a RuntimeClass (a DNS subdomain): the RuntimeClass object is the administrator's"
                    );
                }
                Some(class.to_owned())
            }
        };
        let cache_allowed_claims: Vec<String> = defaults
            .cache_allowed_claims
            .iter()
            .map(|c| c.trim().to_owned())
            .filter(|c| !c.is_empty())
            .collect();

        if let Some(run_pods) = &self.run_pods
            && let Err(problems) = run_pods.validate()
        {
            bail!(
                "{}",
                problems
                    .iter()
                    .map(|p| format!("runPods.{p}"))
                    .collect::<Vec<_>>()
                    .join("\n  ")
            );
        }

        if !(1..=60).contains(&self.tool_probe.timeout_secs) {
            bail!(
                "toolProbe.timeoutSecs: {} is not a whole number of seconds from 1 to 60",
                self.tool_probe.timeout_secs
            );
        }

        let activity_externals = Self::activity_externals(&self.activity)?;
        if !(1..=30).contains(&self.activity.timeout_secs) {
            bail!(
                "activity.timeoutSecs: {} is not a whole number of seconds from 1 to 30",
                self.activity.timeout_secs
            );
        }
        if self.activity.enabled && self.activity.token.is_none() {
            bail!(
                "activity.token: required while activity.enabled is true: the agents refuse a request with no bearer"
            );
        }

        // The drain asks over the activity listener, with its bearer, and under its NetworkPolicy: there is nothing to ask without them.
        if self.drain.enabled && !self.activity.enabled {
            bail!(
                "drain.enabled is set and activity.enabled is not: the drain asks each revision over the activity listener, with its bearer. Set activity.enabled and the keys it requires"
            );
        }

        let routes = Self::route_settings(self.routes)?;
        if !(1..=500).contains(&self.revisions.keep) {
            bail!(
                "revisions.keep: {} is not a whole number from 1 to 500",
                self.revisions.keep
            );
        }

        let activator = Self::activator_settings(self.activator.as_ref())?;
        // Sleep without a wake is an agent that never answers again: a deployment that lets agents sleep has the activator.
        if self.activity.enabled && activator.is_none() {
            bail!(
                "activity.enabled is set and activator is not: an agent that sleeps needs the activator that wakes it. Set activator.labels, the labels of the activator's pods"
            );
        }

        let leader = self.leader_election;
        let mut leader_namespace = leader
            .namespace
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_owned);
        if leader.enabled {
            let namespace = leader_namespace
                .clone()
                .or_else(|| namespaces.as_deref().and_then(|l| l.first().cloned()));
            let Some(namespace) = namespace else {
                bail!(
                    "leaderElection.enabled is set and leaderElection.namespace names no namespace, and watch.namespaces names none either: the Lease needs the namespace the operator's Role is in"
                );
            };
            check_label("leaderElection.namespace", &namespace)?;
            leader_namespace = Some(namespace);
            let name = leader.name.trim();
            if name.is_empty() {
                bail!("leaderElection.name is empty: a Lease has a name");
            }
            check_label("leaderElection.name", name)?;
            let (lease, renew, retry) = (leader.lease_secs, leader.renew_secs, leader.retry_secs);
            if lease == 0 || renew == 0 || retry == 0 {
                bail!(
                    "leaderElection: leaseSecs, renewSecs and retrySecs are each at least 1 (they are {lease}, {renew} and {retry})"
                );
            }
            if !(retry < renew && renew < lease) {
                bail!(
                    "leaderElection: retry < renew < lease is required (they are {retry}, {renew} and {lease}): a lease that expires before it is renewed is no election"
                );
            }
        }

        if self.log.filter.trim().is_empty() {
            bail!("log.filter is empty: a `tracing` filter such as info is expected");
        }
        tracing_subscriber::EnvFilter::try_new(&self.log.filter)
            .map_err(|why| anyhow::anyhow!("log.filter is not a `tracing` filter ({why})"))?;

        if let Some(otlp) = &self.telemetry.otlp
            && let Err(why) = otlp.validate()
        {
            bail!("telemetry.otlp: {why}");
        }

        Ok(Settings {
            listen: Listen {
                health: self.listen.health,
                metrics: self.listen.metrics,
                registry: self.listen.registry,
            },
            namespaces,
            reconcile: Reconcile {
                concurrency: reconcile.concurrency,
                timeout: Duration::from_secs(reconcile.timeout_secs),
                resync: Duration::from_secs(reconcile.resync_secs),
                resync_pending: Duration::from_secs(reconcile.resync_pending_secs),
            },
            registry: Registry {
                public_url: self
                    .registry
                    .public_url
                    .map(|u| u.trim().to_owned())
                    .filter(|u| !u.is_empty()),
                token: self.registry.token,
            },
            defaults: Defaults {
                agent_image,
                agent_runtime_class,
                cache_allowed_claims,
                max_access_tier: defaults.max_access_tier,
            },
            run_pods: self.run_pods,
            tool_probe: ToolProbe {
                enabled: self.tool_probe.enabled,
                timeout: Duration::from_secs(self.tool_probe.timeout_secs),
            },
            retention_after_delete_days: self.retention.after_delete_days,
            drain: self.drain.enabled,
            revisions_keep: self.revisions.keep as usize,
            github_apps: github_apps(self.github_apps)?,
            activity: Activity {
                enabled: self.activity.enabled,
                port: self.activity.port,
                timeout: Duration::from_secs(self.activity.timeout_secs),
                token: self.activity.token,
                externals: activity_externals,
            },
            leader: Leader {
                enabled: leader.enabled,
                name: leader.name.trim().to_owned(),
                namespace: leader_namespace,
                lease_secs: leader.lease_secs,
                renew_secs: leader.renew_secs,
                retry_secs: leader.retry_secs,
            },
            metering,
            routes,
            shared_postgres,
            activator,
            log_filter: self.log.filter,
            log_format: self.log.format,
            signing,
            telemetry: self.telemetry.otlp,
        })
    }

    /// `routes.providers`: a name each, the `ingress` entries checked by the provider's own rules (AD-090).
    fn route_settings(
        section: RoutesSection,
    ) -> Result<std::collections::BTreeMap<String, RouteProviderSetting>> {
        if section.providers.len() > MAX_ROUTE_PROVIDERS {
            bail!(
                "routes.providers: {} providers, at most {MAX_ROUTE_PROVIDERS}",
                section.providers.len()
            );
        }
        let mut out = std::collections::BTreeMap::new();
        for (name, provider) in section.providers {
            if !is_dns_label(&name) {
                bail!(
                    "routes.providers.{name}: the name is a DNS label (lowercase letters, digits and '-', at most 63 characters)"
                );
            }
            let setting = match provider.kind {
                RouteProviderKind::None => {
                    if provider.ingress_class_name.is_some()
                        || !provider.annotations.is_empty()
                        || provider.allow_public
                        || !provider.peers.is_empty()
                    {
                        bail!(
                            "routes.providers.{name}: a `none` provider exposes nothing and takes no other setting (ingressClassName, annotations, allowPublic, peers)"
                        );
                    }
                    RouteProviderSetting::None
                }
                RouteProviderKind::Ingress => {
                    let config = aap_route_ingress::IngressConfig {
                        ingress_class: provider.ingress_class_name,
                        annotations: provider.annotations,
                        allow_public: provider.allow_public,
                        peers: provider
                            .peers
                            .into_iter()
                            .map(|p| aap_route_ingress::Peer {
                                namespace_labels: p.namespace_labels,
                                pod_labels: p.pod_labels,
                            })
                            .collect(),
                    };
                    config
                        .check()
                        .map_err(|why| anyhow::anyhow!("routes.providers.{name}: {why}"))?;
                    RouteProviderSetting::Ingress(config)
                }
            };
            out.insert(name, setting);
        }
        Ok(out)
    }

    /// `activator`: absent is no activator; present, its labels are never empty (an empty selector admits and selects every pod of
    /// the namespace) and none has a blank key or value.
    fn activator_settings(section: Option<&ActivatorSection>) -> Result<Option<Activator>> {
        let Some(section) = section else {
            return Ok(None);
        };
        if section.labels.is_empty() {
            bail!(
                "activator.labels: empty: an empty selector selects every pod of the namespace, not the activator's"
            );
        }
        let mut labels = std::collections::BTreeMap::new();
        for (key, value) in &section.labels {
            let (key, value) = (key.trim(), value.trim());
            if key.is_empty() || value.is_empty() {
                bail!("activator.labels: every label has a key and a value");
            }
            labels.insert(key.to_owned(), value.to_owned());
        }
        Ok(Some(Activator { labels }))
    }

    /// The activity listener's settings as the agents' specs carry them: `None` while `activity.enabled` is off, and then
    /// `agentTokensSecret` and `operatorPod` are refused (they would say nothing). On, every part is required and
    /// `aap_domain` judges it (port, empty selector, empty names), the error naming the key.
    fn activity_externals(a: &ActivitySection) -> Result<Option<aap_domain::ActivityExternals>> {
        // Whatever `enabled` says: a port the agents could not bind, or the A2A port, is a mistake to catch now.
        if a.port < 1024 {
            bail!(
                "activity.port: {} is below 1024: a non-root container cannot bind it",
                a.port
            );
        }
        if a.port == 8080 {
            bail!(
                "activity.port: 8080 is the A2A port: the activity listener needs a port of its own"
            );
        }
        if !a.enabled {
            if a.agent_tokens_secret.is_some() || a.operator_pod.is_some() {
                bail!(
                    "activity.agentTokensSecret and activity.operatorPod are set but activity.enabled is not: they would do nothing"
                );
            }
            return Ok(None);
        }
        let Some(secret) = &a.agent_tokens_secret else {
            bail!(
                "activity.agentTokensSecret: required while activity.enabled is true: the agents' pods read the bearer from a Secret of that name"
            );
        };
        let Some(pod) = &a.operator_pod else {
            bail!(
                "activity.operatorPod: required while activity.enabled is true: an agent's NetworkPolicy admits only the operator's pods"
            );
        };
        if pod.labels.is_empty() {
            bail!(
                "activity.operatorPod.labels: empty: an empty selector admits every pod of the operator's namespace"
            );
        }
        if pod.namespace.trim().is_empty() {
            bail!("activity.operatorPod.namespace: empty");
        }
        if secret.name.trim().is_empty() || secret.key.trim().is_empty() {
            bail!("activity.agentTokensSecret: name and key are required");
        }
        aap_domain::ActivityExternals::new(
            a.port,
            aap_domain::ActivitySecret {
                name: secret.name.trim().to_owned(),
                key: secret.key.trim().to_owned(),
            },
            aap_domain::OperatorPeer {
                namespace: pod.namespace.trim().to_owned(),
                pod_labels: pod.labels.clone(),
            },
        )
        .map(Some)
        .map_err(|e| {
            anyhow::anyhow!(
                "activity.port / activity.agentTokensSecret / activity.operatorPod: {e}"
            )
        })
    }

    /// `sharedPostgres`: nothing when it is absent; present, complete, with absolute paths and a host that is a name or an address.
    pub(crate) fn shared_postgres_settings(&self) -> Result<Option<SharedPostgres>> {
        let Some(p) = &self.shared_postgres else {
            return Ok(None);
        };
        let path = |field: &str, value: &str| -> Result<std::path::PathBuf> {
            let path = std::path::PathBuf::from(value.trim());
            if !path.is_absolute() {
                bail!("sharedPostgres.{field}: {value:?} is not an absolute path");
            }
            Ok(path)
        };
        let Some(uri_file) = p.admin_uri_file.as_deref().filter(|f| !f.trim().is_empty()) else {
            bail!(
                "sharedPostgres.adminUriFile: required: the file of the administrator's connection string"
            );
        };
        let admin_uri_file = path("adminUriFile", uri_file)?;
        let admin_ca_file = p
            .admin_ca_file
            .as_deref()
            .map(|f| path("adminCaFile", f))
            .transpose()?;
        let Some(host) = p.host.as_deref().map(str::trim).filter(|h| !h.is_empty()) else {
            bail!("sharedPostgres.host: required: the host of the cluster's read-write service");
        };
        // A name, an IPv4 address, or an IPv6 address in brackets: no scheme, path, userinfo, port or space, which would
        // change what an agent's connection string means.
        let host_ok = match host.strip_prefix('[') {
            // The closing bracket ends the host: a port after it would get a second one from the connection string.
            Some(rest) => rest
                .strip_suffix(']')
                .is_some_and(|address| address.parse::<std::net::Ipv6Addr>().is_ok()),
            None => host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')),
        };
        if !host_ok {
            bail!(
                "sharedPostgres.host: {host:?} is not a host name, an IPv4 address or an IPv6 address in brackets (no scheme, path, port or userinfo; the port is sharedPostgres.port)"
            );
        }
        if p.port == 0 {
            bail!("sharedPostgres.port: 0 is not a port");
        }
        let agent_ssl = match p.agent_ssl_mode.as_str() {
            "disable" => aap_store_postgres::SslMode::Disable,
            "verify-full" => aap_store_postgres::SslMode::VerifyFull,
            other => bail!("sharedPostgres.agentSslMode: {other:?} is not disable or verify-full"),
        };
        if p.agent_ssl_root_cert.is_some() && agent_ssl == aap_store_postgres::SslMode::Disable {
            bail!("sharedPostgres.agentSslRootCert: means nothing with agentSslMode disable");
        }
        if let Some(cert) = &p.agent_ssl_root_cert
            && (cert.trim().is_empty() || cert.chars().any(char::is_whitespace))
        {
            bail!("sharedPostgres.agentSslRootCert: a path or `system`, with no space");
        }
        Ok(Some(SharedPostgres {
            admin_uri_file,
            admin_ca_file,
            host: host.to_owned(),
            port: p.port,
            agent_ssl,
            agent_root_cert: p.agent_ssl_root_cert.clone(),
        }))
    }

    /// `metering`: nothing while it is off; on, every part of it, checked. **Incomplete is refused**, so that a meter that
    /// would run blind never starts: no broker, no token, no collector, a node type the meter cannot tell.
    pub(crate) fn metering_settings(&self) -> Result<Option<Metering>> {
        let m = &self.metering;
        if !m.enabled {
            return Ok(None);
        }
        if !aap_usage::is_line_text(&m.source) {
            bail!("metering.source: 1 to 128 of [A-Za-z0-9._:/-]");
        }
        if !(5..=300).contains(&m.period_secs) {
            bail!(
                "metering.periodSecs: {} is not a whole number of seconds from 5 to 300",
                m.period_secs
            );
        }
        // The node type of a run pod is read from the node affinity the operator wrote into it, which names the admitted
        // values: with one, that is the type; with several the pod's type is not known, and a line with no type is refused.
        let node_type = self.run_pods.as_ref().map(|r| &r.node_type);
        let Some(node_type) = node_type.filter(|n| n.admitted.len() == 1) else {
            bail!(
                "metering.enabled: needs runPods.nodeType with exactly one admitted value, because the node type of a run pod is read from the node affinity (the meter reads no Node): without it, or with several values, no run pod's node type is known"
            );
        };
        let Some(url) = m
            .broker
            .url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
        else {
            bail!("metering.broker.url: required while metering.enabled is true");
        };
        let broker_url =
            url::Url::parse(url).map_err(|_| anyhow::anyhow!("metering.broker.url: not a URL"))?;
        aap_usage_broker::check_base(&broker_url)
            .map_err(|why| anyhow::anyhow!("metering.broker.url: {why}"))?;
        let Some(token) = m.broker.token.clone() else {
            bail!(
                "metering.broker.token: required while metering.enabled is true: the broker refuses a request with no bearer"
            );
        };
        if !(1..=60).contains(&m.broker.timeout_secs) {
            bail!(
                "metering.broker.timeoutSecs: {} is not a whole number of seconds from 1 to 60",
                m.broker.timeout_secs
            );
        }
        let c = &m.collector;
        let Some(endpoint) = c
            .endpoint
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
        else {
            bail!("metering.collector.endpoint: required while metering.enabled is true");
        };
        let endpoint = url::Url::parse(endpoint)
            .map_err(|_| anyhow::anyhow!("metering.collector.endpoint: not a URL"))?;
        let mut collector = aap_usage_otlp::UsageOtlpSettings::new(endpoint);
        collector.ca = c
            .ca_file
            .as_deref()
            .map(str::trim)
            .filter(|f| !f.is_empty())
            .map(std::path::PathBuf::from);
        collector.queue = c.queue;
        collector.batch = c.batch;
        collector.interval = Duration::from_secs(c.interval_secs);
        collector.timeout = Duration::from_secs(c.timeout_secs);
        collector
            .validate()
            .map_err(|why| anyhow::anyhow!("metering.collector: {why}"))?;
        Ok(Some(Metering {
            source: m.source.clone(),
            node_type_label_key: node_type.label_key.clone(),
            period: Duration::from_secs(m.period_secs),
            broker_url,
            broker_token: token,
            broker_timeout: Duration::from_secs(m.broker.timeout_secs),
            collector,
        }))
    }
}

/// No two listeners on one port: the second `bind` would fail at start ("Address already in use"), so the check says it
/// first. The registry's port only counts when a token turns it on.
fn check_listeners(listen: &ListenSection, registry: bool) -> Result<()> {
    let mut listeners = vec![
        ("listen.health", listen.health),
        ("listen.metrics", listen.metrics),
    ];
    if registry {
        listeners.push(("listen.registry", listen.registry));
    }
    for (i, (a, addr_a)) in listeners.iter().enumerate() {
        for (b, addr_b) in &listeners[i + 1..] {
            if addr_a.port() == addr_b.port() {
                bail!(
                    "{a} and {b} are both on port {}: the operator's listeners each need a port of its own",
                    addr_a.port()
                );
            }
        }
    }
    Ok(())
}

/// Whether `name` is a namespace name: a DNS label, `^[a-z0-9]([-a-z0-9]{0,61}[a-z0-9])?$`, which is the rule the chart's
/// `_validate.tpl` holds its values to.
#[must_use]
pub fn is_dns_label(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 63
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Refuse a name that is no namespace, naming the setting that gave it.
fn check_label(setting: &str, name: &str) -> Result<()> {
    if is_dns_label(name) {
        return Ok(());
    }
    bail!(
        "{setting}: {name:?} is not a namespace: a namespace is a DNS label (lowercase letters, digits and '-', starting and ending with a letter or a digit, at most 63 characters)"
    );
}

/// The JSON Schema of the file, generated from the types (ANR-962): committed as `config.schema.json`, and a test fails
/// when the two differ. `deny_unknown_fields` is what makes `additionalProperties: false` at every level.
///
/// # Errors
///
/// The schema cannot be written as JSON (it always can: this is a `Result` so that the caller says so rather than panicking).
pub fn schema() -> Result<String> {
    let schema = schemars::schema_for!(Config);
    let mut text =
        serde_json::to_string_pretty(&schema).context("writing the configuration's schema")?;
    text.push('\n');
    Ok(text)
}

/// Why [`load`] gave no settings. The two are different exit codes (the card's): a file that is **refused** (it does not parse,
/// names a key the operator does not have, or fails a check) is `EX_CONFIG`, 78, and a file that **cannot be read** (missing, a
/// directory, no permission) is an ordinary failure, 1: the first is the author's mistake, the second the pod's (a mount).
#[derive(Debug)]
pub enum LoadError {
    /// The file could not be read.
    Unreadable(anyhow::Error),
    /// The file was read and refused.
    Refused(anyhow::Error),
}

impl LoadError {
    /// The exit code of the process: [`EXIT_CONFIG`] for a refused file, 1 for one that cannot be read.
    #[must_use]
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Unreadable(_) => 1,
            Self::Refused(_) => EXIT_CONFIG,
        }
    }
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreadable(e) | Self::Refused(e) => write!(f, "{e:#}"),
        }
    }
}

impl std::error::Error for LoadError {}

/// A reference the file names that the start could not use: a token file that is missing or empty, a variable that is unset or
/// empty. It is a refusal of the file (exit 78), found when the reference is read at start and not by `--check`, which holds
/// only the reference's shape. The message names the setting and the reference, never a value.
#[derive(Debug)]
pub struct ReferenceRefused(pub String);

impl std::fmt::Display for ReferenceRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ReferenceRefused {}

/// Whether `error`, or something it wraps, is a [`ReferenceRefused`]: the process then exits [`EXIT_CONFIG`].
#[must_use]
pub fn is_reference_refused(error: &anyhow::Error) -> bool {
    error.chain().any(|e| e.is::<ReferenceRefused>())
}

/// Read, parse and validate the file at `path`.
///
/// # Errors
///
/// [`LoadError::Unreadable`] when the file cannot be read, [`LoadError::Refused`] when [`Config::parse`] or
/// [`Config::validate`] refuses it.
pub fn load(path: &Path) -> Result<Settings, LoadError> {
    let text = read(path)?;
    Config::parse(&text)
        .and_then(Config::validate)
        .with_context(|| format!("the configuration file {}", path.display()))
        .map_err(LoadError::Refused)
}

/// The text of the configuration file at `path`, as [`load`] reads it: a file that cannot be read is [`LoadError::Unreadable`],
/// one that is not UTF-8 is [`LoadError::Refused`]. The `activator` command's file is read the same way.
///
/// # Errors
///
/// [`LoadError`], as above.
pub fn read(path: &Path) -> Result<String, LoadError> {
    std::fs::read_to_string(path).map_err(|e| {
        // `InvalidData` is a file that was read and is not UTF-8: its content is what is wrong, so it is refused (78), where a
        // missing file, a directory or a mode that forbids the read is the pod's mount (1).
        let invalid = e.kind() == std::io::ErrorKind::InvalidData;
        let error = anyhow::Error::new(e).context(if invalid {
            format!(
                "the configuration file {} is not valid UTF-8",
                path.display()
            )
        } else {
            format!("the configuration file {} cannot be read", path.display())
        });
        if invalid {
            LoadError::Refused(error)
        } else {
            LoadError::Unreadable(error)
        }
    })
}

/// Whether `image` is `repository:tag@sha256:<64 lowercase hex>` — the pin the chart requires for both
/// `defaults.agentImage` and `signing.sidecarImage` (ANR-1700): a tag **and** a digest, so nothing rolls when a tag
/// moves. One shape, one function: the operator's `--check` and the chart agree, and neither can drift from the other
/// without this changing.
fn is_pinned_image(image: &str) -> bool {
    image
        .split_once("@sha256:")
        .is_some_and(|(reference, hex)| {
            // Every part of the chart's `^[^[:space:]]+:[A-Za-z0-9_][A-Za-z0-9._-]*@sha256:[0-9a-f]{64}$`, and no part
            // unchecked: the **reference** too, because a white space in it is an image the chart refuses and the operator
            // must not accept (found in review — the first spelling looked only at the tag and the digest, and the shared
            // helper carried the gap to both call sites).
            let (repository, tag) = reference.rsplit_once(':').unwrap_or(("", ""));
            !repository.is_empty()
                && !repository.chars().any(char::is_whitespace)
                && !tag.is_empty()
                && tag
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
                && tag
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
                && hex.len() == 64
                && hex.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
        })
}

/// Whether `image` is an **explicit tag with no digest** — `repository:tag`, the tag neither empty nor `latest`
/// (ANR-1700's compatibility answer (c)): accepted so the kind tests' stub image keeps working, refused for a bare
/// repository and for a moving tag.
fn image_is_tag_only(image: &str) -> bool {
    if image.contains("@sha256:") {
        return false;
    }
    image
        .rsplit_once(':')
        .map(|(_, tag)| tag)
        .is_some_and(|tag| {
            !tag.is_empty()
                && tag != "latest"
                && tag
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
                && tag
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
        })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    const EXAMPLE: &str = include_str!("../config.example.yaml");

    fn settings(text: &str) -> Settings {
        Config::parse(text)
            .and_then(Config::validate)
            .unwrap_or_else(|e| panic!("{e:#}"))
    }

    fn refused(text: &str) -> String {
        format!(
            "{:#}",
            Config::parse(text)
                .and_then(Config::validate)
                .expect_err("a configuration the operator cannot work with")
        )
    }

    /// ADR 0131: `githubApps` is how an agent that asks for a GitHub identity finds its App. Absent: none. The token is a file
    /// the pod mounts, never a value.
    #[test]
    fn github_apps_is_optional_and_names_the_platform_and_a_token_file() {
        assert!(settings(&minimal()).github_apps.is_none(), "absent: none");
        let on = settings(
            r#"{"version":1,"githubApps":{"url":"http://aap-api.aap.svc:8080","tokenFile":"/var/run/secrets/aap/github-apps/token"}}"#,
        );
        let g = on.github_apps.expect("the section is read");
        assert_eq!(g.url.as_str(), "http://aap-api.aap.svc:8080/");
        assert_eq!(
            g.token_file,
            std::path::PathBuf::from("/var/run/secrets/aap/github-apps/token")
        );
        for (bad, needle) in [
            (r#"{"url":"ftp://x","tokenFile":"/t"}"#, "githubApps.url"),
            (
                r#"{"url":"https://x/path","tokenFile":"/t"}"#,
                "githubApps.url",
            ),
            (
                r#"{"url":"https://x","tokenFile":"t"}"#,
                "githubApps.tokenFile",
            ),
            (r#"{"url":"https://x"}"#, "tokenFile"),
            (r#"{"url":"https://x","tokenFile":"/t","tokn":1}"#, "tokn"),
        ] {
            let text = refused(&format!(r#"{{"version":1,"githubApps":{bad}}}"#));
            assert!(text.contains(needle), "{bad}: {text}");
        }
    }

    /// An `activity` block that is enabled and complete, with `change` applied to it.
    fn with_activity(change: impl FnOnce(&mut serde_json::Value)) -> String {
        let mut activity = serde_json::json!({
            "enabled": true,
            "token": { "file": "/t" },
            "agentTokensSecret": { "name": "aap-activity", "key": "token" },
            "operatorPod": { "namespace": "aap", "labels": { "app": "op" } },
        });
        change(&mut activity);
        serde_json::to_string(&serde_json::json!({
            "version": 1,
            "activity": activity,
            "activator": { "labels": { "app": "act" } },
        }))
        .expect("JSON")
    }

    /// AD-087: sleep is never deployed without a wake. `activity.enabled` with no `activator` is refused, naming both keys;
    /// the activator's labels are never empty; the section alone (no sleep) is fine.
    #[test]
    fn activity_enabled_needs_the_activator_and_its_labels_are_never_empty() {
        let activity = || {
            serde_json::json!({
                "enabled": true,
                "token": { "file": "/t" },
                "agentTokensSecret": { "name": "aap-activity", "key": "token" },
                "operatorPod": { "namespace": "aap", "labels": { "app": "op" } },
            })
        };
        let file = |activity: serde_json::Value, activator: Option<serde_json::Value>| {
            let mut file = serde_json::json!({ "version": 1, "activity": activity });
            if let Some(activator) = activator {
                file["activator"] = activator;
            }
            serde_json::to_string(&file).expect("JSON")
        };
        let text = refused(&file(activity(), None));
        assert!(
            text.contains("activity.enabled") && text.contains("activator.labels"),
            "{text}"
        );
        let on = settings(&file(
            activity(),
            Some(serde_json::json!({ "labels": { "app.kubernetes.io/name": "aap-activator" } })),
        ));
        assert_eq!(
            on.activator.expect("the section is read").labels,
            std::collections::BTreeMap::from([(
                "app.kubernetes.io/name".to_owned(),
                "aap-activator".to_owned()
            )])
        );
        // The activator alone is a deployment with a front and no sleep yet: allowed.
        let alone = settings(&file(
            serde_json::json!({ "enabled": false }),
            Some(serde_json::json!({ "labels": { "app": "act" } })),
        ));
        assert!(alone.activator.is_some() && !alone.activity.enabled);
        assert!(settings(&minimal()).activator.is_none(), "absent: none");
        for bad in [
            serde_json::json!({ "labels": {} }),
            serde_json::json!({ "labels": { "app": " " } }),
            serde_json::json!({ "labels": { "": "x" } }),
            serde_json::json!({}),
        ] {
            let text = refused(&file(
                serde_json::json!({ "enabled": false }),
                Some(bad.clone()),
            ));
            assert!(text.contains("activator"), "{bad}: {text}");
        }
        let text = refused(&file(
            serde_json::json!({ "enabled": false }),
            Some(serde_json::json!({ "labels": { "app": "a" }, "port": 1 })),
        ));
        assert!(text.contains("port"), "an unknown key is refused: {text}");
    }

    /// R4b: the drain has its own switch, off by default, and it is refused without the activity source it asks over.
    #[test]
    fn the_drain_has_its_own_switch_and_needs_the_activity_source() {
        assert!(!settings(&minimal()).drain, "off by default");
        assert!(
            !settings(&with_activity(|_| {})).drain,
            "the activity source alone does not start the drain"
        );
        let with_drain = |activity: bool| {
            let mut file: serde_json::Value =
                serde_json::from_str(&with_activity(|_| {})).expect("JSON");
            file["drain"] = serde_json::json!({ "enabled": true });
            if !activity {
                file.as_object_mut().expect("map").remove("activity");
            }
            serde_json::to_string(&file).expect("JSON")
        };
        assert!(settings(&with_drain(true)).drain);
        let text = refused(&with_drain(false));
        assert!(
            text.contains("drain.enabled") && text.contains("activity.enabled"),
            "{text}"
        );
        let text = refused(r#"{"version":1,"drain":{"on":true}}"#);
        assert!(text.contains("on"), "an unknown key is refused: {text}");
    }

    /// AD-090: a route names a provider of the file. None named is a deployment that watches no route; `ingress` is checked
    /// by the provider's own rules; `none` takes no other setting; and a public route is off until the provider says so.
    #[test]
    fn route_providers_are_checked_and_public_routes_are_off_by_default() {
        assert!(
            settings(&minimal()).routes.is_empty(),
            "absent: no route is watched"
        );
        let with = |providers: serde_json::Value| {
            serde_json::to_string(
                &serde_json::json!({ "version": 1, "routes": { "providers": providers } }),
            )
            .expect("JSON")
        };
        let ok = settings(&with(serde_json::json!({
            "external": {
                "kind": "ingress",
                "ingressClassName": "nginx",
                "annotations": { "cert-manager.io/cluster-issuer": "issuer" },
                "peers": [{ "namespaceLabels": { "a": "b" }, "podLabels": { "c": "d" } }]
            },
            "off": { "kind": "none" }
        })));
        assert_eq!(ok.routes.len(), 2);
        let RouteProviderSetting::Ingress(config) = &ok.routes["external"] else {
            panic!("ingress")
        };
        assert!(
            !config.allow_public,
            "a public route is refused unless the file allows it"
        );
        assert_eq!(config.ingress_class.as_deref(), Some("nginx"));
        assert!(matches!(ok.routes["off"], RouteProviderSetting::None));
        for (bad, says) in [
            (
                serde_json::json!({ "Bad_Name": { "kind": "none" } }),
                "DNS label",
            ),
            (serde_json::json!({ "x": { "kind": "gateway" } }), "gateway"),
            (
                serde_json::json!({ "x": { "kind": "none", "allowPublic": true } }),
                "takes no other setting",
            ),
            (
                serde_json::json!({ "x": { "kind": "none", "peers": [{ "podLabels": { "a": "b" } }] } }),
                "takes no other setting",
            ),
            (
                serde_json::json!({ "x": { "kind": "ingress", "ingressClassName": "" } }),
                "ingressClassName",
            ),
            (
                serde_json::json!({ "x": { "kind": "ingress", "annotations": { "nginx.ingress.kubernetes.io/server-snippet": "x" } } }),
                "injects configuration",
            ),
            (
                serde_json::json!({ "x": { "kind": "ingress", "peers": [{}] } }),
                "selects nothing",
            ),
            (
                serde_json::json!({ "x": { "kind": "ingress", "wildcard": true } }),
                "wildcard",
            ),
        ] {
            let text = refused(&with(bad.clone()));
            assert!(text.contains(says), "{bad}: {text}");
        }
        let many: serde_json::Map<String, serde_json::Value> = (0..17)
            .map(|i| (format!("p{i}"), serde_json::json!({ "kind": "none" })))
            .collect();
        assert!(refused(&with(many.into())).contains("at most 16"));
    }

    /// AD-088: `revisions.keep` is 20 by default, 1 to 500, and an unknown key under it is refused.
    #[test]
    fn revisions_keep_is_twenty_by_default_and_from_one_to_five_hundred() {
        assert_eq!(settings(&minimal()).revisions_keep, 20);
        for keep in [1, 20, 500] {
            let text = format!(r#"{{"version":1,"revisions":{{"keep":{keep}}}}}"#);
            assert_eq!(settings(&text).revisions_keep, keep);
        }
        for keep in [0, 501] {
            let text = format!(r#"{{"version":1,"revisions":{{"keep":{keep}}}}}"#);
            assert!(refused(&text).contains("revisions.keep"), "{keep}");
        }
        let text = refused(r#"{"version":1,"revisions":{"kepp":3}}"#);
        assert!(text.contains("kepp"), "an unknown key is refused: {text}");
    }

    /// ANR-1030b (ANR-Q143): 8081 by default; 8080 and below 1024 are refused, enabled or not; the new keys are required while
    /// enabled and meaningless otherwise; an empty selector is refused, naming the key.
    #[test]
    fn the_activity_listener_settings_are_judged_at_load() {
        let off = settings(&minimal());
        assert_eq!(off.activity.port, 8081);
        assert!(off.activity.externals.is_none());

        let on = settings(&with_activity(|_| {}));
        let e = on.activity.externals.expect("enabled builds the externals");
        assert_eq!(e.port(), 8081);
        assert_eq!(e.tokens_secret().name, "aap-activity");
        assert_eq!(e.operator_peer().namespace, "aap");

        for port in [8080, 1023, 0] {
            let text = refused(&with_activity(|a| a["port"] = port.into()));
            assert!(text.contains("activity.port"), "{port}: {text}");
            let text = refused(&format!("version: 1\nactivity:\n  port: {port}\n"));
            assert!(text.contains("activity.port"), "off, {port}: {text}");
        }
        assert_eq!(
            settings(&with_activity(|a| a["port"] = 1024.into()))
                .activity
                .port,
            1024
        );

        for key in ["agentTokensSecret", "operatorPod"] {
            let text = refused(&with_activity(|a| {
                a.as_object_mut().expect("map").remove(key);
            }));
            assert!(text.contains(key) && text.contains("required"), "{text}");
            // Set but not enabled: it would do nothing, so it is refused.
            let text = refused(&with_activity(|a| a["enabled"] = false.into()));
            assert!(text.contains("activity.enabled"), "{text}");
        }
        for (change, needle) in [
            (
                (|a: &mut serde_json::Value| a["operatorPod"]["labels"] = serde_json::json!({}))
                    as fn(&mut serde_json::Value),
                "labels",
            ),
            (|a| a["operatorPod"]["namespace"] = "".into(), "namespace"),
            (
                |a| a["agentTokensSecret"]["name"] = "".into(),
                "agentTokensSecret",
            ),
            (
                |a| a["agentTokensSecret"]["key"] = " ".into(),
                "agentTokensSecret",
            ),
        ] {
            let text = refused(&with_activity(change));
            assert!(text.contains(needle), "{needle}: {text}");
        }
        // An unknown key inside the new blocks is refused too.
        refused(&with_activity(|a| a["operatorPod"]["pods"] = "x".into()));
    }

    /// The least a deployment must say: a version, and nothing else.
    fn minimal() -> String {
        "version: 1\n".to_owned()
    }

    /// The chart's `runPods` block, as the chart writes it into the file: `runPods` and `runPodClasses` merged with the
    /// names of the objects the chart made.
    fn chart_run_pods() -> serde_json::Value {
        let values: serde_json::Value = serde_yaml::from_str(
            &std::fs::read_to_string(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../deploy/operator/values.yaml"
            ))
            .expect("the chart's values"),
        )
        .expect("YAML");
        let mut run_pods = values["runPods"].clone();
        let object = run_pods.as_object_mut().expect("a map");
        object.remove("enabled");
        object.remove("priorityClassName");
        object.insert("classes".into(), values["runPodClasses"].clone());
        object.insert(
            "priorityClass".into(),
            serde_json::json!("aap-operator-ns-run"),
        );
        object.insert("role".into(), serde_json::json!("aap-operator-run-pods"));
        run_pods
    }

    fn with_run_pods(change: impl FnOnce(&mut serde_json::Value)) -> String {
        let mut run_pods = chart_run_pods();
        change(&mut run_pods);
        let mut document: serde_json::Value =
            serde_yaml::from_str(&minimal()).expect("the minimal file");
        document["runPods"] = run_pods;
        serde_yaml::to_string(&document).expect("YAML")
    }

    /// A deployment with the chart's run pods admitting `admitted` of one node label, and `metering` (the body of an enabled
    /// `metering:` block) after `enabled: true`.
    fn metering_file(admitted: &[&str], metering: &str) -> String {
        let text = with_run_pods(|run_pods| {
            run_pods["nodeType"] = serde_json::json!({
                "labelKey": "example.com/node-type",
                "admitted": admitted,
            });
        });
        format!("{text}metering:\n  enabled: true\n{metering}")
    }

    const COMPLETE_METERING: &str = "  broker:\n    url: http://broker.ns.svc:8080\n    token: { env: METER_TOKEN }\n  collector:\n    endpoint: http://collector.ns.svc:4318\n";

    #[test]
    fn the_meter_is_off_by_default_and_the_example_is_off() {
        assert!(settings(&minimal()).metering.is_none());
        assert!(settings(EXAMPLE).metering.is_none());
        // Off: a half-written section is not looked at.
        assert!(
            settings("version: 1\nmetering:\n  broker:\n    url: ftp://x\n")
                .metering
                .is_none()
        );
    }

    #[test]
    fn a_complete_meter_carries_the_settings() {
        let m = settings(&metering_file(&["standard"], COMPLETE_METERING))
            .metering
            .expect("on");
        assert_eq!(m.source, "aap-operator");
        assert_eq!(m.node_type_label_key, "example.com/node-type");
        assert_eq!(m.period, Duration::from_secs(30));
        assert_eq!(m.broker_url.as_str(), "http://broker.ns.svc:8080/");
        assert!(matches!(m.broker_token, SecretRef::Env(ref n) if n == "METER_TOKEN"));
        assert_eq!(m.collector.queue, 4096);
        assert_eq!(m.collector.batch, 512);
    }

    #[test]
    fn an_incomplete_meter_is_refused_naming_the_setting() {
        let on = |admitted: &[&str], rest: &str| refused(&metering_file(admitted, rest));
        let no_broker_url =
            "  broker:\n    token: { env: T }\n  collector:\n    endpoint: http://c:4318\n";
        assert!(on(&["standard"], no_broker_url).contains("metering.broker.url"));
        let no_token =
            "  broker:\n    url: http://b:8080\n  collector:\n    endpoint: http://c:4318\n";
        assert!(on(&["standard"], no_token).contains("metering.broker.token"));
        let no_collector = "  broker:\n    url: http://b:8080\n    token: { env: T }\n";
        assert!(on(&["standard"], no_collector).contains("metering.collector.endpoint"));
        assert!(on(&["standard"], "").contains("metering.broker.url"));
        // A URL with credentials, a query or another scheme is not a broker.
        for url in ["http://u:p@b:8080", "http://b:8080/?a=1", "ftp://b"] {
            let rest = format!(
                "  broker:\n    url: \"{url}\"\n    token: {{ env: T }}\n  collector:\n    endpoint: http://c:4318\n"
            );
            assert!(
                on(&["standard"], &rest).contains("metering.broker.url"),
                "{url}"
            );
        }
        // A collector the sink would refuse.
        for bound in ["queue: 0", "batch: 0", "intervalSecs: 0", "timeoutSecs: 0"] {
            let rest = format!("{COMPLETE_METERING}    {bound}\n");
            assert!(
                on(&["standard"], &rest).contains("metering.collector"),
                "{bound}"
            );
        }
        for (key, value) in [
            ("source", "has space"),
            ("periodSecs", "4"),
            ("periodSecs", "301"),
        ] {
            let rest = format!("  {key}: {value:?}\n{COMPLETE_METERING}");
            assert!(
                on(&["standard"], &rest).contains(&format!("metering.{key}")),
                "{key}"
            );
        }
    }

    #[test]
    fn the_node_type_must_be_one_the_meter_can_read() {
        let refuse = |text: String| refused(&text);
        // Several values: a run pod's type is not known from its affinity.
        assert!(
            refuse(metering_file(&["a", "b"], COMPLETE_METERING))
                .contains("exactly one admitted value")
        );
        assert!(
            refuse(metering_file(&[], COMPLETE_METERING)).contains("exactly one admitted value")
        );
        // No run pods at all.
        let none = format!("version: 1\nmetering:\n  enabled: true\n{COMPLETE_METERING}");
        assert!(refuse(none).contains("runPods.nodeType"));
    }

    #[test]
    fn the_metering_section_refuses_an_unknown_key_at_every_level() {
        for text in [
            "version: 1\nmetering:\n  nope: 1\n",
            "version: 1\nmetering:\n  broker:\n    nope: 1\n",
            "version: 1\nmetering:\n  collector:\n    nope: 1\n",
        ] {
            assert!(Config::parse(text).is_err(), "{text}");
        }
        // A string where a reference belongs may be the token itself: the message never quotes it.
        let text = "version: 1\nmetering:\n  broker:\n    token: s3cret-value\n";
        let message = format!("{:#}", Config::parse(text).expect_err("not a reference"));
        assert!(!message.contains("s3cret-value"), "{message}");
    }

    #[test]
    fn the_example_is_a_configuration_the_operator_can_work_with() {
        let s = settings(EXAMPLE);
        assert_eq!(s.listen.health.port(), 8081);
        assert_eq!(s.listen.metrics.port(), 9090);
        assert_eq!(s.listen.registry.port(), 8080);
        assert_eq!(
            s.namespaces.as_deref(),
            Some(&["another-agentic-system".to_owned()][..])
        );
        assert_eq!(s.reconcile.concurrency, 4);
        assert_eq!(s.reconcile.timeout, Duration::from_secs(60));
        assert!(s.registry.token.is_some());
        assert!(s.defaults.agent_image.is_some());
        assert_eq!(s.defaults.max_access_tier, AccessTierCap::Auto);
        assert_eq!(s.tool_probe.timeout, Duration::from_secs(5));
        assert_eq!(s.retention_after_delete_days, 90);
        assert!(!s.leader.enabled);
        assert_eq!(s.log_filter, "info");
        assert_eq!(s.log_format, LogFormat::Json);
        assert!(s.telemetry.is_some(), "the example documents the traces");
    }

    #[test]
    fn the_example_has_no_secret_in_it() {
        // The words a secret would be written under; a reference (`token: { file }`, a Secret's name and key) is not one.
        let text = EXAMPLE.to_ascii_lowercase();
        for word in [
            "password",
            "clientsecret",
            "client_secret",
            "apikey:",
            "privatekey",
            "bearer ey",
            "-----begin",
            "ghp_",
            "github_pat_",
        ] {
            assert!(!text.contains(word), "{word}");
        }
    }

    #[test]
    fn the_version_is_required_and_must_be_one() {
        let error = refused("listen: { health: 0.0.0.0:1 }\n");
        assert!(error.contains("version"), "{error}");
        for version in ["0", "2", "-1"] {
            let error = refused(&format!("version: {version}\n"));
            assert!(
                error.contains("version") && error.contains('1'),
                "{version}: {error}"
            );
        }
    }

    #[test]
    fn a_key_the_file_does_not_have_stops_the_operator_and_names_it() {
        // At the top, in a block, and in a block of the CRD types below `runPods`.
        let error = refused(&format!("{}typo: x\n", minimal()));
        assert!(error.contains("typo"), "{error}");
        let error = refused(&format!(
            "{}watch: {{ namespaces: [], typo: x }}\n",
            minimal()
        ));
        assert!(error.contains("typo"), "{error}");
        let error = refused(&format!(
            "{}listen: {{ health: 0.0.0.0:1, typo: x }}\n",
            minimal()
        ));
        assert!(error.contains("typo"), "{error}");
        let error = refused(&format!(
            "{}telemetry: {{ otlp: {{ typo: x }} }}\n",
            minimal()
        ));
        assert!(error.contains("typo"), "{error}");
        let error = refused(&with_run_pods(|run_pods| {
            run_pods["typo"] = serde_json::json!(1);
        }));
        assert!(error.contains("typo"), "{error}");
        let error = refused(&with_run_pods(|run_pods| {
            run_pods["quota"]["typo"] = serde_json::json!(1);
        }));
        assert!(error.contains("typo"), "{error}");
    }

    #[test]
    fn a_secret_is_a_reference_and_never_a_value() {
        // A string where the reference belongs: refused, and the value is not echoed (it may be the token).
        let error = refused(&format!(
            "{}registry: {{ token: s3cret-token }}\n",
            minimal()
        ));
        assert!(error.contains("token"), "{error}");
        assert!(!error.contains("s3cret-token"), "{error}");
        // A reference that names neither a file nor a variable, and one that names both.
        for bad in ["{ path: /x }", "{ file: /x, env: NAME }", "{}"] {
            let error = refused(&format!("{}registry: {{ token: {bad} }}\n", minimal()));
            assert!(
                error.contains("token") || error.contains("file") || error.contains("env"),
                "{bad}: {error}"
            );
        }
        // The two references.
        let s = settings(&format!(
            "{}registry: {{ token: {{ file: /var/run/secrets/aap/registry/token }} }}\n",
            minimal()
        ));
        assert!(matches!(s.registry.token, Some(SecretRef::File(_))));
        let s = settings(&format!(
            "{}registry: {{ token: {{ env: AAP_REGISTRY_TOKEN }} }}\n",
            minimal()
        ));
        assert!(matches!(s.registry.token, Some(SecretRef::Env(_))));
    }

    #[test]
    fn the_default_image_needs_no_white_space_and_the_runtime_class_is_a_name() {
        let error = refused(&format!(
            "{}defaults: {{ agentImage: 'ghcr.io/x/y:tag with space' }}\n",
            minimal()
        ));
        assert!(error.contains("defaults.agentImage"), "{error}");
        let error = refused(&format!(
            "{}defaults: {{ agentRuntimeClass: 'Not A Class' }}\n",
            minimal()
        ));
        assert!(error.contains("defaults.agentRuntimeClass"), "{error}");
        // ANR-1700, answer (c): a bare repository, `:latest` and a malformed digest are refused; an explicit tag with
        // no digest is accepted (the kind tests run `aap-stub:ci`), and so is the chart's full pin.
        for image in [
            "ghcr.io/x/coder",
            "ghcr.io/x/coder:latest",
            "ghcr.io/x/coder@sha256:0000000000000000000000000000000000000000000000000000000000000000",
            "ghcr.io/x/coder:1.0.0@sha256:abc",
            "ghcr.io/x/coder:1.0.0@sha256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        ] {
            let error = refused(&format!(
                "{}defaults: {{ agentImage: '{image}' }}\n",
                minimal()
            ));
            assert!(error.contains("defaults.agentImage"), "{image}: {error}");
        }
        for image in ["ghcr.io/x/coder:1.0.0", "aap-stub:ci"] {
            let s = settings(&format!(
                "{}defaults: {{ agentImage: '{image}' }}\n",
                minimal()
            ));
            assert_eq!(s.defaults.agent_image.as_deref(), Some(image), "{image}");
        }
        // A pinned one is taken as written.
        let s = settings(&format!(
            "{}defaults: {{ agentImage: 'ghcr.io/x/coder:sha-9a1fd4e@sha256:0000000000000000000000000000000000000000000000000000000000000000' }}\n",
            minimal()
        ));
        assert_eq!(
            s.defaults.agent_image.as_deref(),
            Some(
                "ghcr.io/x/coder:sha-9a1fd4e@sha256:0000000000000000000000000000000000000000000000000000000000000000"
            )
        );
        // Empty is none, which is what a chart value left blank says.
        let s = settings(&format!(
            "{}defaults: {{ agentImage: '', agentRuntimeClass: '  ' }}\n",
            minimal()
        ));
        assert!(s.defaults.agent_image.is_none() && s.defaults.agent_runtime_class.is_none());
    }

    #[test]
    fn the_namespaces_are_dns_labels_each_given_once() {
        for bad in ["Agents", "a.b", "a,b", ""] {
            let error = refused(&format!(
                "{}watch: {{ namespaces: ['{bad}'] }}\n",
                minimal()
            ));
            assert!(error.contains("watch.namespaces"), "{bad}: {error}");
        }
        let error = refused(&format!("{}watch: {{ namespaces: [a, a] }}\n", minimal()));
        assert!(error.contains("twice"), "{error}");
        // Empty is every namespace, which is not the same as a list of one empty name.
        let s = settings(&minimal());
        assert!(s.namespaces.is_none());
    }

    #[test]
    fn two_listeners_on_one_port_are_refused_naming_both_keys() {
        let error = refused(&format!(
            "{}listen: {{ health: 0.0.0.0:9090 }}\n",
            minimal()
        ));
        assert!(
            error.contains("listen.health") && error.contains("listen.metrics"),
            "{error}"
        );
        // The registry's port only counts when a token turns it on.
        settings(&format!(
            "{}listen: {{ registry: 0.0.0.0:8081 }}\n",
            minimal()
        ));
        let error = refused(&format!(
            "{}listen: {{ registry: 0.0.0.0:8081 }}\nregistry: {{ token: {{ file: /t }} }}\n",
            minimal()
        ));
        assert!(
            error.contains("listen.registry") && error.contains("listen.health"),
            "{error}"
        );
    }

    #[test]
    fn the_timers_and_the_concurrency_are_at_least_one() {
        for (key, value) in [
            ("concurrency", 0),
            ("timeoutSecs", 0),
            ("resyncSecs", 0),
            ("resyncPendingSecs", 0),
        ] {
            let error = refused(&format!("{}reconcile: {{ {key}: {value} }}\n", minimal()));
            assert!(error.contains(key), "{key}: {error}");
        }
    }

    #[test]
    fn the_leader_election_needs_a_namespace_and_timings_it_can_honour() {
        // On with no namespace anywhere: refused, naming the key.
        let error = refused(&format!(
            "{}leaderElection: {{ enabled: true }}\n",
            minimal()
        ));
        assert!(error.contains("leaderElection.namespace"), "{error}");
        // The primary is the namespace when none is named.
        let s = settings(&format!(
            "{}watch: {{ namespaces: [agents] }}\nleaderElection: {{ enabled: true }}\n",
            minimal()
        ));
        assert_eq!(s.leader.namespace.as_deref(), Some("agents"));
        // A name that is no name, and timings that are no election.
        let error = refused(&format!(
            "{}watch: {{ namespaces: [agents] }}\nleaderElection: {{ enabled: true, name: 'Not A Name' }}\n",
            minimal()
        ));
        assert!(error.contains("leaderElection.name"), "{error}");
        for (lease, renew, retry) in [(2, 2, 1), (15, 15, 2), (15, 10, 10), (0, 0, 0)] {
            let error = refused(&format!(
                "{}watch: {{ namespaces: [agents] }}\nleaderElection: {{ enabled: true, leaseSecs: {lease}, renewSecs: {renew}, retrySecs: {retry} }}\n",
                minimal()
            ));
            assert!(
                error.contains("retry < renew < lease") || error.contains("at least 1"),
                "{lease}/{renew}/{retry}: {error}"
            );
        }
        // Off: the timings are not read, as the chart leaves them alone with one replica.
        settings(&format!(
            "{}leaderElection: {{ leaseSecs: 0 }}\n",
            minimal()
        ));
    }

    #[test]
    fn the_probes_timeout_is_a_whole_number_of_seconds_from_one_to_sixty() {
        for bad in [0, 61] {
            let error = refused(&format!(
                "{}toolProbe: {{ timeoutSecs: {bad} }}\n",
                minimal()
            ));
            assert!(error.contains("toolProbe.timeoutSecs"), "{bad}: {error}");
        }
        settings(&format!("{}toolProbe: {{ timeoutSecs: 60 }}\n", minimal()));
    }

    #[test]
    fn the_log_format_is_json_unless_the_file_says_text() {
        assert_eq!(settings(&minimal()).log_format, LogFormat::Json);
        let s = settings(&format!("{}log: {{ format: text }}\n", minimal()));
        assert_eq!(s.log_format, LogFormat::Text);
        let error = refused(&format!("{}log: {{ format: yaml }}\n", minimal()));
        assert!(error.contains("format"), "{error}");
    }

    #[test]
    fn the_log_filter_is_one_tracing_parses() {
        let error = refused(&format!("{}log: {{ filter: '=' }}\n", minimal()));
        assert!(error.contains("log.filter"), "{error}");
        settings(&format!(
            "{}log: {{ filter: 'info,kube=warn,aap_controller=debug' }}\n",
            minimal()
        ));
    }

    #[test]
    fn the_trace_section_is_one_the_exporter_can_use() {
        // No endpoint: off, which is what an absent section says.
        let s = settings(&format!("{}telemetry: {{ otlp: {{}} }}\n", minimal()));
        assert!(s.telemetry.is_some_and(|t| t.endpoint.is_none()));
        // A URL with a credential, another scheme, no host, a sampler it does not know, a ratio above 1, a resource
        // attribute outside the closed list, a timeout outside 1 to 60000, and a header over plain http.
        let cases: [(&str, &str); 9] = [
            ("endpoint: http://u:p@c:4318/v1/traces", "endpoint"),
            ("endpoint: ftp://c/v1/traces", "endpoint"),
            ("endpoint: c:4318", "endpoint"),
            (
                "endpoint: http://c:4318/v1/traces\n    sampler: jaeger_remote",
                "sampler",
            ),
            (
                "endpoint: http://c:4318/v1/traces\n    sampler: traceidratio\n    samplerRatio: 1.5",
                "samplerRatio",
            ),
            (
                "endpoint: http://c:4318/v1/traces\n    resourceAttributes: { user.email: a }",
                "resourceAttributes",
            ),
            (
                "endpoint: http://c:4318/v1/traces\n    timeout: 60001",
                "timeout",
            ),
            (
                "endpoint: http://c:4318/v1/traces\n    headers: { authorization: { file: /h } }",
                "headers",
            ),
            (
                "endpoint: http://c:4318/v1/traces\n    serviceName: 'Not A Name'",
                "serviceName",
            ),
        ];
        for (body, key) in cases {
            let error = refused(&format!("{}telemetry:\n  otlp:\n    {body}\n", minimal()));
            assert!(
                error.contains(&format!("telemetry.otlp.{key}")),
                "{body}: {error}"
            );
        }
        // The accepted edge: https with a header, a ratio of 1, the whole resource, the longest timeout.
        settings(&format!(
            "{}telemetry:\n  otlp:\n    endpoint: https://c:4318/v1/traces\n    headers: {{ authorization: {{ file: /h }} }}\n    sampler: traceidratio\n    samplerRatio: 1\n    timeout: 60000\n    resourceAttributes: {{ deployment.environment.name: prod, k8s.cluster.name: c1.eu, service.namespace: aap }}\n",
            minimal()
        ));
    }

    #[test]
    fn the_run_pods_settings_are_the_charts_and_their_checks_are_named() {
        // The chart's block, as the chart renders it, is a file the operator takes.
        let s = settings(&with_run_pods(|_| {}));
        let run_pods = s.run_pods.expect("run pods");
        assert_eq!(run_pods.class_names(), ["standard"]);
        assert_eq!(run_pods.priority_class, "aap-operator-ns-run");
        // A mistake in it names the key, as `RunPodSettings::validate` does.
        let error = refused(&with_run_pods(|run_pods| {
            run_pods["quota"]["pods"] = serde_json::json!(0);
        }));
        assert!(error.contains("runPods.quota.pods"), "{error}");
        // A file from before the egress proxy, or with a switch the policy lost, is not the settings.
        let error = refused(&with_run_pods(|run_pods| {
            run_pods
                .as_object_mut()
                .expect("a map")
                .remove("egressProxy");
        }));
        assert!(error.contains("egressProxy"), "{error}");
        let error = refused(&with_run_pods(|run_pods| {
            run_pods["networkPolicy"]["enabled"] = serde_json::json!(false);
        }));
        assert!(error.contains("enabled"), "{error}");
    }

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("aap-load-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_file_that_cannot_be_read_is_exit_1_and_one_that_is_refused_is_78() {
        let dir = temp("codes");
        // Cannot be read: a missing path, and a directory.
        let missing = load(&dir.join("nope.yaml")).unwrap_err();
        assert!(matches!(missing, LoadError::Unreadable(_)), "{missing}");
        assert_eq!(missing.exit_code(), 1);
        let directory = load(&dir).unwrap_err();
        assert!(matches!(directory, LoadError::Unreadable(_)), "{directory}");
        assert_eq!(directory.exit_code(), 1);
        // Refused: invalid YAML, an unknown key, a wrong version.
        for (name, text, fragment) in [
            ("yaml.yaml", "version: [1\n", "not valid"),
            ("key.yaml", "version: 1\nregistry:\n  tokne: x\n", "tokne"),
            ("version.yaml", "version: 2\n", "version"),
        ] {
            let file = dir.join(name);
            std::fs::write(&file, text).unwrap();
            let error = load(&file).unwrap_err();
            assert!(matches!(error, LoadError::Refused(_)), "{name}: {error}");
            assert_eq!(error.exit_code(), 78, "{name}");
            assert!(error.to_string().contains(fragment), "{name}: {error}");
        }
        // ANR-1353: the run pods' egress rules are the operator's own check, so a hand-written file cannot reopen the
        // network the policy closes — and each is the refusal of the file, exit 78, naming the rule.
        for (rule, reason) in [
            (
                serde_json::json!({"ports": [{"port": 443}]}),
                "needs a `to`",
            ),
            (
                serde_json::json!({"to": [{"ipBlock": {"cidr": "0.0.0.0/0"}}]}),
                "covers every address",
            ),
        ] {
            let text = with_run_pods(|run_pods| {
                run_pods["networkPolicy"]["extraEgress"] = serde_json::json!([rule]);
            });
            let file = dir.join("egress.yaml");
            std::fs::write(&file, text).unwrap();
            let error = load(&file).unwrap_err();
            assert!(matches!(error, LoadError::Refused(_)), "{error}");
            assert_eq!(error.exit_code(), 78, "{error}");
            let text = error.to_string();
            assert!(
                text.contains("runPods.networkPolicy.extraEgress[0]"),
                "{text}"
            );
            assert!(text.contains(reason), "{text}");
        }
        // Not UTF-8: read, and refused for its content.
        let binary = dir.join("binary.yaml");
        std::fs::write(&binary, b"version: 1\n# \xff\xfe\n").unwrap();
        let error = load(&binary).unwrap_err();
        assert!(matches!(error, LoadError::Refused(_)), "{error}");
        assert_eq!(error.exit_code(), 78);
        assert!(error.to_string().contains("UTF-8"), "{error}");
        // Unreadable by mode: skipped under root, which reads anything.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file = dir.join("mode000.yaml");
            std::fs::write(&file, "version: 1\n").unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
            if std::fs::read_to_string(&file).is_err() {
                let error = load(&file).unwrap_err();
                assert!(matches!(error, LoadError::Unreadable(_)), "{error}");
                assert_eq!(error.exit_code(), 1);
            } else {
                eprintln!("skipped the mode 000 case: this process can read it (root)");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_is_not_there_says_which() {
        let error = format!(
            "{:#}",
            load(Path::new("/nonexistent/operator.yaml")).unwrap_err()
        );
        assert!(error.contains("/nonexistent/operator.yaml"), "{error}");
    }

    /// AD-063 (ANR-1656), slice G2: the deployment's signing block is stated whole or not at all, and each key says what it
    /// must. Nothing renders it yet, so the only thing to judge is the file.
    #[test]
    fn the_signing_settings_are_judged_at_load() {
        // Absent: this deployment signs nothing.
        assert!(settings(r#"{"version": 1}"#).signing.is_none());
        // An empty block is the same as absent, and so is one whose three keys are all empty.
        assert!(
            settings(r#"{"version": 1, "signing": {}}"#)
                .signing
                .is_none()
        );
        assert!(
            settings(
                r#"{"version": 1, "signing": {"issuerUrl": " ", "audience": "", "sidecarImage": ""}}"#
            )
            .signing
            .is_none()
        );

        // A block that names only its resources configures no sidecar: refused, not silently dropped (found in review).
        let error = refused(
            r#"{"version": 1, "signing": {"sidecarResources": {"limits": {"memory": "64Mi"}}}}"#,
        );
        assert!(error.contains("signing.sidecarResources"), "{error}");
        // The same with all three keys blank: a template's block, and still a sidecar's resources with no sidecar.
        let error = refused(
            r#"{"version": 1, "signing": {"issuerUrl": "", "audience": "", "sidecarImage": "", "sidecarResources": {"limits": {"memory": "64Mi"}}}}"#,
        );
        assert!(error.contains("signing.sidecarResources"), "{error}");
        // The image is pinned as the chart requires: a tag and a 64-hex digest, or it is refused here too.
        for image in [
            "ghcr.io/x/run-signer",
            "ghcr.io/x/run-signer:1.0.0",
            "ghcr.io/x/run-signer@sha256:0000000000000000000000000000000000000000000000000000000000000000",
            "ghcr.io/x/run-signer:1.0.0@sha256:abc",
            // A digest the lowercase rule refuses: one upper-case character among lower-case hex, which the chart's
            // `[0-9a-f]` refuses. Written this way and not as a run of capitals, which a secret scanner reads as a
            // Telegram bot token (a false positive it reported on this very line).
            "ghcr.io/x/run-signer:1.0.0@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaA",
            // A reference the chart refuses and the first spelling of this check accepted (found in review): white space in
            // it, and no repository before the tag (the chart's `[^[:space:]]+:` needs one).
            "ghcr.io/x di:1.0.0@sha256:0000000000000000000000000000000000000000000000000000000000000000",
            ":1.0.0@sha256:0000000000000000000000000000000000000000000000000000000000000000",
        ] {
            let text = format!(
                r#"{{"version": 1, "signing": {{"issuerUrl": "https://b", "audience": "https://broker.aap.svc", "sidecarImage": "{image}"}}}}"#
            );
            let error = refused(&text);
            assert!(error.contains("signing.sidecarImage"), "{image}: {error}");
        }
        // Some of them blank and some set is a deployment that believes it signs: refused, naming what it is.
        let error = refused(
            r#"{"version": 1, "signing": {"issuerUrl": "  ", "audience": "a", "sidecarImage": "i"}}"#,
        );
        assert!(error.contains("each non-empty"), "{error}");

        // A complete block, trimmed, with the sidecar's resources beside it.
        let signing = settings(
            r#"{"version": 1, "signing": {
                "issuerUrl": " https://broker.aap.svc ",
                "audience": "https://broker.aap.svc",
                "sidecarImage": "ghcr.io/x/run-signer:1.0.0@sha256:0000000000000000000000000000000000000000000000000000000000000000",
                "sidecarResources": {"requests": {"cpu": "10m"}, "limits": {"memory": "64Mi"}}
            }}"#,
        )
        .signing
        .expect("a complete block");
        assert_eq!(signing.issuer_url, "https://broker.aap.svc");
        assert_eq!(signing.audience, "https://broker.aap.svc");
        assert_eq!(
            signing.sidecar_image,
            "ghcr.io/x/run-signer:1.0.0@sha256:0000000000000000000000000000000000000000000000000000000000000000"
        );
        assert_eq!(
            signing
                .sidecar_resources
                .as_ref()
                .map(|r| r.limits.get("memory").cloned()),
            Some(Some("64Mi".to_owned()))
        );

        let complete = |change: &str| {
            format!(
                r#"{{"version": 1, "signing": {{"issuerUrl": "https://broker.aap.svc", "audience": "https://broker.aap.svc", "sidecarImage": "ghcr.io/x/run-signer:1.0.0@sha256:0000000000000000000000000000000000000000000000000000000000000000" {change}}}}}"#
            )
        };
        // Each of the three is required with the others.
        for key in ["issuerUrl", "audience", "sidecarImage"] {
            let text = match key {
                "issuerUrl" => {
                    r#"{"version": 1, "signing": {"audience": "a", "sidecarImage": "i"}}"#
                        .to_owned()
                }
                "audience" => {
                    r#"{"version": 1, "signing": {"issuerUrl": "https://b", "sidecarImage": "i"}}"#
                        .to_owned()
                }
                _ => r#"{"version": 1, "signing": {"issuerUrl": "https://b", "audience": "a"}}"#
                    .to_owned(),
            };
            let error = refused(&text);
            assert!(
                error.contains("set together or not at all"),
                "{key}: {error}"
            );
        }
        // The issuer's URL is absolute http or https, with no query, fragment or white space. The audience stays valid, so
        // that a refusal here can only be the URL's.
        for url in [
            "broker",
            "ftp://broker",
            "https://b?x=1",
            "https://b#f",
            "https://b c",
        ] {
            let text = format!(
                r#"{{"version": 1, "signing": {{"issuerUrl": "{url}", "audience": "https://broker.aap.svc", "sidecarImage": "ghcr.io/x/run-signer:1@sha256:0000000000000000000000000000000000000000000000000000000000000000"}}}}"#
            );
            let error = refused(&text);
            assert!(error.contains("signing.issuerUrl"), "{url}: {error}");
        }
        // The audience is 1 to 256 bytes with no white space.
        for audience in ["a b", &"x".repeat(257)] {
            let text = format!(
                r#"{{"version": 1, "signing": {{"issuerUrl": "https://b", "audience": "{audience}", "sidecarImage": "ghcr.io/x/run-signer:1@sha256:0000000000000000000000000000000000000000000000000000000000000000"}}}}"#
            );
            let error = refused(&text);
            assert!(error.contains("signing.audience"), "{audience}: {error}");
        }
        // The image is an image reference, not a sentence.
        let error = refused(
            r#"{"version": 1, "signing": {"issuerUrl": "https://b", "audience": "a", "sidecarImage": "two words"}}"#,
        );
        assert!(error.contains("signing.sidecarImage"), "{error}");
        // An unknown key is refused like every other block's.
        let error = refused(&complete(r#", "enabled": true"#));
        assert!(error.contains("enabled"), "{error}");
    }

    #[test]
    fn the_exit_code_of_a_refused_file_is_ex_config() {
        assert_eq!(EXIT_CONFIG, 78);
    }

    // ---- sharedPostgres (AD-024, amended)

    const SHARED: &str = "version: 1\nsharedPostgres:\n  adminUriFile: /etc/aap/shared-postgres/uri\n  host: pg-rw.databases.svc\n";

    #[test]
    fn shared_postgres_is_off_unless_the_file_says_it() {
        assert!(settings(&minimal()).shared_postgres.is_none());
    }

    #[test]
    fn shared_postgres_has_its_defaults() {
        let s = settings(SHARED).shared_postgres.unwrap();
        assert_eq!(
            s.admin_uri_file,
            std::path::PathBuf::from("/etc/aap/shared-postgres/uri")
        );
        assert_eq!(s.admin_ca_file, None);
        assert_eq!(s.host, "pg-rw.databases.svc");
        assert_eq!(s.port, 5432);
        assert_eq!(s.agent_ssl, aap_store_postgres::SslMode::Disable);
        assert_eq!(s.agent_root_cert, None);
    }

    #[test]
    fn shared_postgres_takes_every_member() {
        let text = format!(
            "{SHARED}  adminCaFile: /etc/aap/shared-postgres/ca.crt\n  port: 6432\n  agentSslMode: verify-full\n  agentSslRootCert: system\n"
        );
        let s = settings(&text).shared_postgres.unwrap();
        assert_eq!(
            s.admin_ca_file,
            Some(std::path::PathBuf::from("/etc/aap/shared-postgres/ca.crt"))
        );
        assert_eq!(s.port, 6432);
        assert_eq!(s.agent_ssl, aap_store_postgres::SslMode::VerifyFull);
        assert_eq!(s.agent_root_cert.as_deref(), Some("system"));
    }

    #[test]
    fn shared_postgres_that_is_incomplete_or_odd_is_refused() {
        // No host, no file: the operator would start and every agent of that kind would fail.
        assert!(refused("version: 1\nsharedPostgres:\n  host: pg\n").contains("adminUriFile"));
        assert!(refused("version: 1\nsharedPostgres:\n  adminUriFile: /u\n").contains("host"));
        // A path is absolute: a relative one is read from wherever the process runs.
        assert!(
            refused(&SHARED.replace("/etc/aap/shared-postgres/uri", "uri")).contains("absolute")
        );
        // The host is a name or an address, not a URL and not a string with a path or a userinfo in it.
        for host in ["pg/x", "user@pg", "pg:5432", "", "a b"] {
            let text = SHARED.replace("pg-rw.databases.svc", &format!("\"{host}\""));
            assert!(refused(&text).contains("host"), "{host}");
        }
        // Brackets hold one IPv6 address and nothing else: a port after it would get a second one in the connection string.
        for host in [
            "[::1]:5432",
            "[fd00::5]:5432",
            "[::1",
            "::1]",
            "pg]",
            "[pg:5432]",
            "[[::1]]",
        ] {
            let text = SHARED.replace("pg-rw.databases.svc", &format!("\"{host}\""));
            assert!(refused(&text).contains("sharedPostgres.host"), "{host}");
        }
        for host in ["10.0.0.5", "[::1]", "[fd00::5]", "[::ffff:10.0.0.5]"] {
            let text = SHARED.replace("pg-rw.databases.svc", &format!("\"{host}\""));
            assert_eq!(settings(&text).shared_postgres.unwrap().host, host);
        }
        assert!(refused(&format!("{SHARED}  port: 0\n")).contains("port"));
        assert!(refused(&format!("{SHARED}  agentSslMode: require\n")).contains("agentSslMode"));
        // A root certificate means nothing without TLS.
        assert!(
            refused(&format!("{SHARED}  agentSslRootCert: system\n")).contains("agentSslRootCert")
        );
        assert!(refused(&format!("{SHARED}  mystery: 1\n")).contains("mystery"));
    }

    #[test]
    fn the_file_holds_no_credential_for_the_cluster() {
        // The administrator's connection string is in a file of the pod, never in this one: no member takes it.
        assert!(
            refused(&format!("{SHARED}  adminUri: postgresql://a:b@c/d\n")).contains("adminUri")
        );
        assert!(refused(&format!("{SHARED}  password: x\n")).contains("password"));
    }
}
