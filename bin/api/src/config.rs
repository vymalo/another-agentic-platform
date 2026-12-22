//! The configuration file: one YAML document, read at start, and refused whole when anything in it is wrong.
//!
//! **There is no secret in it.** The API checks tokens against the issuer's public keys and reaches the cluster with its
//! ServiceAccount; a secret in an agent is a reference to a Secret key. An unknown key is refused at every level, so that a
//! misspelt key stops the API at start and does not leave a setting on its default: `deny_unknown_fields` where the types
//! are this file's own, and, for the types of the CRDs below `defaults`, whatever the types do not write back.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use aap_auth_oidc::{DpopConfig, OidcConfig};
use aap_auth_workload::{IdentityMode, WorkloadClient, WorkloadClients};
use aap_forms::Defaults;
use aap_platform_api::CorsOrigins;
use aap_trace_otlp::OtlpSection;
use anyhow::{Context, Result, bail};
use serde::Deserialize;

const DEFAULT_LISTEN: &str = "0.0.0.0:8080";
const DEFAULT_HEALTH: &str = "0.0.0.0:8081";
const DEFAULT_METRICS: &str = "127.0.0.1:9090";

fn default_listen() -> SocketAddr {
    DEFAULT_LISTEN
        .parse()
        .unwrap_or_else(|_| SocketAddr::from(([0, 0, 0, 0], 8080)))
}

/// The main listener: the file's `listen` when it says one, else `HOST` and `PORT` (ANR-1564, AD-064 amended), else the
/// default. `serde` calls this only when the key is **absent**, which is exactly the precedence: a file that names
/// `listen` — even the default address — wins, and the environment fills in when the file leaves it out.
fn listen() -> SocketAddr {
    host_and_port()
        .ok()
        .flatten()
        .unwrap_or_else(default_listen)
}

/// `HOST` and `PORT`, the pair a platform that randomises a listen address sets: **both or neither**, and a pair that
/// does not make an address is refused by [`ApiConfig::validate`] rather than silently ignored. An IPv6 host is
/// bracketed (`::` becomes `[::]:8080`).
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

fn health() -> SocketAddr {
    DEFAULT_HEALTH
        .parse()
        .unwrap_or_else(|_| SocketAddr::from(([0, 0, 0, 0], 8081)))
}

fn version_one() -> u32 {
    1
}

fn default_filter() -> String {
    "info".to_owned()
}

fn metrics() -> SocketAddr {
    DEFAULT_METRICS
        .parse()
        .unwrap_or_else(|_| SocketAddr::from(([127, 0, 0, 1], 9090)))
}

/// The file, as it is read. [`validate`](Self::validate) says whether the API can work with it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApiConfig {
    /// Where the API listens.
    #[serde(default = "listen")]
    pub listen: SocketAddr,
    /// Where `/healthz` and `/readyz` are served.
    #[serde(default = "health")]
    pub health_listen: SocketAddr,
    /// Where `/metrics` is served (Prometheus text, no authentication: a port of its own, never the API's).
    #[serde(default = "metrics")]
    pub metrics_listen: SocketAddr,
    /// The shape of this file. `1` is the only one there is; absent, it is `1` (a file from before the key).
    #[serde(default = "version_one")]
    pub version: u32,
    /// The log: its filter is the only setting, as `RUST_LOG` used to be.
    #[serde(default)]
    pub log: LogSection,
    /// Traces (K5): the `telemetry.otlp` section, as the `OTEL_*` variables used to say it. Absent: no span is made.
    #[serde(default)]
    pub telemetry: TelemetrySection,
    /// Whose tokens are accepted.
    pub oidc: OidcConfig,
    /// How tokens may be presented, beyond a bearer. Absent: a bearer only.
    #[serde(default)]
    pub auth: AuthSection,
    /// Which browser origins may call the API.
    #[serde(default)]
    pub cors: CorsSection,
    /// What a new agent gets besides what its form sets; its `namespace` is the API's.
    pub defaults: Defaults,
    /// The workloads the mutual-TLS listener accepts (ANR-1011, ANR-1482, AD-077): each an identity (a
    /// SPIFFE id in `uriSan` mode, a DNS SAN in `dnsSan`) and what it may do, of which only the two
    /// workload permissions are grantable (`platform:agents.own` and `platform:agents.read.owner`,
    /// AD-072). Absent or empty with no `workloadListener`: there is no such listener.
    #[serde(default)]
    pub workload_clients: Vec<WorkloadClient>,
    /// Which identity mode the listener reads (ANR-1482, AD-077). Default: `uriSan` (the legacy
    /// mode-2 behaviour, where the `workloadClients` list is keyed by SPIFFE id).
    #[serde(default)]
    pub workload_clients_mode: IdentityMode,
    /// The trust domain (AD-077 decision 4) — a deployment value the chart names and the PKI role
    /// uses. The binary matches a URI SAN by the full SPIFFE id and does not read this field; it is
    /// part of the file's shape so that a chart render which names a trust domain still loads.
    #[serde(default)]
    #[allow(dead_code)]
    pub workload_trust_domain: String,
    /// The mutual-TLS listener of the workloads (ANR-1011). Absent: no workload can call the API, and the person's listener is
    /// all there is.
    #[serde(default)]
    pub workload_listener: Option<WorkloadListener>,
    /// The public API catalogue at `/.well-known/api-catalog` (AD-085, RFC 9727), on the person's listener. Absent: the
    /// default, derived from `listen` and `healthListen`.
    #[serde(default)]
    pub catalog: Option<CatalogSection>,
    /// The GitHub App manifest flow (ADR 0131). Absent: no `/github-app/...` route.
    #[serde(default)]
    pub github_app: Option<GithubAppSection>,
}

/// `catalog`: what `GET /.well-known/api-catalog` lists. A link is an absolute `http(s)` URL or a `/path` on `baseUrl`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CatalogSection {
    /// The public origin, `https://host[:port]`. Absent: `http://` and `listen` (`localhost` for an unspecified address).
    pub base_url: Option<String>,
    /// The APIs. Absent: `/v1`, with its OpenAPI document, its documentation and the health endpoint on `healthListen`.
    /// **Required when `baseUrl` is set**: the health port's public address cannot be guessed.
    pub apis: Option<Vec<CatalogApi>>,
    /// Other catalogues (`api-catalog` relation).
    #[serde(default)]
    pub catalogs: Vec<String>,
    /// Seconds a client may keep the answer: 1 to 86400, default 300.
    pub max_age_secs: Option<u64>,
}

/// One API of the catalogue.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CatalogApi {
    /// The API's root.
    pub anchor: String,
    /// A name a person reads.
    pub title: String,
    /// `service-desc` links.
    #[serde(default)]
    pub service_desc: Vec<CatalogLink>,
    /// `service-doc` links.
    #[serde(default)]
    pub service_doc: Vec<CatalogLink>,
    /// `status` links; at least one.
    pub status: Vec<CatalogLink>,
    /// `service-meta` links.
    #[serde(default)]
    pub service_meta: Vec<CatalogLink>,
}

/// One link of the catalogue.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CatalogLink {
    /// An absolute URL or a `/path`.
    pub href: String,
    /// Its media type.
    #[serde(rename = "type")]
    pub media_type: Option<String>,
    /// A label.
    pub title: Option<String>,
}

const DEFAULT_DOC: &str =
    "https://github.com/vymalo/another-agentic-platform/blob/main/docs/reference/openapi.md";

fn spec_link(l: &CatalogLink) -> crate::catalog::LinkSpec {
    crate::catalog::LinkSpec {
        href: l.href.clone(),
        media_type: l.media_type.clone(),
        title: l.title.clone(),
    }
}

/// The host a client reaches this process at, from an address it listens on: `localhost` for an unspecified one.
fn host_of(addr: SocketAddr) -> String {
    if addr.ip().is_unspecified() {
        "localhost".to_owned()
    } else if addr.ip().is_ipv6() {
        format!("[{}]", addr.ip())
    } else {
        addr.ip().to_string()
    }
}

