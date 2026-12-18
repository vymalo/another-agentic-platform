//! A write-only [`SecretWriter`] over OpenBao's KV v2.

use std::path::PathBuf;
use std::time::Duration;

use aap_github_app::{AppSecrets, SecretError, SecretPath, SecretWriter};
use serde_json::json;
use tokio::sync::Mutex;
use url::Url;

/// How the writer gets a token.
#[derive(Clone, Debug)]
pub enum OpenBaoAuth {
    /// A token in a file of the pod, read at each write (so a rotated one is picked up). For a
    /// deployment with an agent that renews it (OpenBao Agent, or a CSI driver).
    TokenFile(PathBuf),
    /// OpenBao's Kubernetes auth: the pod's ServiceAccount token logs in to `role`.
    Kubernetes {
        /// The role, bound to the API's namespace and ServiceAccount.
        role: String,
        /// The auth method's mount (`kubernetes` by default).
        mount: String,
        /// The ServiceAccount token file.
        jwt_path: PathBuf,
    },
}

/// What the writer needs to know about the OpenBao it writes to.
#[derive(Clone, Debug)]
pub struct OpenBaoConfig {
    /// The address, `https://openbao.example` or an in-cluster `http://...svc`.
    pub addr: Url,
    /// The KV v2 mount (`secret` by default).
    pub mount: String,
    /// The login.
    pub auth: OpenBaoAuth,
    /// An enterprise namespace (`X-Vault-Namespace`). Empty: none.
    pub namespace: Option<String>,
    /// A CA bundle, PEM, for an OpenBao with a private certificate.
    pub ca_pem: Option<Vec<u8>>,
}

/// Why a writer could not be built.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SettingsError {
    /// A mount or a role that cannot sit in a URL path.
    #[error("{0}")]
    Invalid(String),
    /// The HTTP client could not be built (a CA that is not PEM).
    #[error("the OpenBao client could not be built")]
    Client,
}

/// `[A-Za-z0-9_-]`, `/` allowed inside a mount (`team/kv`) but no `.` segment.
fn path_safe(what: &str, text: &str, slash: bool) -> Result<(), SettingsError> {
    let ok = !text.is_empty()
        && text.len() <= 128
        && text.split('/').all(|seg| {
            !seg.is_empty()
                && seg
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
        && (slash || !text.contains('/'));
    if ok {
        Ok(())
    } else {
        Err(SettingsError::Invalid(format!(
            "the OpenBao {what} is letters, digits, `-` and `_`"
        )))
    }
}

/// The writer. It holds the client token in memory and logs in again when OpenBao refuses it.
pub struct OpenBaoSecretWriter {
    http: reqwest::Client,
    config: OpenBaoConfig,
    token: Mutex<Option<String>>,
}

impl std::fmt::Debug for OpenBaoSecretWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenBaoSecretWriter")
            .field("addr", &self.config.addr.as_str())
            .field("mount", &self.config.mount)
            .finish_non_exhaustive()
    }
}

