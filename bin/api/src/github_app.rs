//! The GitHub App manifest flow, composed (ADR 0131, decision 8): the one place that names the adapters.
//!
//! The key of an App goes to OpenBao and nowhere else (`aap-github-app-store`); the record of whose App it
//! is goes to ConfigMaps of the API's namespace. The routes are the person's listener's and sit behind the
//! same bearer authenticator as `/v1`; GitHub's redirect back (`/github-app/callback`) has no token, and
//! its signed `state` says whom it is for.

use aap_github_app::{AppRegistry, FlowConfig, GithubAppFlow, SecretWriter};
use aap_github_app_store::{ConfigMapAppRegistry, KubeConfigMaps, OpenBaoSecretWriter};
use aap_ports::Authenticator;
use anyhow::{Context, Result};
use axum::Router;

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
    let registry = ConfigMapAppRegistry::new(KubeConfigMaps::new(client, &settings.namespace));
    router_over(config, secrets, registry, auth)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use aap_github_app::{MemoryAppRegistry, MemorySecretWriter};
    use aap_ports::memory::MemoryAuthenticator;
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
}