/// The catalogue (AD-085): the file's section, or the default derived from the addresses the process listens on. The
/// refusals name the key and never the value.
fn build_catalog(
    section: Option<&CatalogSection>,
    listen: SocketAddr,
    health: SocketAddr,
) -> Result<crate::catalog::Catalog> {
    use crate::catalog::{ApiSpec, CatalogSpec, LinkSpec};
    let host = host_of(listen);
    let link = |href: String, t: Option<&str>| LinkSpec {
        href,
        media_type: t.map(str::to_owned),
        title: None,
    };
    let section_base = section.and_then(|s| s.base_url.clone());
    let apis = match section.and_then(|s| s.apis.as_ref()) {
        Some(apis) => apis
            .iter()
            .map(|a| ApiSpec {
                anchor: a.anchor.clone(),
                title: a.title.clone(),
                service_desc: a.service_desc.iter().map(spec_link).collect(),
                service_doc: a.service_doc.iter().map(spec_link).collect(),
                status: a.status.iter().map(spec_link).collect(),
                service_meta: a.service_meta.iter().map(spec_link).collect(),
            })
            .collect(),
        None if section_base.is_some() => {
            bail!(
                "catalog.apis: name the APIs when catalog.baseUrl is set: the health endpoint's public address cannot be guessed"
            )
        }
        None => vec![ApiSpec {
            anchor: "/v1".to_owned(),
            title: "Platform API v1".to_owned(),
            service_desc: vec![link(
                "/v1/openapi.json".to_owned(),
                Some("application/json"),
            )],
            service_doc: vec![link(DEFAULT_DOC.to_owned(), Some("text/html"))],
            // The API's listener serves no health route and the health listener is a port of its own. The host is the
            // anchor's, never the bind address of `healthListen`: `0.0.0.0` or an internal IP is no address a reader can use.
            status: vec![link(
                format!("http://{host}:{}/readyz", health.port()),
                None,
            )],
            service_meta: Vec::new(),
        }],
    };
    let spec = CatalogSpec {
        base_url: section_base.unwrap_or_else(|| format!("http://{host}:{}", listen.port())),
        apis,
        catalogs: section.map(|s| s.catalogs.clone()).unwrap_or_default(),
        max_age_secs: section.and_then(|s| s.max_age_secs),
    };
    crate::catalog::Catalog::new(&spec).map_err(|errors| {
        anyhow::anyhow!(
            "{}",
            errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )
    })
}

/// How a log line is written (`log.format`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    /// One JSON object per line, with no colour. The default.
    #[default]
    Json,
    /// The human-readable line, with colour.
    Text,
}

/// The `log` block.
#[derive(Debug, Deserialize)]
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

/// The `telemetry` block: the traces, of which the OTLP section is the only one there is.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TelemetrySection {
    /// Where the spans go. Absent or empty: off, and the API makes none.
    #[serde(default)]
    pub otlp: Option<OtlpSection>,
}

/// The `workloadListener` block: where the mutual-TLS listener is and the files it reads. **Paths, not contents**: the key is
/// a mounted file, never a value of this file.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkloadListener {
    /// Where it listens.
    pub listen: SocketAddr,
    /// The server certificate chain (PEM) the API presents, which the workload checks against its own trust.
    pub cert_file: PathBuf,
    /// The key of that certificate (PEM, PKCS#8, PKCS#1 or SEC1). Re-read when the file changes.
    pub key_file: PathBuf,
    /// The CA bundle (PEM) that client certificates must chain to: the one trust of this listener.
    pub client_ca_file: PathBuf,
    /// How long a peer has to finish its TLS handshake, in seconds (1 to 60).
    #[serde(default = "default_handshake_timeout_secs")]
    pub handshake_timeout_secs: u64,
    /// How many handshakes one source address may have in flight (1 to 1024): the next connection of that address is closed at once.
    #[serde(default = "default_max_handshakes_per_ip")]
    pub max_handshakes_per_ip: usize,
    /// How many connections may be open at once, all sources together (1 to 65536).
    #[serde(default = "default_max_connections")]
    pub max_connections: usize,
    /// The longest lifetime a presented workload certificate may have before the listener warns, in seconds (1 to 31536000). Absent: no
    /// warning. **Never a refusal** (ANR-1374): the lifetime is the issuer's, and a deployment whose PKI is not this one's would break.
    #[serde(default)]
    pub max_leaf_lifetime_secs: Option<u64>,
    /// The URL of the workload PKI's CRL (ANR-1373). Absent or empty: no revocation check. With it, every certificate is
    /// checked against the list, and a list that was never read or is past `crlMaxAgeSecs` refuses every certificate.
    #[serde(default)]
    pub crl_url: Option<String>,
    /// How often the CRL is fetched, in seconds (default 600; 1 to 86400). It must leave room for at least two attempts before
    /// `crlMaxAgeSecs`, or a slow fetch becomes a fail-closed outage.
    #[serde(default)]
    pub crl_refresh_secs: Option<u64>,
    /// The oldest a CRL may be and still be used, in seconds (default 7200, 2 h; 60 to 86400). **Raising it admits a revoked
    /// certificate for that long**: it is the one bound a deployment should think about before changing.
    #[serde(default)]
    pub crl_max_age_secs: Option<u64>,
}

fn default_handshake_timeout_secs() -> u64 {
    5
}

fn default_max_handshakes_per_ip() -> usize {
    8
}

fn default_max_connections() -> usize {
    256
}

/// The refresh period of the workload revocation list when the file names no other: ten minutes.
const DEFAULT_CRL_REFRESH_SECS: u64 = 600;
/// The oldest a workload revocation list may be: two hours, the bound the workload-certificate decision names.
const DEFAULT_CRL_MAX_AGE_SECS: u64 = 2 * 60 * 60;

/// `githubApp`: the GitHub App manifest flow, at `/github-app/...` on the person's listener (ADR 0131). Absent: no such
/// route, and an agent that asks for a GitHub identity is not served.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GithubAppSection {
    /// The platform's public origin, `https://host`: where GitHub redirects the person's browser back to
    /// (`<publicUrl>/github-app/callback`).
    pub public_url: String,
    /// A file with the key the flow's `state` is signed with (at least 32 bytes), mounted from a Secret.
    pub state_key_file: PathBuf,
    /// The public origin of the hooks host, `https://hooks.<domain>` (ADR 0136): an App's webhook is
    /// `<hooksUrl>/github/apps/<hook>/webhook`. Absent: Apps are made with no webhook.
    #[serde(default)]
    pub hooks_url: Option<String>,
    /// GitHub's web root, for GitHub Enterprise. Default `https://github.com`.
    #[serde(default)]
    pub github_url: Option<String>,
    /// GitHub's API root, for GitHub Enterprise. Default `https://api.github.com`.
    #[serde(default)]
    pub github_api_url: Option<String>,
    /// The namespace of the registry's ConfigMaps. Default: the API's own (`defaults.namespace`).
    #[serde(default)]
    pub namespace: Option<String>,
    /// Where the private keys are written.
    pub openbao: OpenBaoSection,
}

/// `githubApp.openbao`: the write-only secret store. The role it logs in with may `create` and `update`
/// `<mount>/data/github-apps/*` and nothing else.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenBaoSection {
    /// The address.
    pub addr: String,
    /// The KV v2 mount. Default `secret`.
    #[serde(default = "default_kv_mount")]
    pub mount: String,
    /// An enterprise namespace.
    #[serde(default)]
    pub namespace: Option<String>,
    /// A CA bundle (PEM) for a private certificate.
    #[serde(default)]
    pub ca_file: Option<PathBuf>,
    /// Log in with the pod's ServiceAccount token. Exactly one of this and `tokenFile`.
    #[serde(default)]
    pub kubernetes: Option<OpenBaoKubernetes>,
    /// A token in a file (renewed by an agent). Exactly one of this and `kubernetes`.
    #[serde(default)]
    pub token_file: Option<PathBuf>,
}

/// `githubApp.openbao.kubernetes`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenBaoKubernetes {
    /// The OpenBao role, bound to the API's namespace and ServiceAccount.
    pub role: String,
    /// The auth method's mount. Default `kubernetes`.
    #[serde(default = "default_k8s_mount")]
    pub mount: String,
    /// The ServiceAccount token file. Default the pod's own.
    #[serde(default = "default_jwt_path")]
    pub jwt_path: PathBuf,
}

fn default_kv_mount() -> String {
    "secret".to_owned()
}

fn default_k8s_mount() -> String {
    "kubernetes".to_owned()
}

fn default_jwt_path() -> PathBuf {
    PathBuf::from("/var/run/secrets/kubernetes.io/serviceaccount/token")
}

/// [`GithubAppSection`], checked. The files are read when the API starts, not here.
#[derive(Debug)]
pub struct GithubAppSettings {
    /// The platform's public origin.
    pub public_url: reqwest::Url,
    /// The state key's file.
    pub state_key_file: PathBuf,
    /// The hooks host's origin, when Apps get a webhook.
    pub hooks_url: Option<reqwest::Url>,
    /// GitHub's web root, when not github.com.
    pub github_url: Option<reqwest::Url>,
    /// GitHub's API root, when not api.github.com.
    pub github_api_url: Option<reqwest::Url>,
    /// The namespace of the registry.
    pub namespace: String,
    /// The secret store.
    pub openbao: aap_github_app_store::OpenBaoConfig,
    /// The CA bundle's file.
    pub openbao_ca_file: Option<PathBuf>,
}