impl OpenBaoSecretWriter {
    /// A writer for `config`.
    ///
    /// # Errors
    ///
    /// [`SettingsError`].
    pub fn new(config: OpenBaoConfig) -> Result<Self, SettingsError> {
        path_safe("mount", &config.mount, true)?;
        if let OpenBaoAuth::Kubernetes { role, mount, .. } = &config.auth {
            path_safe("role", role, false)?;
            path_safe("auth mount", mount, true)?;
        }
        // reqwest has no TLS provider of its own: the process default (the binaries install it).
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let mut builder = reqwest::Client::builder()
            .user_agent(concat!("aap-github-app-store/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none());
        if let Some(pem) = &config.ca_pem {
            for cert in
                reqwest::Certificate::from_pem_bundle(pem).map_err(|_| SettingsError::Client)?
            {
                builder = builder.add_root_certificate(cert);
            }
        }
        Ok(Self {
            http: builder.build().map_err(|_| SettingsError::Client)?,
            config,
            token: Mutex::new(None),
        })
    }

    fn url(&self, path: &str) -> Url {
        let mut url = self.config.addr.clone();
        url.set_path(path);
        url
    }

    fn with_namespace(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.config.namespace {
            Some(ns) if !ns.is_empty() => request.header("X-Vault-Namespace", ns),
            _ => request,
        }
    }

    /// A client token: the file's, or a fresh login.
    async fn login(&self) -> Result<String, SecretError> {
        match &self.config.auth {
            OpenBaoAuth::TokenFile(path) => {
                let text = tokio::fs::read_to_string(path).await.map_err(|_| {
                    SecretError::Unavailable("the OpenBao token file cannot be read".into())
                })?;
                let token = text.trim().to_owned();
                if token.is_empty() {
                    return Err(SecretError::Unavailable(
                        "the OpenBao token file is empty".into(),
                    ));
                }
                Ok(token)
            }
            OpenBaoAuth::Kubernetes {
                role,
                mount,
                jwt_path,
            } => {
                let jwt = tokio::fs::read_to_string(jwt_path).await.map_err(|_| {
                    SecretError::Unavailable("the ServiceAccount token cannot be read".into())
                })?;
                let request = self
                    .http
                    .post(self.url(&format!("/v1/auth/{mount}/login")))
                    .body(json!({"role": role, "jwt": jwt.trim()}).to_string());
                let response = self
                    .with_namespace(request)
                    .send()
                    .await
                    .map_err(unreachable_error)?;
                let status = response.status();
                if status.is_client_error() {
                    return Err(SecretError::Refused(format!(
                        "OpenBao refused the login ({})",
                        status.as_u16()
                    )));
                }
                if !status.is_success() {
                    return Err(SecretError::Unavailable(format!(
                        "OpenBao answered {} to the login",
                        status.as_u16()
                    )));
                }
                let body = response
                    .bytes()
                    .await
                    .map_err(|_| SecretError::Unavailable("the login answer was cut".into()))?;
                let value: serde_json::Value = serde_json::from_slice(&body)
                    .map_err(|_| SecretError::Unavailable("the login answer is not JSON".into()))?;
                value
                    .pointer("/auth/client_token")
                    .and_then(serde_json::Value::as_str)
                    .filter(|t| !t.is_empty())
                    .map(str::to_owned)
                    .ok_or_else(|| SecretError::Unavailable("the login answer has no token".into()))
            }
        }
    }

    async fn token(&self, fresh: bool) -> Result<String, SecretError> {
        let mut held = self.token.lock().await;
        if !fresh && let Some(token) = held.as_ref() {
            return Ok(token.clone());
        }
        let token = self.login().await?;
        *held = Some(token.clone());
        Ok(token)
    }

    async fn write(
        &self,
        token: &str,
        path: &SecretPath,
        secrets: &AppSecrets,
    ) -> Result<u16, SecretError> {
        let data = match secrets {
            AppSecrets::Webhook { webhook_secret } => {
                json!({"webhook_secret": webhook_secret.expose()})
            }
            AppSecrets::Key {
                private_key_pem,
                client_secret,
            } => json!({
                "private_key": private_key_pem.expose(),
                "client_secret": client_secret.expose(),
            }),
        };
        let body = json!({ "data": data }).to_string();
        let request = self
            .http
            .post(self.url(&format!("/v1/{}/data/{}", self.config.mount, path.as_str())))
            .header("X-Vault-Token", token)
            .header("Content-Type", "application/json")
            .body(body);
        let response = self
            .with_namespace(request)
            .send()
            .await
            .map_err(unreachable_error)?;
        Ok(response.status().as_u16())
    }
}

/// A transport error, without its URL (the URL is not secret, but nothing needs it) and never a body.
fn unreachable_error(e: reqwest::Error) -> SecretError {
    tracing::warn!(error = %e.without_url(), "OpenBao was not reached");
    SecretError::Unavailable("OpenBao cannot be reached".into())
}

impl SecretWriter for OpenBaoSecretWriter {
    async fn put(&self, path: &SecretPath, secrets: AppSecrets) -> Result<(), SecretError> {
        let mut status = self
            .write(&self.token(false).await?, path, &secrets)
            .await?;
        // A held token that OpenBao no longer accepts (expired, revoked): one fresh login, one retry.
        if status == 403 || status == 401 {
            status = self.write(&self.token(true).await?, path, &secrets).await?;
        }
        match status {
            200 | 204 => Ok(()),
            400..=499 => Err(SecretError::Refused(format!(
                "OpenBao answered {status} to the write"
            ))),
            _ => Err(SecretError::Unavailable(format!(
                "OpenBao answered {status} to the write"
            ))),
        }
    }
}
