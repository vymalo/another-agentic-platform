//! The GitHub App manifest flow, composed (ADR 0131, decision 8): the one place that names the adapters.
//!
//! The key of an App goes to OpenBao and nowhere else (`aap-github-app-store`); the record of whose App it
//! is goes to ConfigMaps of the API's namespace. The routes are the person's listener's and sit behind the
//! same bearer authenticator as `/v1`; GitHub's redirect back (`/github-app/callback`) has no token, and
//! its signed `state` says whom it is for.

use std::sync::Arc;

use aap_api::permission;
use aap_github_app::{AppRegistry, FlowConfig, GithubAppFlow, SecretWriter};
use aap_github_app_store::{ConfigMapAppRegistry, KubeConfigMaps, OpenBaoSecretWriter};
use aap_platform_api::PeerCertificate;
use aap_ports::{Authenticator, ClientAuthenticator};
use anyhow::{Context, Result};
use axum::Router;
use axum::extract::{Extension, Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;

use crate::config::GithubAppSettings;

/// The routes over any two adapters: what the tests run and `build` calls.
pub fn router_over<S, R, A>(config: FlowConfig, secrets: S, registry: R, auth: A) -> Result<Router>
where
    S: SecretWriter + 'static,
    R: AppRegistry + 'static,
    A: Authenticator + 'static,
{
    let flow = GithubAppFlow::new(config, secrets, registry)
        .map_err(|e| anyhow::anyhow!("the GitHub App flow: {e}"))?;
    Ok(aap_github_app::router(flow, auth))
}

/// What the lookup route holds: the registry and the workload authenticator.
struct Lookup<R, W> {
    registry: R,
    auth: W,
}

/// `GET /github-apps/by-hook/{hook}` on the **workload listener** (ADR 0136): the App whose webhook address carries
/// `hook`, which is how the orchestrator finds an App, its owner and the path of its secrets from a delivery.
///
/// **Read only, and the orchestrator's alone.** It is judged by the peer's client certificate, never by a bearer token, and
/// it needs `platform:agents.own`, which only the orchestrator holds (a person's role never does). It answers the
/// registry's record: ids, a slug, the person, the scope and a path in the secret store. **No secret**: the registry holds
/// none, and this route has no other source. A hook that is not one is `404`, and so is an unknown one.
pub fn by_hook_router<R, W>(registry: R, auth: W) -> Router
where
    R: AppRegistry + 'static,
    W: ClientAuthenticator + 'static,
{
    Router::new()
        .route("/github-apps/by-hook/{hook}", get(by_hook::<R, W>))
        .with_state(Arc::new(Lookup { registry, auth }))
}

fn problem(status: StatusCode, what: &str) -> Response {
    let mut response = (
        status,
        [(header::CONTENT_TYPE, "application/problem+json")],
        serde_json::json!({"title": what, "status": status.as_u16()}).to_string(),
    )
        .into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// A hook is what the manifest flow mints: base64url, 128 bits. Anything else is not looked up.
fn is_hook(hook: &str) -> bool {
    !hook.is_empty()
        && hook.len() <= 64
        && hook
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

async fn by_hook<R, W>(
    State(lookup): State<Arc<Lookup<R, W>>>,
    peer: Option<Extension<PeerCertificate>>,
    Path(hook): Path<String>,
) -> Response
where
    R: AppRegistry + 'static,
    W: ClientAuthenticator + 'static,
{
    let certificate = peer.and_then(|Extension(peer)| peer.0);
    let principal = match lookup.auth.authenticate(certificate.as_ref()).await {
        Ok(principal) => principal,
        Err(aap_ports::ClientAuthError::Unavailable(_)) => {
            return problem(
                StatusCode::SERVICE_UNAVAILABLE,
                "the workload trust is unavailable",
            );
        }
        Err(_) => return problem(StatusCode::UNAUTHORIZED, "a client certificate is required"),
    };
    if !principal.holds(permission::AGENTS_OWN) {
        return problem(StatusCode::FORBIDDEN, "the workload may not read Apps");
    }
    if !is_hook(&hook) {
        return problem(StatusCode::NOT_FOUND, "no such App");
    }
    match lookup.registry.find_by_hook(&hook).await {
        Ok(Some(record)) => {
            let mut response = (
                StatusCode::OK,
                [(header::CONTENT_TYPE, "application/json")],
                serde_json::to_vec(&record).unwrap_or_default(),
            )
                .into_response();
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        }
        Ok(None) => problem(StatusCode::NOT_FOUND, "no such App"),
        Err(error) => {
            tracing::warn!(%error, "the App registry could not be read");
            problem(
                StatusCode::SERVICE_UNAVAILABLE,
                "the App registry is unavailable",
            )
        }
    }
}

/// The registry over the cluster's ConfigMaps of `namespace`: what the lookup route and the manifest flow share.
#[must_use]
pub fn registry_of(client: kube::Client, namespace: &str) -> ConfigMapAppRegistry<KubeConfigMaps> {
    ConfigMapAppRegistry::new(KubeConfigMaps::new(client, namespace))
}

/// The routes of `githubApp`, over the real adapters. The state key and the CA bundle are read here, so a
/// missing file stops the API at start.
///
/// # Errors
///
/// A file that cannot be read, a key shorter than 32 bytes, an OpenBao setting that is refused.
pub async fn build<A>(settings: &GithubAppSettings, client: kube::Client, auth: A) -> Result<Router>
where
    A: Authenticator + 'static,
{
    let key = tokio::fs::read(&settings.state_key_file)
        .await
        .with_context(|| {
            format!(
                "reading githubApp.stateKeyFile {}",
                settings.state_key_file.display()
            )
        })?;
    // A trailing newline is a Secret's, not the key's.
    let key = key.trim_ascii_end().to_vec();
    let mut config = FlowConfig::new(settings.public_url.clone(), key)
        .map_err(|e| anyhow::anyhow!("githubApp.stateKeyFile: {e}"))?;
    config.hook_base.clone_from(&settings.hooks_url);
    if let Some(url) = &settings.github_url {
        config.web_base = url.clone();
    }
    if let Some(url) = &settings.github_api_url {
        config.api_base = url.clone();
    }
    let mut openbao = settings.openbao.clone();
    if let Some(path) = &settings.openbao_ca_file {
        openbao.ca_pem = Some(
            tokio::fs::read(path)
                .await
                .with_context(|| format!("reading githubApp.openbao.caFile {}", path.display()))?,
        );
    }
    let secrets =
        OpenBaoSecretWriter::new(openbao).map_err(|e| anyhow::anyhow!("githubApp.openbao: {e}"))?;
    let registry = registry_of(client, &settings.namespace);
    router_over(config, secrets, registry, auth)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use aap_github_app::{AppRecord, AppScope, MemoryAppRegistry, MemorySecretWriter, SecretPath};
    use aap_ports::memory::MemoryAuthenticator;
    use aap_ports::{Certificate, ClientAuthError, Principal};
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt as _;
    use url::Url;

    use super::*;

    fn config() -> FlowConfig {
        FlowConfig::new(Url::parse("https://platform.example").unwrap(), vec![7; 32]).unwrap()
    }

    #[tokio::test]
    async fn the_routes_answer_a_person_with_a_token_and_nobody_without_one() {
        let auth = MemoryAuthenticator::new().with_token("t", "alice", ["user"]);
        let app = router_over(
            config(),
            MemorySecretWriter::new(),
            MemoryAppRegistry::new(),
            auth,
        )
        .unwrap();

        let post = |token: Option<&str>| {
            let mut r =
                Request::post("/github-app/manifest").header("content-type", "application/json");
            if let Some(t) = token {
                r = r.header("authorization", format!("Bearer {t}"));
            }
            r.body(Body::from(r#"{"scope":"person"}"#)).unwrap()
        };
        assert_eq!(
            app.clone().oneshot(post(None)).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            app.clone()
                .oneshot(post(Some("wrong")))
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            app.oneshot(post(Some("t"))).await.unwrap().status(),
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn a_state_key_under_32_bytes_stops_the_api_at_start() {
        let short = FlowConfig::new(Url::parse("https://platform.example").unwrap(), vec![7; 8]);
        assert!(short.is_err());
    }

    /// What the fake reads: the certificate is the text `name`, and a name maps to the permissions of a workload.
    struct Names;

    impl ClientAuthenticator for Names {
        async fn authenticate(
            &self,
            certificate: Option<&Certificate>,
        ) -> Result<Principal, ClientAuthError> {
            let Some(certificate) = certificate else {
                return Err(ClientAuthError::Missing);
            };
            match certificate.as_der() {
                b"orchestrator" => Ok(Principal::new(
                    "spiffe://x/orchestrator",
                    ["platform:agents.own", "platform:agents.read.owner"],
                )),
                b"staff" => Ok(Principal::new(
                    "spiffe://x/staff",
                    ["platform:agents.read.owner"],
                )),
                b"down" => Err(ClientAuthError::Unavailable("trust".into())),
                _ => Err(ClientAuthError::Missing),
            }
        }
    }

    async fn lookup_app() -> Router {
        let registry = MemoryAppRegistry::new();
        registry
            .record(AppRecord {
                person: "alice".to_owned(),
                scope: AppScope::Kombi("coder-1".to_owned()),
                hook: "k3Jx9aQ2mZ7vL0pRtYwUeA".to_owned(),
                app_id: 4242,
                slug: "another-alice-coder".to_owned(),
                owner_login: "alice-org".to_owned(),
                secret_path: SecretPath::webhook_of_app(4242),
            })
            .await
            .unwrap();
        by_hook_router(registry, Names)
    }

    async fn get(app: &Router, hook: &str, who: Option<&[u8]>) -> (StatusCode, String) {
        let mut request = Request::get(format!("/github-apps/by-hook/{hook}"))
            .body(Body::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(PeerCertificate(who.map(|w| Certificate::new(w.to_vec()))));
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        assert_eq!(response.headers().get("cache-control").unwrap(), "no-store");
        let body = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    #[tokio::test]
    async fn the_orchestrator_reads_the_record_of_an_app_by_its_hook() {
        let app = lookup_app().await;
        let (status, body) = get(&app, "k3Jx9aQ2mZ7vL0pRtYwUeA", Some(b"orchestrator")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["appId"], 4242);
        assert_eq!(v["person"], "alice");
        assert_eq!(v["slug"], "another-alice-coder");
        assert_eq!(
            v["scope"],
            serde_json::json!({"kind": "kombi", "kombi": "coder-1"})
        );
        assert_eq!(v["secretPath"], "github-apps/4242/webhook");
        assert_eq!(v["hook"], "k3Jx9aQ2mZ7vL0pRtYwUeA");
    }

    #[tokio::test]
    async fn no_certificate_a_workload_without_agents_own_and_a_trust_that_is_down_are_refused() {
        let app = lookup_app().await;
        let hook = "k3Jx9aQ2mZ7vL0pRtYwUeA";
        assert_eq!(get(&app, hook, None).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(
            get(&app, hook, Some(b"stranger")).await.0,
            StatusCode::UNAUTHORIZED
        );
        // The staff service reads agents by owner and holds no `platform:agents.own`: no App is read.
        let (status, body) = get(&app, hook, Some(b"staff")).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(!body.contains("4242"), "{body}");
        assert_eq!(
            get(&app, hook, Some(b"down")).await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[tokio::test]
    async fn an_unknown_hook_and_a_string_that_is_not_a_hook_are_404() {
        let app = lookup_app().await;
        for hook in ["nope", "..", "a%20b", &"x".repeat(65)] {
            assert_eq!(
                get(&app, hook, Some(b"orchestrator")).await.0,
                StatusCode::NOT_FOUND,
                "{hook}"
            );
        }
    }
}