fn http_url(key: &str, text: &str, origin_only: bool) -> Result<reqwest::Url> {
    let url = reqwest::Url::parse(text.trim())
        .map_err(|_| anyhow::anyhow!("{key}: {text:?} is not a URL"))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        bail!("{key}: {text:?} is not an http:// or https:// URL");
    }
    if origin_only && (url.path() != "/" || url.query().is_some() || url.fragment().is_some()) {
        bail!("{key}: {text:?} must be an origin, scheme and host, with no path");
    }
    Ok(url)
}

fn github_app(
    section: Option<GithubAppSection>,
    api_namespace: &str,
) -> Result<Option<GithubAppSettings>> {
    use aap_github_app_store::{OpenBaoAuth, OpenBaoConfig};
    let Some(s) = section else { return Ok(None) };
    let public_url = http_url("githubApp.publicUrl", &s.public_url, true)?;
    if !s.state_key_file.is_absolute() {
        bail!(
            "githubApp.stateKeyFile: {} is not an absolute path",
            s.state_key_file.display()
        );
    }
    let addr = http_url("githubApp.openbao.addr", &s.openbao.addr, true)?;
    let auth = match (s.openbao.kubernetes, s.openbao.token_file) {
        (Some(k), None) => OpenBaoAuth::Kubernetes {
            role: k.role,
            mount: k.mount,
            jwt_path: k.jwt_path,
        },
        (None, Some(file)) if file.is_absolute() => OpenBaoAuth::TokenFile(file),
        (None, Some(file)) => {
            bail!(
                "githubApp.openbao.tokenFile: {} is not an absolute path",
                file.display()
            )
        }
        _ => bail!("githubApp.openbao: exactly one of kubernetes and tokenFile"),
    };
    let openbao = OpenBaoConfig {
        addr,
        mount: s.openbao.mount,
        auth,
        namespace: s.openbao.namespace,
        ca_pem: None,
    };
    // The same check the writer makes, so a mount or a role that cannot sit in a path stops `--check`.
    aap_github_app_store::OpenBaoSecretWriter::new(openbao.clone())
        .map_err(|e| anyhow::anyhow!("githubApp.openbao: {e}"))?;
    Ok(Some(GithubAppSettings {
        public_url,
        state_key_file: s.state_key_file,
        hooks_url: s
            .hooks_url
            .as_deref()
            .map(|u| http_url("githubApp.hooksUrl", u, true))
            .transpose()?,
        github_url: s
            .github_url
            .as_deref()
            .map(|u| http_url("githubApp.githubUrl", u, true))
            .transpose()?,
        github_api_url: s
            .github_api_url
            .as_deref()
            .map(|u| http_url("githubApp.githubApiUrl", u, true))
            .transpose()?,
        namespace: s.namespace.unwrap_or_else(|| api_namespace.to_owned()),
        openbao,
        openbao_ca_file: s.openbao.ca_file,
    }))
}

/// The `auth` block.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AuthSection {
    /// DPoP-bound tokens (RFC 9449). Absent: the `DPoP` scheme is not read and a token with `cnf` is refused.
    #[serde(default)]
    pub dpop: Option<DpopConfig>,
}

/// The `cors` block.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CorsSection {
    /// Exact origins, `scheme://host[:port]`. Empty: no CORS. A wildcard is refused.
    #[serde(default)]
    pub allowed_origins: Vec<String>,
}

/// A configuration the API can work with.
#[derive(Debug)]
pub struct Settings {
    /// Where the API listens.
    pub listen: SocketAddr,
    /// Where the health endpoints are.
    pub health_listen: SocketAddr,
    /// Where `/metrics` is.
    pub metrics_listen: SocketAddr,
    /// The authenticator's configuration (validated).
    pub oidc: OidcConfig,
    /// DPoP, when the file configures it (validated).
    pub dpop: Option<DpopConfig>,
    /// The browser origins (validated).
    pub cors: CorsOrigins,
    /// The deployment's defaults (checked).
    pub defaults: Defaults,
    /// The workload listener, when there is one (validated).
    pub workload: Option<WorkloadSettings>,
    /// The `tracing` filter of the log (validated).
    pub log_filter: String,
    /// How a line of the log is written.
    pub log_format: LogFormat,
    /// The traces, when the file asks for them (validated).
    pub telemetry: Option<OtlpSection>,
    /// The public API catalogue (AD-085), served beside the API on the person's listener.
    pub catalog: crate::catalog::Catalog,
    /// The GitHub App manifest flow, when the file names it.
    pub github_app: Option<GithubAppSettings>,
}

/// The workload listener and who may use it.
#[derive(Debug)]
pub struct WorkloadSettings {
    /// Where it listens, and the files it reads.
    pub listener: WorkloadListener,
    /// The identities it accepts, validated (the two workload permissions only).
    pub clients: WorkloadClients,
    /// The revocation list it checks certificates against (ANR-1373). Absent: no check.
    pub crl: Option<CrlSettings>,
}

/// Where the workload revocation list comes from and how old it may be (ANR-1373, `workloadListener.crlUrl`).
#[derive(Debug, Clone)]
pub struct CrlSettings {
    /// The endpoint.
    pub url: String,
    /// How often it is fetched.
    pub refresh: Duration,
    /// The oldest it may be and still be used.
    pub max_age: Duration,
}

impl ApiConfig {
    /// Read a file's text.
    ///
    /// # Errors
    ///
    /// The text is not YAML, or is not this file (a key it does not have, a value of the wrong type, a missing block).
    pub fn parse(text: &str) -> Result<Self> {
        let config: Self = serde_yaml::from_str(text).context("the configuration is not valid")?;
        // The types below `defaults` are the CRDs' own (`aap-api`, `k8s-openapi`): their serde is the CRDs' schema and
        // does not deny unknown fields, so a typo there would be dropped without a word. What the file says that the
        // types do not write back is found on the raw document.
        let raw: serde_json::Value =
            serde_yaml::from_str(text).context("the configuration is not valid")?;
        let typed = serde_json::to_value(&config.defaults)
            .context("the defaults could not be written back")?;
        let mut unknown = Vec::new();
        collect_unknown(
            raw.get("defaults").unwrap_or(&serde_json::Value::Null),
            &typed,
            "defaults",
            &mut unknown,
        );
        if !unknown.is_empty() {
            bail!(
                "the configuration is not valid: {} is not a setting of the API (a misspelt key would leave a default in its place)",
                unknown.join(", ")
            );
        }
        Ok(config)
    }

