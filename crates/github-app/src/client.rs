//! The operator's side of `/github-app/resolve-for`: an [`aap_ports::GithubAppSource`] over HTTP.
//!
//! The question carries the operator's bearer, read from a file at each call (a projected token or a mounted Secret is
//! rotated), and the answer holds no secret. **Only a `200` with an App and a `404` are answers**: a refusal, a timeout, a
//! status or a body that is not an App is an error, so a platform that is down never reads as "no App".

use std::path::PathBuf;
use std::time::Duration;

use aap_ports::{GithubAppRef, GithubAppSource, GithubAppSourceError};
use futures::future::BoxFuture;
use url::Url;

/// The most bytes of an answer that are read.
const MAX_BODY: usize = 16 * 1024;

/// Why a source could not be built.
#[derive(Debug, thiserror::Error)]
#[error("the GitHub App directory client could not be built")]
pub struct ClientError;

/// The directory over HTTP.
pub struct HttpGithubAppSource {
    http: reqwest::Client,
    base: Url,
    token_file: PathBuf,
}

impl HttpGithubAppSource {
    /// A source that asks `base` (the Platform API's origin), with the bearer in `token_file`.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the HTTP client cannot be built.
    pub fn new(base: Url, token_file: PathBuf) -> Result<Self, ClientError> {
        // reqwest has no TLS provider of its own: the process default (the binaries install it).
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let http = reqwest::Client::builder()
            .user_agent(concat!("aap-github-app/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| ClientError)?;
        Ok(Self {
            http,
            base,
            token_file,
        })
    }

    async fn ask(
        &self,
        person: &str,
        kombi: &str,
    ) -> Result<Option<GithubAppRef>, GithubAppSourceError> {
        let unavailable = |why: &str| GithubAppSourceError::Unavailable(why.to_owned().into());
        let token = tokio::fs::read_to_string(&self.token_file)
            .await
            .map_err(|_| unavailable("the operator's token file cannot be read"))?;
        let token = token.trim();
        if token.is_empty() || token.chars().any(char::is_control) {
            return Err(unavailable("the operator's token file holds no token"));
        }
        let mut url = self.base.clone();
        url.set_path("/github-app/resolve-for");
        url.query_pairs_mut()
            .append_pair("person", person)
            .append_pair("kombi", kombi);
        let response = self
            .http
            .get(url)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| {
                tracing::warn!(error = %e.without_url(), "the GitHub App directory was not reached");
                unavailable("the platform cannot be reached")
            })?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(GithubAppSourceError::Unavailable(
                format!("the platform answered {}", status.as_u16()).into(),
            ));
        }
        let body = response
            .bytes()
            .await
            .map_err(|_| unavailable("the answer was cut"))?;
        if body.len() > MAX_BODY {
            return Err(GithubAppSourceError::Invalid(
                "the answer is too long".into(),
            ));
        }
        parse(&body).map(Some)
    }
}

/// `{"github": {"app": {"id": 1001, "owners": ["alice"], "privateKeySecretRef": {"name", "key"}}}}`.
fn parse(body: &[u8]) -> Result<GithubAppRef, GithubAppSourceError> {
    let invalid = |why: &str| GithubAppSourceError::Invalid(why.to_owned());
    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| invalid("the answer is not JSON"))?;
    let app = value
        .pointer("/github/app")
        .ok_or_else(|| invalid("no github.app"))?;
    let id = match app.get("id") {
        Some(serde_json::Value::Number(n)) if n.is_u64() => n.to_string(),
        _ => return Err(invalid("github.app.id is not a whole number")),
    };
    let owners: Vec<String> = app
        .get("owners")
        .and_then(serde_json::Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|o| o.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    if owners.is_empty() {
        return Err(invalid("github.app.owners is empty"));
    }
    let text = |pointer: &str| {
        app.pointer(pointer)
            .and_then(serde_json::Value::as_str)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
    };
    let (Some(secret_name), Some(secret_key)) = (
        text("/privateKeySecretRef/name"),
        text("/privateKeySecretRef/key"),
    ) else {
        return Err(invalid(
            "github.app.privateKeySecretRef is not a Secret key",
        ));
    };
    Ok(GithubAppRef {
        id,
        owners,
        secret_name,
        secret_key,
    })
}

impl GithubAppSource for HttpGithubAppSource {
    fn app_of<'a>(
        &'a self,
        person: &'a str,
        kombi: &'a str,
    ) -> BoxFuture<'a, Result<Option<GithubAppRef>, GithubAppSourceError>> {
        Box::pin(self.ask(person, kombi))
    }
}
