//! The flow itself: start, complete, install link, resolve.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use serde_json::Value;
use url::Url;

use crate::manifest;
use crate::ports::{
    AppRecord, AppRegistry, AppScope, AppSecrets, RegistryError, SecretError, SecretPath,
    SecretValue, SecretWriter,
};
use crate::state::{Refused, StateKey};

const API_VERSION: &str = "2022-11-28";
const USER_AGENT: &str = concat!("aap-github-app/", env!("CARGO_PKG_VERSION"));
/// How long a person has to confirm the manifest on GitHub. GitHub's own code lives an hour.
const DEFAULT_STATE_TTL: Duration = Duration::from_secs(30 * 60);

/// What the flow needs to know about its deployment.
#[derive(Clone)]
pub struct FlowConfig {
    /// The GitHub API root (`https://api.github.com`, or a mock).
    pub api_base: Url,
    /// GitHub's web root (`https://github.com`): where the person confirms and installs.
    pub web_base: Url,
    /// The platform's own public address: where GitHub redirects the browser back to.
    pub public_url: Url,
    /// The key the `state` is signed with. At least 32 bytes.
    pub state_key: Vec<u8>,
    /// How long a started flow may take to come back.
    pub state_ttl: Duration,
    /// The public address of the hooks host (`https://hooks.<domain>`): the manifest's webhook is
    /// `<hook_base>/github/apps/<hook>/webhook` (ADR 0136). `None` makes an App with no webhook.
    pub hook_base: Option<Url>,
    /// The permissions the App asks for (the envelope): [`FlowConfig::new`] sets the default.
    pub permissions: Value,
}

impl FlowConfig {
    /// A configuration with GitHub's addresses and the default permission envelope.
    ///
    /// # Errors
    ///
    /// When the key is shorter than 32 bytes.
    pub fn new(public_url: Url, state_key: Vec<u8>) -> Result<Self, String> {
        if state_key.len() < 32 {
            return Err("the state key must be at least 32 bytes".to_owned());
        }
        Ok(Self {
            api_base: Url::parse("https://api.github.com").map_err(|e| e.to_string())?,
            web_base: Url::parse("https://github.com").map_err(|e| e.to_string())?,
            public_url,
            state_key,
            state_ttl: DEFAULT_STATE_TTL,
            hook_base: None,
            permissions: manifest::default_permissions(),
        })
    }
}

impl std::fmt::Debug for FlowConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FlowConfig")
            .field("api_base", &self.api_base.as_str())
            .field("web_base", &self.web_base.as_str())
            .field("public_url", &self.public_url.as_str())
            .finish_non_exhaustive()
    }
}

/// Why a step of the flow failed. No variant carries a code, a state, a key or a secret.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum FlowError {
    /// The request is not one (a scope, an organisation name).
    #[error("{0}")]
    Invalid(String),
    /// The `state` is not one this platform signed.
    #[error("the state is not valid")]
    BadState,
    /// The `state` is older than the flow may take: start again.
    #[error("the state has expired; start again")]
    ExpiredState,
    /// The `code` is not the shape of a code.
    #[error("the code is not valid")]
    BadCode,
    /// GitHub refused the conversion (a used or expired code).
    #[error("GitHub refused the manifest code (HTTP {0}); start again")]
    Refused(u16),
    /// GitHub could not be reached or answered something unreadable.
    #[error("GitHub could not be reached or answered something unreadable")]
    GithubUnavailable,
    /// The secret store failed: the App was made on GitHub, but its key is not safe yet.
    #[error(transparent)]
    Secrets(#[from] SecretError),
    /// The registry failed.
    #[error(transparent)]
    Registry(#[from] RegistryError),
}

/// The start of a flow: what the person's browser needs.
#[derive(Debug, Clone, PartialEq)]
pub struct Start {
    /// The manifest, to POST (as the `manifest` form field) to [`post_url`](Self::post_url).
    pub manifest: Value,
    /// Where the browser posts it: GitHub's "new App" page, with the `state`.
    pub post_url: Url,
    /// The signed `state` GitHub returns with the code.
    pub state: String,
}

/// A finished flow. No secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completed {
    /// The record that was made.
    pub record: AppRecord,
    /// Where the person installs the App on their repositories.
    pub install_url: Url,
}