    /// Whether the API can work with this file, and the settings if it can.
    ///
    /// # Errors
    ///
    /// The first setting that is wrong, named: an issuer that is not an `http(s)` URL, no audience, an origin that is a
    /// wildcard, a deployment default that would make the operator refuse every agent.
    pub fn validate(self) -> Result<Settings> {
        if self.version != 1 {
            bail!(
                "version: {} is not a version of this file (1 is)",
                self.version
            );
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
        // A `HOST`/`PORT` pair that does not parse is refused here, so `--check` and the start say so (ANR-1564).
        host_and_port().map_err(|why| anyhow::anyhow!("{why}"))?;
        self.oidc.validate().context("oidc")?;
        if let Some(dpop) = &self.auth.dpop {
            dpop.validate().context("auth.dpop")?;
        }
        let cors = CorsOrigins::new(&self.cors.allowed_origins).context("cors")?;
        let problems = self.defaults.check();
        if !problems.is_empty() {
            bail!(
                "defaults: the deployment's defaults are not usable: {}",
                problems.join("; ")
            );
        }
        check_image_registries(self.defaults.allowed_image_registries.as_deref())?;
        let workload = workload(
            self.workload_clients,
            self.workload_listener,
            self.workload_clients_mode,
        )?;
        let mut listeners = vec![
            ("listen", self.listen),
            ("healthListen", self.health_listen),
            ("metricsListen", self.metrics_listen),
        ];
        if let Some(w) = &workload {
            listeners.push(("workloadListener.listen", w.listener.listen));
        }
        check_ports(&listeners)?;
        let catalog = build_catalog(self.catalog.as_ref(), self.listen, self.health_listen)
            .context("catalog")?;
        Ok(Settings {
            workload,
            log_filter: self.log.filter,
            log_format: self.log.format,
            telemetry: self.telemetry.otlp,
            listen: self.listen,
            health_listen: self.health_listen,
            metrics_listen: self.metrics_listen,
            oidc: self.oidc,
            dpop: self.auth.dpop,
            cors,
            github_app: github_app(self.github_app, &self.defaults.namespace)?,
            defaults: self.defaults,
            catalog,
        })
    }
}

/// The workload listener and its clients, or none. **Both or neither**: a listener that names no workload would accept every
/// handshake and answer `403` to each, and clients with no listener would be a setting that does nothing, which the file refuses
/// to say silently.
fn workload(
    clients: Vec<WorkloadClient>,
    listener: Option<WorkloadListener>,
    mode: IdentityMode,
) -> Result<Option<WorkloadSettings>> {
    let Some(listener) = listener else {
        if clients.is_empty() {
            return Ok(None);
        }
        bail!(
            "workloadClients names workloads and there is no workloadListener for them to call: add the listener, or remove the clients"
        );
    };
    // ANR-1374: the longest lifetime a presented leaf may have before the listener warns. It is the listener's, not the clients', so it
    // is carried into the block the authenticator reads.
    let clients = WorkloadClients {
        mode,
        clients,
        max_leaf_lifetime_secs: listener.max_leaf_lifetime_secs.map(|s| s as i64),
    };
    if clients.clients.is_empty() {
        bail!(
            "workloadListener is set and workloadClients is empty: a listener that accepts no workload is a mistake (name the workloads, or remove the listener)"
        );
    }
    // The identities and permissions: a permission outside the two workload ones, a duplicate or an empty id is refused here,
    // at load, with the entry it is in.
    clients.table().context("workloadClients")?;
    for (key, path) in [
        ("certFile", &listener.cert_file),
        ("keyFile", &listener.key_file),
        ("clientCaFile", &listener.client_ca_file),
    ] {
        if !path.is_absolute() {
            bail!(
                "workloadListener.{key}: {} is not an absolute path (the chart mounts these files; a relative path would depend on where the process started)",
                path.display()
            );
        }
    }
    for (key, value, max) in [
        ("handshakeTimeoutSecs", listener.handshake_timeout_secs, 60),
        (
            "maxHandshakesPerIp",
            listener.max_handshakes_per_ip as u64,
            1024,
        ),
        ("maxConnections", listener.max_connections as u64, 65536),
    ] {
        if !(1..=max).contains(&value) {
            bail!("workloadListener.{key}: {value} is not between 1 and {max}");
        }
    }
    if let Some(secs) = listener.max_leaf_lifetime_secs
        && !(1..=31_536_000).contains(&secs)
    {
        bail!(
            "workloadListener.maxLeafLifetimeSecs: {secs} is not between 1 and 31536000 (a year): a lifetime beyond that is no lifetime, and the setting is a warning"
        );
    }
    let crl = crl(&listener)?;
    Ok(Some(WorkloadSettings {
        listener,
        clients,
        crl,
    }))
}

/// The revocation list the file names, or none. A list needs a source: the two bounds without a URL are a setting that would do
/// nothing, and a refresh too close to the bound would turn a slow fetch into a fail-closed outage.
fn crl(listener: &WorkloadListener) -> Result<Option<CrlSettings>> {
    let url = listener.crl_url.as_deref().map_or("", str::trim);
    if url.is_empty() {
        if listener.crl_refresh_secs.is_some() || listener.crl_max_age_secs.is_some() {
            bail!(
                "workloadListener.crlRefreshSecs and crlMaxAgeSecs are set and workloadListener.crlUrl is not: a revocation list has no source"
            );
        }
        return Ok(None);
    }
    if url.chars().any(char::is_whitespace) {
        bail!("workloadListener.crlUrl: {url:?} is not an http:// or https:// URL");
    }
    let parsed = reqwest::Url::parse(url)
        .map_err(|_| anyhow::anyhow!("workloadListener.crlUrl: {url:?} is not a URL"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        bail!("workloadListener.crlUrl: {url:?} is not an http:// or https:// URL");
    }
    // Plain HTTP is for an endpoint the network path cannot be an attacker on: loopback, or a Kubernetes Service name.
    // Anything else can be rewritten before the list's signature is checked, so it must be HTTPS.
    if parsed.scheme() == "http" {
        let host = parsed.host_str().unwrap_or("");
        let loopback = matches!(host, "localhost" | "127.0.0.1" | "::1");
        let in_cluster = host.ends_with(".svc") || host.ends_with(".svc.cluster.local");
        if !loopback && !in_cluster {
            bail!(
                "workloadListener.crlUrl: {url:?} uses plain http:// to a host that is not loopback or cluster-internal: a network path that can rewrite the list before its signature is checked. Use https://, or an http://<service>.<namespace>.svc address"
            );
        }
    }
    let refresh = listener
        .crl_refresh_secs
        .unwrap_or(DEFAULT_CRL_REFRESH_SECS);
    let max_age = listener
        .crl_max_age_secs
        .unwrap_or(DEFAULT_CRL_MAX_AGE_SECS);
    if !(1..=86_400).contains(&refresh) {
        bail!("workloadListener.crlRefreshSecs: {refresh} is not between 1 and 86400 (a day)");
    }
    if !(60..=86_400).contains(&max_age) {
        bail!("workloadListener.crlMaxAgeSecs: {max_age} is not between 60 and 86400 (a day)");
    }
    if refresh.saturating_mul(2) > max_age {
        bail!(
            "workloadListener.crlRefreshSecs ({refresh}) must leave room for at least two attempts before crlMaxAgeSecs ({max_age}): a slow fetch would otherwise become a fail-closed outage"
        );
    }
    Ok(Some(CrlSettings {
        url: url.to_owned(),
        refresh: Duration::from_secs(refresh),
        max_age: Duration::from_secs(max_age),
    }))
}

/// No two listeners on one port: the second `bind` would fail at start ("Address already in use"), so `--check` says it first.
fn check_ports(listeners: &[(&str, SocketAddr)]) -> Result<()> {
    for (i, (a, addr_a)) in listeners.iter().enumerate() {
        for (b, addr_b) in &listeners[i + 1..] {
            if addr_a.port() == addr_b.port() {
                bail!(
                    "{a} and {b} are both on port {}: the API, the health endpoints, /metrics and the workload listener are separate listeners and each needs a port of its own",
                    addr_a.port()
                );
            }
        }
    }
    Ok(())
}

/// The members of `raw` (what the file says) that `typed` (the types it was read into, written back) does not have:
/// what serde dropped. An explicit `null` is absence, not a loss: the optional members are written back as nothing.
///
/// Sound because no type below `defaults` skips a member it holds when it writes (only `None`, which is what `null`
/// reads as), and complete because the types have no `flatten` and no `alias`.
fn collect_unknown(
    raw: &serde_json::Value,
    typed: &serde_json::Value,
    at: &str,
    out: &mut Vec<String>,
) {
    use serde_json::Value;
    match (raw, typed) {
        (Value::Object(r), Value::Object(t)) => {
            for (key, rv) in r {
                match t.get(key) {
                    Some(tv) => collect_unknown(rv, tv, &format!("{at}.{key}"), out),
                    None if rv.is_null() => {}
                    None => out.push(format!("{at}.{key}")),
                }
            }
        }
        (Value::Array(r), Value::Array(t)) => {
            for (i, rv) in r.iter().enumerate() {
                match t.get(i) {
                    Some(tv) => collect_unknown(rv, tv, &format!("{at}[{i}]"), out),
                    None => out.push(format!("{at}[{i}]")),
                }
            }
        }
        _ => {}
    }
}

/// `defaults.allowedImageRegistries`: **required, and not empty**.
///
/// `aap-forms` lets the list be absent (any registry) because the library cannot know the deployment. This binary does: an
/// administrator who holds `agents.write` and not `secrets.pick` can still name a folder agent's own `image`, and the pod of
/// that image is handed the model endpoint's API key and the A2A bearer. A deployment that has not said where images may
/// come from must not start with every registry allowed (the owner may relax this, §60a).
///
/// An entry is a registry host (and port, when it has one), as the forms compare it, and `Defaults::check` refuses what is
/// not one. It does not bound repositories: every image on the registry is admitted.
fn check_image_registries(list: Option<&[String]>) -> Result<()> {
    const WHY: &str = "an agent that pins its own image gets its pod the model endpoint's API key and the A2A bearer, so name the registries it may come from, for example [ghcr.io]";
    let Some(list) = list else {
        bail!("defaults.allowedImageRegistries: required: {WHY}");
    };
    if list.is_empty() {
        bail!("defaults.allowedImageRegistries: not empty: {WHY}");
    }
    Ok(())
}

/// Read, parse and validate the file at `path`.
///
/// # Errors
///
/// The file cannot be read, or [`ApiConfig::parse`] or [`ApiConfig::validate`] refuses it.
pub fn load(path: &Path) -> Result<Settings> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("reading the configuration file {}", path.display()))?;
    ApiConfig::parse(&text)
        .and_then(ApiConfig::validate)
        .with_context(|| format!("the configuration file {}", path.display()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    const EXAMPLE: &str = include_str!("../config.example.yaml");

    fn example() -> serde_yaml::Value {
        serde_yaml::from_str(EXAMPLE).unwrap()
    }

    fn refused(value: &serde_yaml::Value) -> String {
        let text = serde_yaml::to_string(value).unwrap();
        format!(
            "{:#}",
            ApiConfig::parse(&text)
                .and_then(ApiConfig::validate)
                .unwrap_err()
        )
    }

    fn with_github_app(section: &str) -> serde_yaml::Value {
        let mut v = example();
        v["githubApp"] = serde_yaml::from_str(section).unwrap();
        v
    }

    const GITHUB_APP: &str = "
publicUrl: https://platform.example
stateKeyFile: /etc/aap-api-github-app/state-key
openbao:
  addr: https://openbao.example
  kubernetes:
    role: aap-github-app
";

    #[test]
    fn dpop_is_off_unless_the_file_asks_and_a_bad_block_is_refused() {
        let text = serde_yaml::to_string(&example()).unwrap();
        let none = ApiConfig::parse(&text)
            .and_then(ApiConfig::validate)
            .unwrap();
        assert!(none.dpop.is_none(), "the example configures no DPoP");

        let with = |block: &str| {
            let mut v = example();
            v["auth"] = serde_yaml::from_str(block).unwrap();
            v
        };
        let text = serde_yaml::to_string(&with("dpop: {publicOrigins: [https://a.example]}"));
        let on = ApiConfig::parse(&text.unwrap())
            .and_then(ApiConfig::validate)
            .unwrap();
        let dpop = on.dpop.unwrap();
        assert_eq!((dpop.max_age_seconds, dpop.future_skew_seconds), (60, 5));

        for (block, word) in [
            ("dpop: {publicOrigins: []}", "public origin"),
            ("dpop: {publicOrigins: [https://a.example/v1]}", "origin"),
            (
                "dpop: {publicOrigins: [https://a.example], maxAgeSeconds: 0}",
                "maxAgeSeconds",
            ),
            ("dpop: {}", "publicOrigins"),
            (
                "dpop: {publicOrigins: [https://a.example], nonce: true}",
                "nonce",
            ),
            ("dpops: {}", "dpops"),
        ] {
            let why = refused(&with(block));
            assert!(why.contains(word), "{block}: {why}");
        }
    }

    #[test]
    fn the_github_app_section_is_optional_and_its_defaults_are_the_clusters() {
        let text = serde_yaml::to_string(&example()).unwrap();
        let none = ApiConfig::parse(&text)
            .and_then(ApiConfig::validate)
            .unwrap();
        assert!(none.github_app.is_none());

        let text = serde_yaml::to_string(&with_github_app(GITHUB_APP)).unwrap();
        let s = ApiConfig::parse(&text)
            .and_then(ApiConfig::validate)
            .unwrap();
        let g = s.github_app.unwrap();
        assert_eq!(g.public_url.as_str(), "https://platform.example/");
        assert_eq!(
            g.namespace, s.defaults.namespace,
            "the registry lives where the API does"
        );
        assert_eq!(g.openbao.mount, "secret");
        assert!(matches!(
            g.openbao.auth,
            aap_github_app_store::OpenBaoAuth::Kubernetes { ref role, ref mount, ref jwt_path }
                if role == "aap-github-app" && mount == "kubernetes"
                    && jwt_path.ends_with("serviceaccount/token")
        ));
    }

    #[test]
    fn the_hooks_url_is_an_origin_and_optional() {
        let with = |extra: &str| {
            let text =
                serde_yaml::to_string(&with_github_app(&format!("{GITHUB_APP}{extra}"))).unwrap();
            ApiConfig::parse(&text).and_then(ApiConfig::validate)
        };
        let none = with("").unwrap().github_app.unwrap();
        assert!(none.hooks_url.is_none());
        let set = with("hooksUrl: https://hooks.example\n")
            .unwrap()
            .github_app
            .unwrap();
        assert_eq!(set.hooks_url.unwrap().as_str(), "https://hooks.example/");
        let err = with("hooksUrl: https://hooks.example/github\n").unwrap_err();
        assert!(format!("{err:#}").contains("githubApp.hooksUrl"), "{err:#}");
    }

    #[test]
    fn a_github_app_section_that_cannot_work_is_refused_naming_the_key() {
        let cases = [
            (
                GITHUB_APP.replace("https://platform.example", "https://platform.example/x"),
                "githubApp.publicUrl",
            ),
            (
                GITHUB_APP.replace("/etc/aap-api-github-app/state-key", "state-key"),
                "githubApp.stateKeyFile",
            ),
            (
                GITHUB_APP.replace(
                    "    role: aap-github-app\n",
                    "    role: aap-github-app\n  tokenFile: /t\n",
                ),
                "exactly one",
            ),
            (
                GITHUB_APP.replace("  kubernetes:\n    role: aap-github-app\n", ""),
                "exactly one",
            ),
            (
                GITHUB_APP.replace("https://openbao.example", "ftp://openbao.example"),
                "githubApp.openbao.addr",
            ),
            (format!("{GITHUB_APP}stateKeyFil: /x\n"), "stateKeyFil"),
        ];
        for (section, needle) in cases {
            let message = refused(&with_github_app(&section));
            assert!(message.contains(needle), "{needle}: {message}");
        }
    }

    #[test]
    fn two_listeners_on_one_port_are_refused_naming_both_keys() {
        let base: serde_yaml::Value = serde_yaml::from_str(EXAMPLE).unwrap();
        for (a, b) in [
            ("listen", "healthListen"),
            ("listen", "metricsListen"),
            ("healthListen", "metricsListen"),
        ] {
            let mut v = base.clone();
            v[a] = "0.0.0.0:9090".into();
            v[b] = "127.0.0.1:9090".into();
            let message = refused(&v);
            assert!(message.contains(a) && message.contains(b), "{message}");
            assert!(message.contains("9090"), "{message}");
        }
        // The default of /metrics is a loopback address, and it clashes with a health port set to 9090 all the same.
        let mut v = base;
        v.as_mapping_mut().unwrap().remove("metricsListen");
        v["healthListen"] = "0.0.0.0:9090".into();
        assert!(refused(&v).contains("metricsListen"));
    }

    #[test]
    fn the_example_is_a_configuration_the_api_can_work_with() {
        let settings = ApiConfig::parse(EXAMPLE).unwrap().validate().unwrap();
        assert_eq!(settings.listen, "0.0.0.0:8080".parse().unwrap());
        assert_eq!(settings.health_listen, "0.0.0.0:8081".parse().unwrap());
        assert_eq!(settings.metrics_listen, "127.0.0.1:9090".parse().unwrap());
        assert_eq!(settings.defaults.namespace, "another-agentic-system");
        assert_eq!(
            settings.cors.as_slice(),
            ["https://agents.example.com", "tauri://localhost"]
        );
        assert_eq!(settings.oidc.audiences, ["another-agentic"]);
        assert_eq!(settings.oidc.roles_claim, "agentic_roles");
    }

    #[test]
    fn the_example_has_no_secret_in_it() {
        // The words a secret would be written under; a reference (`secretRef`, a Secret's name and key) is not one.
        let text = EXAMPLE.to_ascii_lowercase();
        for word in [
            "password",
            "clientsecret",
            "client_secret",
            "apikey:",
            "privatekey",
            "bearer ey",
        ] {
            assert!(!text.contains(word), "{word}");
        }
    }

    #[test]
    fn the_listen_addresses_have_defaults_and_the_rest_is_required() {
        let mut v = example();
        let map = v.as_mapping_mut().unwrap();
        map.remove("listen");
        map.remove("healthListen");
        map.remove("metricsListen");
        map.remove("cors");
        let settings = ApiConfig::parse(&serde_yaml::to_string(&v).unwrap())
            .unwrap()
            .validate()
            .unwrap();
        assert_eq!(settings.listen.port(), 8080);
        assert_eq!(settings.health_listen.port(), 8081);
        assert_eq!(settings.metrics_listen.port(), 9090);
        assert!(settings.cors.is_empty(), "no cors block is no CORS");

        for required in ["oidc", "defaults"] {
            let mut v = example();
            v.as_mapping_mut().unwrap().remove(required);
            assert!(
                ApiConfig::parse(&serde_yaml::to_string(&v).unwrap()).is_err(),
                "{required}"
            );
        }
    }

    #[test]
    fn the_log_and_the_traces_are_the_files() {
        // ANR-970: no RUST_LOG, no OTEL_* variables. The filter is `log.filter`, the traces are `telemetry.otlp`, and the
        // file says `version: 1` (absent, it is 1).
        let settings = ApiConfig::parse(EXAMPLE).unwrap().validate().unwrap();
        assert_eq!(settings.log_filter, "info", "the example's default");
        assert_eq!(settings.log_format, LogFormat::Json, "json when absent");
        let mut v = example();
        v["log"] = serde_yaml::from_str("{ format: text }").unwrap();
        let text = ApiConfig::parse(&serde_yaml::to_string(&v).unwrap())
            .unwrap()
            .validate()
            .unwrap();
        assert_eq!(text.log_format, LogFormat::Text);
        let mut v = example();
        v["log"] = serde_yaml::from_str("{ format: yaml }").unwrap();
        assert!(refused(&v).contains("format"), "{}", refused(&v));
        assert!(settings.telemetry.is_none(), "no traces in the example");

        let mut v = example();
        v["log"] =
            serde_yaml::from_str("{ filter: 'info,kube=warn,aap_controller=debug' }").unwrap();
        v["telemetry"] = serde_yaml::from_str(
            "{ otlp: { endpoint: 'https://collector.invalid:4318/v1/traces', sampler: traceidratio, samplerRatio: 0.25 } }",
        )
        .unwrap();
        let settings = ApiConfig::parse(&serde_yaml::to_string(&v).unwrap())
            .unwrap()
            .validate()
            .unwrap();
        assert!(settings.log_filter.contains("aap_controller=debug"));
        assert!(settings.telemetry.is_some(), "the section is read");

        // A filter that is not one, and a version this file is not, are named.
        let mut v = example();
        v["log"] = serde_yaml::from_str("{ filter: 'not a [filter' }").unwrap();
        assert!(refused(&v).contains("log.filter"), "{}", refused(&v));
        let mut v = example();
        v["version"] = 2.into();
        assert!(refused(&v).contains("version"), "{}", refused(&v));

        // An unknown key inside the section is refused, at the top and nested (ANR-970's acceptance).
        let mut v = example();
        v["telemetry"] = serde_yaml::from_str("{ otlp: { typo: x } }").unwrap();
        assert!(refused(&v).contains("typo"), "{}", refused(&v));
        let mut v = example();
        v["telemetry"] = serde_yaml::from_str("{ otpl: {} }").unwrap();
        assert!(refused(&v).contains("otpl"), "{}", refused(&v));

        // A header is a reference, never a value: a plain string is refused and the text never repeats it.
        let mut v = example();
        v["telemetry"] = serde_yaml::from_str(
            "{ otlp: { endpoint: 'https://collector.invalid:4318/v1/traces', headers: { authorization: HUNTER2-TOKEN } } }",
        )
        .unwrap();
        let message = refused(&v);
        assert!(message.contains("a reference"), "{message}");
        assert!(!message.contains("HUNTER2"), "{message}");
    }

    #[test]
    fn a_key_the_file_does_not_have_stops_the_api() {
        for path in [
            &[][..],
            &["oidc"],
            &["cors"],
            &["defaults"],
            &["defaults", "coder"],
        ] {
            let mut v = example();
            let mut at = &mut v;
            for key in path {
                at = at.get_mut(*key).unwrap();
            }
            at.as_mapping_mut()
                .unwrap()
                .insert("typo".into(), "x".into());
            let error = refused(&v);
            assert!(error.contains("typo"), "{path:?}: {error}");
        }
    }

    /// Every mapping of the example below `defaults` that is a type of the API, with the path to it.
    fn typed_mappings(value: &serde_yaml::Value, path: &str, out: &mut Vec<String>) {
        // Maps whose keys are the data (label names, resource names): a new key is not a typo.
        const FREE: [&str; 2] = ["matchLabels", "requests"];
        match value {
            serde_yaml::Value::Mapping(map) => {
                out.push(path.to_owned());
                for (key, child) in map {
                    let key = key.as_str().unwrap();
                    if FREE.contains(&key) {
                        continue;
                    }
                    typed_mappings(child, &format!("{path}.{key}"), out);
                }
            }
            serde_yaml::Value::Sequence(items) => {
                for (i, child) in items.iter().enumerate() {
                    typed_mappings(child, &format!("{path}[{i}]"), out);
                }
            }
            _ => {}
        }
    }

    /// The value at `path` (`defaults.allowFrom[0].namespaceSelector`) of `value`.
    fn at<'a>(value: &'a mut serde_yaml::Value, path: &str) -> &'a mut serde_yaml::Value {
        let mut at = value;
        for step in path.split('.') {
            let (key, index) = match step.split_once('[') {
                Some((key, rest)) => (
                    key,
                    Some(rest.trim_end_matches(']').parse::<usize>().unwrap()),
                ),
                None => (step, None),
            };
            at = at.get_mut(key).unwrap();
            if let Some(i) = index {
                at = at.get_mut(i).unwrap();
            }
        }
        at
    }

    #[test]
    fn an_unknown_key_is_refused_at_every_level_of_defaults_and_names_its_path() {
        // The types below `defaults` are the CRDs' (`aap-api`, `k8s-openapi`), which must not deny unknown fields: the
        // file is checked against what they write back.
        let mut paths = Vec::new();
        typed_mappings(&example()["defaults"], "defaults", &mut paths);
        for expected in [
            "defaults",
            "defaults.store",
            "defaults.store.cnpg",
            "defaults.store.cnpg.storage",
            "defaults.a2aBearer",
            "defaults.allowFrom[0]",
            "defaults.allowFrom[0].namespaceSelector",
            "defaults.security",
            "defaults.coder",
            "defaults.coder.gitAuthor",
            "defaults.coder.githubMcp",
            "defaults.coder.workVolume",
            "defaults.coder.workVolume.source",
            "defaults.coder.workVolume.source.persistent",
            "defaults.coder.resources",
            "defaults.folder",
            "defaults.folder.resources",
        ] {
            assert!(
                paths.iter().any(|p| p == expected),
                "the example has no {expected} to try: {paths:?}"
            );
        }
        for path in &paths {
            let mut v = example();
            at(&mut v, path)
                .as_mapping_mut()
                .unwrap()
                .insert("typo".into(), "x".into());
            let error = refused(&v);
            // The types that deny unknown fields say it in serde's words (`defaults.coder: unknown field`), the others
            // in ours (`defaults.security.typo`): either names the key and where it is.
            assert!(
                error.contains("typo") && error.contains(path.as_str()),
                "{path}: an unknown key is not refused with its path: {error}"
            );
        }
    }