/// The conversion's answer. Only what is used; `Debug` shows no secret.
#[derive(Deserialize)]
struct Converted {
    id: u64,
    slug: String,
    pem: String,
    #[serde(default)]
    webhook_secret: Option<String>,
    #[serde(default)]
    client_secret: Option<String>,
    owner: Option<Owner>,
}

#[derive(Deserialize)]
struct Owner {
    login: String,
}

type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// The manifest flow, over a secret store and a registry.
pub struct GithubAppFlow<S, R> {
    config: FlowConfig,
    key: StateKey,
    secrets: S,
    registry: R,
    http: reqwest::Client,
    clock: Clock,
}

impl<S: SecretWriter, R: AppRegistry> GithubAppFlow<S, R> {
    /// A flow.
    ///
    /// # Errors
    ///
    /// When the HTTP client cannot be built.
    pub fn new(config: FlowConfig, secrets: S, registry: R) -> Result<Self, FlowError> {
        // reqwest has no TLS provider of its own: the process default (the binaries install it; a
        // test may not have).
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| FlowError::GithubUnavailable)?;
        Ok(Self {
            key: StateKey::new(&config.state_key),
            config,
            secrets,
            registry,
            http,
            clock: Arc::new(|| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs())
            }),
        })
    }

    /// Read the time from `clock` (seconds since the epoch) instead of the system's.
    #[must_use]
    pub fn with_clock(mut self, clock: impl Fn() -> u64 + Send + Sync + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    /// Begin a flow for `person`: the manifest, where to post it, and the `state`. `org` registers
    /// the App under an organisation the person owns, and not under their own account.
    ///
    /// # Errors
    ///
    /// [`FlowError::Invalid`] for an organisation name that is not a login.
    pub fn start(
        &self,
        person: &str,
        scope: AppScope,
        org: Option<&str>,
    ) -> Result<Start, FlowError> {
        if person.is_empty() {
            return Err(FlowError::Invalid("no person".to_owned()));
        }
        if let Some(org) = org
            && !is_login(org)
        {
            return Err(FlowError::Invalid(
                "the organisation is not a GitHub login".to_owned(),
            ));
        }
        let exp = (self.clock)() + self.config.state_ttl.as_secs();
        let hook = mint_hook()?;
        let state = self.key.sign(person, &scope, org, &hook, exp);
        let mut post_url = self.config.web_base.clone();
        match org {
            Some(org) => {
                post_url.set_path(&format!("/organizations/{org}/settings/apps/new"));
            }
            None => post_url.set_path("/settings/apps/new"),
        }
        post_url.query_pairs_mut().append_pair("state", &state);
        Ok(Start {
            manifest: manifest::build(
                self.config.public_url.as_str(),
                person,
                &scope,
                &self.config.permissions,
                self.config.hook_base.as_ref(),
                &hook,
            ),
            post_url,
            state,
        })
    }

    /// Finish a flow: check the `state`, trade the `code` for the App (`POST
    /// /app-manifests/{code}/conversions`), write its secrets and record whose it is.
    ///
    /// The secrets are written **before** the record is: a failure of the store leaves no record
    /// of an App whose key is lost, and one of the registry leaves a key nobody points at, which a
    /// retry of the whole flow overwrites. The code is single-use, so a person whose store failed
    /// starts again.
    ///
    /// # Errors
    ///
    /// See [`FlowError`].
    #[tracing::instrument(skip_all)]
    pub async fn complete(&self, code: &str, state: &str) -> Result<Completed, FlowError> {
        let payload = self
            .key
            .verify(state, (self.clock)())
            .map_err(|why| match why {
                Refused::Expired => FlowError::ExpiredState,
                Refused::Malformed | Refused::BadSignature => FlowError::BadState,
            })?;
        // The code goes into a URL path: only what a code is made of.
        if code.is_empty()
            || code.len() > 128
            || !code
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(FlowError::BadCode);
        }

        let mut url = self.config.api_base.clone();
        url.set_path(&format!("/app-manifests/{code}/conversions"));
        let response = self
            .http
            .post(url)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", API_VERSION)
            .send()
            .await
            // `without_url`: the code is in it.
            .map_err(|e| {
                tracing::warn!(error = %e.without_url(), "the manifest conversion was not sent");
                FlowError::GithubUnavailable
            })?;
        let status = response.status();
        if status.is_client_error() {
            return Err(FlowError::Refused(status.as_u16()));
        }
        if !status.is_success() {
            return Err(FlowError::GithubUnavailable);
        }
        let body = response
            .bytes()
            .await
            .map_err(|_| FlowError::GithubUnavailable)?;
        let converted: Converted =
            serde_json::from_slice(&body).map_err(|_| FlowError::GithubUnavailable)?;

        // Two paths, one secret each: the orchestrator reads the webhook path and nothing else.
        self.secrets
            .put(
                &SecretPath::key_of_app(converted.id),
                AppSecrets::Key {
                    private_key_pem: SecretValue::new(converted.pem),
                    client_secret: SecretValue::new(converted.client_secret.unwrap_or_default()),
                },
            )
            .await?;
        let path = SecretPath::webhook_of_app(converted.id);
        self.secrets
            .put(
                &path,
                AppSecrets::Webhook {
                    webhook_secret: SecretValue::new(converted.webhook_secret.unwrap_or_default()),
                },
            )
            .await?;
        let owner_login = payload
            .org
            .or_else(|| converted.owner.map(|o| o.login))
            .unwrap_or_default();
        let record = AppRecord {
            person: payload.person,
            scope: payload.scope,
            hook: payload.hook,
            app_id: converted.id,
            slug: converted.slug,
            owner_login,
            secret_path: path,
        };
        self.registry.record(record.clone()).await?;
        let install_url = self.install_url_of(&record);
        Ok(Completed {
            record,
            install_url,
        })
    }

    /// The App `person` has for exactly `scope`, with where to install it.
    ///
    /// # Errors
    ///
    /// [`FlowError::Registry`].
    pub async fn install_url(
        &self,
        person: &str,
        scope: &AppScope,
    ) -> Result<Option<(AppRecord, Url)>, FlowError> {
        Ok(self
            .registry
            .find(person, scope)
            .await?
            .map(|record| (record.clone(), self.install_url_of(&record))))
    }

    /// The App a Kombi of `person` acts as: the Kombi's own, if it has one, else the person's. This
    /// is what fills `github.app` of the agent (`id`, `owners`, `privateKeySecretRef`).
    ///
    /// # Errors
    ///
    /// [`FlowError::Registry`].
    pub async fn resolve(
        &self,
        person: &str,
        kombi: Option<&str>,
    ) -> Result<Option<AppRecord>, FlowError> {
        if let Some(name) = kombi
            && let Some(own) = self
                .registry
                .find(person, &AppScope::Kombi(name.to_owned()))
                .await?
        {
            return Ok(Some(own));
        }
        Ok(self.registry.find(person, &AppScope::Person).await?)
    }

    fn install_url_of(&self, record: &AppRecord) -> Url {
        let mut url = self.config.web_base.clone();
        url.set_path(&format!("/apps/{}/installations/new", record.slug));
        url
    }
}

/// 128 random bits as base64url without padding: 22 characters. The `{hook}` of an App's webhook
/// address, which must not be guessable.
fn mint_hook() -> Result<String, FlowError> {
    let mut bytes = [0u8; 16];
    SystemRandom::new().fill(&mut bytes).map_err(|_| {
        FlowError::Invalid("the system gave no random bytes for a hook id".to_owned())
    })?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// A GitHub login: letters, digits and single hyphens, 1 to 39, no hyphen at either end.
fn is_login(login: &str) -> bool {
    (1..=39).contains(&login.len())
        && login
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && !login.starts_with('-')
        && !login.ends_with('-')
}