    #[test]
    fn a_misspelt_peer_of_allow_from_is_refused_and_not_a_broader_policy() {
        // `podSelectr` for `podSelector` would leave a peer that selects every pod of the namespace.
        let mut v = example();
        let peer = at(&mut v, "defaults.allowFrom[0]")
            .as_mapping_mut()
            .unwrap();
        peer.insert(
            "podSelectr".into(),
            serde_yaml::from_str("{ matchLabels: { app: web } }").unwrap(),
        );
        assert!(
            refused(&v).contains("defaults.allowFrom[0].podSelectr"),
            "{}",
            refused(&v)
        );
    }

    #[test]
    fn every_member_the_types_have_may_be_said_and_none_is_taken_for_a_typo() {
        // The check compares the file with what the types write back, so a member they write as nothing (a `None`) or
        // under another shape must not be refused: every optional member of `defaults`, said.
        let full = "
oidc: { issuer: 'https://keycloak.example.com/realms/r', audiences: [a], rolesClaim: roles, jwksUrl: 'https://keycloak.example.com/jwks' }
defaults:
  namespace: ns
  offerLabel: example.com/offer
  store: { cnpg: { instances: 2, storage: { size: 5Gi, storageClass: fast } } }
  a2aBearer: { name: a2a, key: TOKEN }
  allowFrom:
    - namespaceSelector: { matchLabels: { team: a }, matchExpressions: [ { key: env, operator: In, values: [prod] } ] }
      podSelector: { matchLabels: { app: orchestrator } }
    - ipBlock: { cidr: 10.0.0.0/8, except: [10.1.0.0/16] }
  security: { runAsUser: 1, runAsGroup: 2, fsGroup: 3, fsGroupChangePolicy: OnRootMismatch }
  coder:
    gitAuthor: { name: bot, email: bot@example.com }
    allowedRepoHosts: [github.com]
    githubApiUrl: https://api.github.com
    githubMcp: { sidecar: false, port: 9000, host: github.example.com }
    workVolume: { name: work, scope: agent, mountPath: /work, source: { persistent: { size: 1Gi, storageClass: fast, perReplica: false } } }
    resources: { requests: { cpu: 1 }, limits: { cpu: 2, memory: 1Gi }, claims: [ { name: gpu } ] }
  folder:
    resources: { limits: { memory: 1Gi } }
  allowedImageRegistries: [ghcr.io, 'registry.example.com:5000']
";
        let settings = ApiConfig::parse(full).unwrap().validate().unwrap();
        assert_eq!(settings.defaults.allow_from.len(), 2);
        // An explicit null is absence.
        let mut v = example();
        v["defaults"]["security"]
            .as_mapping_mut()
            .unwrap()
            .insert("fsGroupChangePolicy".into(), serde_yaml::Value::Null);
        ApiConfig::parse(&serde_yaml::to_string(&v).unwrap()).unwrap();
    }

    #[test]
    fn what_the_authenticator_cannot_work_with_is_refused() {
        let mut v = example();
        v["oidc"]["audiences"] = serde_yaml::from_str("[]").unwrap();
        assert!(refused(&v).contains("audience"), "{}", refused(&v));

        let mut v = example();
        v["oidc"]["audiences"] = serde_yaml::from_str("['']").unwrap();
        assert!(refused(&v).contains("audience"));

        let mut v = example();
        v["oidc"]["issuer"] = "keycloak.example.com".into();
        assert!(refused(&v).contains("issuer"));

        let mut v = example();
        v["oidc"]["rolesClaim"] = " ".into();
        assert!(refused(&v).contains("roles claim"));

        let mut v = example();
        v["oidc"].as_mapping_mut().unwrap().remove("rolesClaim");
        assert!(
            refused(&v).contains("rolesClaim"),
            "there is no default for the roles claim"
        );
    }

    #[test]
    fn a_wildcard_origin_is_refused_with_the_setting_it_is_in() {
        for origin in [
            "*",
            "https://*.example.com",
            "null",
            "https://agents.example.com/",
        ] {
            let mut v = example();
            v["cors"]["allowedOrigins"] = serde_yaml::from_str(&format!("['{origin}']")).unwrap();
            let error = refused(&v);
            assert!(error.contains("cors"), "{origin}: {error}");
        }
    }

    #[test]
    fn an_origin_with_the_default_port_is_refused_and_says_to_drop_it() {
        // A browser never sends it, so the entry would match nothing and the page would fail with no word in the log.
        for origin in ["https://agents.example.com:443", "http://localhost:80"] {
            let mut v = example();
            v["cors"]["allowedOrigins"] = serde_yaml::from_str(&format!("['{origin}']")).unwrap();
            let error = refused(&v);
            assert!(
                error.contains("cors") && error.contains("default port") && error.contains("drop"),
                "{origin}: {error}"
            );
        }
    }

    #[test]
    fn defaults_that_the_operator_would_refuse_are_refused_at_load() {
        let mut v = example();
        v["defaults"]["a2aBearer"]["key"] = "".into();
        let error = refused(&v);
        assert!(error.contains("defaults"), "{error}");
        let mut v = example();
        v["defaults"]["namespace"] = "Not A Namespace".into();
        assert!(refused(&v).contains("namespace"));
    }

    #[test]
    fn the_registries_an_agent_may_pin_its_image_from_are_required_and_not_empty() {
        // An agent form with `agents.write` can name its own image, and that pod is handed the model endpoint's API key and
        // the A2A bearer: the deployment names the registries, and the API does not start with any registry allowed.
        let mut v = example();
        v["defaults"]
            .as_mapping_mut()
            .unwrap()
            .remove("allowedImageRegistries");
        let error = refused(&v);
        assert!(error.contains("defaults.allowedImageRegistries"), "{error}");
        assert!(error.contains("required"), "{error}");

        for (bad, why) in [
            ("[]", "not empty"),
            ("null", "required"),
            // An entry is a host, which is `Defaults::check`'s rule: it bounds no repository, so a path is no entry.
            ("['']", "registry host"),
            ("['ghcr.io/vymalo']", "no scheme and no path"),
            (
                "['ghcr.io', 'registry.example.com/team']",
                "registry.example.com/team",
            ),
            ("['https://ghcr.io']", "no scheme and no path"),
            ("['ghcr io']", "registry host"),
        ] {
            let mut v = example();
            v["defaults"]["allowedImageRegistries"] = serde_yaml::from_str(bad).unwrap();
            let error = refused(&v);
            assert!(
                error.contains("allowedImageRegistries") && error.contains(why),
                "{bad}: {error}"
            );
        }

        // Hosts, with a port when the registry has one, and upper case is the same host.
        let mut v = example();
        v["defaults"]["allowedImageRegistries"] =
            serde_yaml::from_str("[ghcr.io, 'Registry.Example.com:5000']").unwrap();
        ApiConfig::parse(&serde_yaml::to_string(&v).unwrap())
            .unwrap()
            .validate()
            .unwrap();
    }

    #[test]
    fn an_address_that_is_not_an_address_is_refused() {
        let mut v = example();
        v["listen"] = "everywhere".into();
        assert!(
            refused(&v).contains("listen") || refused(&v).contains("invalid"),
            "{}",
            refused(&v)
        );
    }

    #[test]
    fn a_file_that_is_not_there_says_which() {
        let error = format!(
            "{:#}",
            load(Path::new("/nonexistent/api.yaml")).unwrap_err()
        );
        assert!(error.contains("/nonexistent/api.yaml"), "{error}");
    }

    /// The example with the workload listener on.
    fn with_workload() -> serde_yaml::Value {
        let mut v = example();
        let text = r#"
workloadListener:
  listen: 0.0.0.0:8443
  certFile: /etc/aap-api-workload/tls/tls.crt
  keyFile: /etc/aap-api-workload/tls/tls.key
  clientCaFile: /etc/aap-api-workload/ca/ca.crt
workloadClients:
  - spiffeId: spiffe://another/ns/another-agents/sa/orchestrator
    permissions: [platform:agents.own]
"#;
        let extra: serde_yaml::Value = serde_yaml::from_str(text).unwrap();
        for (k, val) in extra.as_mapping().unwrap() {
            v.as_mapping_mut().unwrap().insert(k.clone(), val.clone());
        }
        v
    }

    #[test]
    fn the_workload_listener_is_off_unless_the_file_says_so_and_then_it_is_read() {
        let off = ApiConfig::parse(EXAMPLE).unwrap().validate().unwrap();
        assert!(off.workload.is_none(), "no block, no listener");

        let on = ApiConfig::parse(&serde_yaml::to_string(&with_workload()).unwrap())
            .unwrap()
            .validate()
            .unwrap();
        let w = on.workload.unwrap();
        assert_eq!(w.listener.listen.port(), 8443);
        assert_eq!(w.clients.table().unwrap().len(), 1);
    }

    /// ANR-1374: the lifetime warning is a setting of the listener, off when absent, carried into what the authenticator reads, and
    /// refused outside 1..=31536000 (a maximum of 0 would warn about every certificate, so it is a mistake, not "off").
    #[test]
    fn the_lifetime_warning_is_the_listeners_and_off_unless_named() {
        let off = ApiConfig::parse(&serde_yaml::to_string(&with_workload()).unwrap())
            .unwrap()
            .validate()
            .unwrap()
            .workload
            .unwrap();
        assert!(off.clients.max_leaf_lifetime_secs.is_none(), "absent: off");

        for (secs, ok) in [
            (1_i64, true),
            (86_400, true),
            (31_536_000, true),
            (0, false),
            (-1, false),
            (31_536_001, false),
        ] {
            let mut v = with_workload();
            v["workloadListener"]["maxLeafLifetimeSecs"] = secs.into();
            let parsed =
                ApiConfig::parse(&serde_yaml::to_string(&v).unwrap()).and_then(ApiConfig::validate);
            assert_eq!(parsed.is_ok(), ok, "{secs}");
            if ok {
                let w = parsed.unwrap().workload.unwrap();
                assert_eq!(w.clients.max_leaf_lifetime_secs, Some(secs));
            } else {
                let error = format!("{:#}", parsed.unwrap_err());
                assert!(error.contains("maxLeafLifetimeSecs"), "{error}");
            }
        }

        // A null is absent, as it is everywhere in this file.
        let mut v = with_workload();
        v["workloadListener"]["maxLeafLifetimeSecs"] = serde_yaml::Value::Null;
        let w = ApiConfig::parse(&serde_yaml::to_string(&v).unwrap())
            .unwrap()
            .validate()
            .unwrap()
            .workload
            .unwrap();
        assert!(w.clients.max_leaf_lifetime_secs.is_none(), "null: off");
    }

    #[test]
    fn the_revocation_list_is_the_listeners_and_needs_a_source() {
        let off = ApiConfig::parse(&serde_yaml::to_string(&with_workload()).unwrap())
            .unwrap()
            .validate()
            .unwrap()
            .workload
            .unwrap();
        assert!(off.crl.is_none(), "absent: no revocation check");

        // The two bounds without a URL are a setting that would do nothing.
        for key in ["crlRefreshSecs", "crlMaxAgeSecs"] {
            let mut v = with_workload();
            v["workloadListener"][key] = 600.into();
            let error = format!(
                "{:#}",
                ApiConfig::parse(&serde_yaml::to_string(&v).unwrap())
                    .and_then(ApiConfig::validate)
                    .unwrap_err()
            );
            assert!(error.contains("crlUrl"), "{key}: {error}");
        }

        // A URL, and the defaults: ten minutes of refresh, two hours of age.
        let mut v = with_workload();
        v["workloadListener"]["crlUrl"] = "https://openbao.example.com/v1/pki/crl".into();
        let w = ApiConfig::parse(&serde_yaml::to_string(&v).unwrap())
            .unwrap()
            .validate()
            .unwrap()
            .workload
            .unwrap();
        let crl = w.crl.unwrap();
        assert_eq!(crl.url, "https://openbao.example.com/v1/pki/crl");
        assert_eq!(crl.refresh, Duration::from_secs(600));
        assert_eq!(crl.max_age, Duration::from_secs(7200));

        // Explicit values, both schemes; plain http is accepted for a cluster-internal Service name.
        let mut v = with_workload();
        v["workloadListener"]["crlUrl"] = "http://openbao.openbao.svc:8200/v1/pki/crl".into();
        v["workloadListener"]["crlRefreshSecs"] = 60.into();
        v["workloadListener"]["crlMaxAgeSecs"] = 120.into();
        let w = ApiConfig::parse(&serde_yaml::to_string(&v).unwrap())
            .unwrap()
            .validate()
            .unwrap()
            .workload
            .unwrap();
        assert_eq!(w.crl.unwrap().max_age, Duration::from_secs(120));

        // Refusals.
        for (key, value, why) in [
            (
                "crlUrl",
                serde_yaml::Value::from("ftp://openbao/crl"),
                "crlUrl",
            ),
            (
                "crlUrl",
                serde_yaml::Value::from("https://openbao/crl x"),
                "crlUrl",
            ),
            (
                "crlUrl",
                serde_yaml::Value::from("http://openbao:8200/crl"),
                "plain http",
            ),
            (
                "crlRefreshSecs",
                serde_yaml::Value::from(0),
                "crlRefreshSecs",
            ),
            (
                "crlRefreshSecs",
                serde_yaml::Value::from(86_401),
                "crlRefreshSecs",
            ),
            (
                "crlMaxAgeSecs",
                serde_yaml::Value::from(59),
                "crlMaxAgeSecs",
            ),
            (
                "crlMaxAgeSecs",
                serde_yaml::Value::from(86_401),
                "crlMaxAgeSecs",
            ),
        ] {
            let mut v = with_workload();
            v["workloadListener"]["crlUrl"] = "https://openbao.example.com/crl".into();
            v["workloadListener"][key] = value;
            let error = format!(
                "{:#}",
                ApiConfig::parse(&serde_yaml::to_string(&v).unwrap())
                    .and_then(ApiConfig::validate)
                    .unwrap_err()
            );
            assert!(error.contains(why), "{key}: {error}");
        }

        // A refresh too close to the bound: at least two attempts must fit.
        let mut v = with_workload();
        v["workloadListener"]["crlUrl"] = "https://openbao.example.com/crl".into();
        v["workloadListener"]["crlRefreshSecs"] = 100.into();
        v["workloadListener"]["crlMaxAgeSecs"] = 150.into();
        let error = format!(
            "{:#}",
            ApiConfig::parse(&serde_yaml::to_string(&v).unwrap())
                .and_then(ApiConfig::validate)
                .unwrap_err()
        );
        assert!(error.contains("two attempts"), "{error}");
    }

    #[test]
    fn a_workload_setting_that_is_wrong_stops_the_api_naming_it() {
        type Case = (&'static str, fn(&mut serde_yaml::Value), &'static str);
        let cases: [Case; 12] = [
            (
                "a handshake deadline of zero",
                |v| {
                    v["workloadListener"]["handshakeTimeoutSecs"] = 0.into();
                },
                "handshakeTimeoutSecs",
            ),
            (
                "no handshakes per address",
                |v| {
                    v["workloadListener"]["maxHandshakesPerIp"] = 0.into();
                },
                "maxHandshakesPerIp",
            ),
            (
                "a connection cap that is absurd",
                |v| {
                    v["workloadListener"]["maxConnections"] = 1_000_000.into();
                },
                "maxConnections",
            ),
            (
                "a permission a workload may not carry",
                |v| {
                    v["workloadClients"][0]["permissions"] =
                        serde_yaml::from_str("[platform:agents.read]").unwrap();
                },
                "platform:agents.own",
            ),
            (
                "the same identity twice",
                |v| {
                    let first = v["workloadClients"][0].clone();
                    v["workloadClients"].as_sequence_mut().unwrap().push(first);
                },
                "named twice",
            ),
            (
                "an identity that is not a SPIFFE id",
                |v| {
                    v["workloadClients"][0]["spiffeId"] = "orchestrator".into();
                },
                "not a SPIFFE id",
            ),
            (
                "clients and no listener",
                |v| {
                    v.as_mapping_mut().unwrap().remove("workloadListener");
                },
                "no workloadListener",
            ),
            (
                "a listener and no clients",
                |v| {
                    v["workloadClients"] = serde_yaml::from_str("[]").unwrap();
                },
                "accepts no workload",
            ),
            (
                "a relative path",
                |v| {
                    v["workloadListener"]["keyFile"] = "tls.key".into();
                },
                "workloadListener.keyFile",
            ),
            (
                "the listener on the API's port",
                |v| {
                    v["workloadListener"]["listen"] = "0.0.0.0:8080".into();
                },
                "workloadListener.listen",
            ),
            (
                "a key it does not have",
                |v| {
                    v["workloadListener"]["typo"] = "x".into();
                },
                "typo",
            ),
            (
                "a clientAuth, which was removed (a client certificate is always required)",
                |v| {
                    v["workloadListener"]["clientAuth"] = "required".into();
                },
                "clientAuth",
            ),
        ];
        for (what, change, expected) in cases {
            let mut v = with_workload();
            change(&mut v);
            let message = refused(&v);
            assert!(message.contains(expected), "{what}: {message}");
        }
    }

    #[test]
    fn a_file_that_still_says_client_auth_is_refused_as_an_unknown_key_whatever_its_value() {
        // `clientAuth` was removed (the owner's decision of 2026-11-27: a client certificate is always required): no shim.
        for value in ["required", "optional"] {
            let mut v = with_workload();
            v["workloadListener"]["clientAuth"] = value.into();
            let message = refused(&v);
            assert!(
                message.contains("clientAuth") && message.contains("unknown field"),
                "{value}: {message}"
            );
        }
    }

    #[test]
    fn the_catalogue_defaults_from_the_addresses_the_process_listens_on() {
        let settings = ApiConfig::parse(include_str!("../config.example.yaml"))
            .unwrap()
            .validate()
            .unwrap();
        assert_eq!(
            settings.catalog.url(),
            "http://localhost:8080/.well-known/api-catalog"
        );
        let document: serde_json::Value = serde_json::from_slice(settings.catalog.body()).unwrap();
        assert_eq!(document["linkset"][1]["anchor"], "http://localhost:8080/v1");
        assert_eq!(
            document["linkset"][1]["status"][0]["href"],
            "http://localhost:8081/readyz"
        );
        assert_eq!(
            document["linkset"][1]["service-desc"][0]["href"],
            "http://localhost:8080/v1/openapi.json"
        );
    }

    #[test]
    fn the_default_status_link_uses_the_api_host_and_never_the_health_bind_address() {
        let example = include_str!("../config.example.yaml");
        let mut v: serde_yaml::Value = serde_yaml::from_str(example).unwrap();
        v["listen"] = "0.0.0.0:8080".into();
        v["healthListen"] = "10.1.2.3:8081".into();
        let settings = ApiConfig::parse(&serde_yaml::to_string(&v).unwrap())
            .unwrap()
            .validate()
            .unwrap();
        let document: serde_json::Value = serde_json::from_slice(settings.catalog.body()).unwrap();
        assert_eq!(
            document["linkset"][1]["status"][0]["href"],
            "http://localhost:8081/readyz"
        );
    }

    #[test]
    fn a_catalog_section_sets_the_origin_and_must_name_the_apis_with_it() {
        let example = include_str!("../config.example.yaml");
        let with = |block: &str| format!("{example}\n{block}");
        let only_a_base =
            ApiConfig::parse(&with("catalog:\n  baseUrl: https://api.example.test\n"))
                .unwrap()
                .validate()
                .unwrap_err();
        assert!(
            format!("{only_a_base:#}").contains("catalog.apis: name the APIs"),
            "{only_a_base:#}"
        );
        let ok = ApiConfig::parse(&with(
            "catalog:\n  baseUrl: https://api.example.test\n  apis:\n    - anchor: /v1\n      title: Platform\n      serviceDoc: [{href: /docs}]\n      status: [{href: \"https://health.example.test/readyz\"}]\n",
        ))
        .unwrap()
        .validate()
        .unwrap();
        assert_eq!(
            ok.catalog.url(),
            "https://api.example.test/.well-known/api-catalog"
        );
        let bad = ApiConfig::parse(&with(
            "catalog:\n  apis:\n    - anchor: /v1\n      title: Platform\n      serviceDoc: [{href: /docs}]\n      status: [{href: /admin/zzz}]\n",
        ))
        .unwrap()
        .validate()
        .unwrap_err();
        let text = format!("{bad:#}");
        assert!(
            text.contains("catalog.apis[0].status[0].href: names an internal path"),
            "{text}"
        );
        assert!(!text.contains("zzz"), "{text}");
        assert!(ApiConfig::parse(&with("catalog:\n  nope: 1\n")).is_err());
    }
}
