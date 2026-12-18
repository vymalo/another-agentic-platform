//! The two seams of the flow: where a private key is written, and who owns which App.

use std::fmt;
use std::future::Future;

use serde::{Deserialize, Serialize};

/// A value that must not be shown: the private key, the webhook secret, the client secret. `Debug`
/// says nothing of it, there is no `Display` and no `Serialize`, and it is only read by the
/// adapter that writes it ([`expose`](Self::expose)).
pub struct SecretValue(String);

impl SecretValue {
    /// Hold `value`.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The value, for the adapter that stores it. Nothing else calls this.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretValue(<redacted>)")
    }
}

/// What GitHub hands over once, split by who may read it. The two halves are written at two paths
/// ([`SecretPath::webhook_of_app`], [`SecretPath::key_of_app`]) so that a reader of the webhook path
/// (the orchestrator, which verifies deliveries) never reaches the private key.
#[derive(Debug)]
pub enum AppSecrets {
    /// The webhook secret (empty when the App has no webhook), alone at the webhook path.
    Webhook {
        /// The webhook secret.
        webhook_secret: SecretValue,
    },
    /// What only the agent's namespace reads, at the key path.
    Key {
        /// The App's private key, a PEM.
        private_key_pem: SecretValue,
        /// The OAuth client secret.
        client_secret: SecretValue,
    },
}

/// Where a secret of an App lives in the store: `github-apps/<app_id>/webhook` or
/// `github-apps/<app_id>/key`. Built by the flow from the App's ID, which GitHub gives once and never
/// reuses.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SecretPath(pub(crate) String);

impl SecretPath {
    /// The path of the webhook secret of the App with this ID. This is the `secretPath` of its record.
    #[must_use]
    pub fn webhook_of_app(app_id: u64) -> Self {
        Self(format!("github-apps/{app_id}/webhook"))
    }

    /// The path of the private key of the App with this ID. No record names it and no reader of the
    /// webhook path may read it.
    #[must_use]
    pub fn key_of_app(app_id: u64) -> Self {
        Self(format!("github-apps/{app_id}/key"))
    }

    /// The path as the store spells it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SecretPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Why a secret could not be written. Never carries a value.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SecretError {
    /// The store cannot be reached or answered an error.
    #[error("the secret store is unavailable: {0}")]
    Unavailable(String),
    /// The store refuses the write (a policy, a path that is not allowed).
    #[error("the secret store refused the write: {0}")]
    Refused(String),
}

/// The secret-store seam. **Write-only**: there is no read, no list of values and no delete here, so
/// nothing of the platform can fetch a private key it wrote (the policy of the real adapter, an
/// OpenBao path with `create` and `update` and no `read`, says the same). An ExternalSecret feeds
/// the agent's pod from the key path.
///
/// The real adapter (OpenBao KV v2) is `aap-github-app-store`'s.
pub trait SecretWriter: Send + Sync {
    /// Write `secrets` at `path`, replacing what is there.
    ///
    /// # Errors
    ///
    /// [`SecretError`], with no value in it.
    fn put(
        &self,
        path: &SecretPath,
        secrets: AppSecrets,
    ) -> impl Future<Output = Result<(), SecretError>> + Send;
}

/// Whom an App is for: the choice of the person.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "kombi", rename_all = "lowercase")]
pub enum AppScope {
    /// One App for the person: every Kombi of theirs acts as it.
    Person,
    /// One App for this Kombi (a name of lowercase letters, digits and `-`).
    Kombi(String),
}

impl AppScope {
    /// A scope for a request: `person`, or `kombi` with its name.
    ///
    /// # Errors
    ///
    /// Why the request is not a scope.
    pub fn parse(kind: &str, kombi: Option<&str>) -> Result<Self, String> {
        match (kind, kombi) {
            ("person", None) => Ok(Self::Person),
            ("person", Some(_)) => Err("a person's App is for no particular Kombi".to_owned()),
            ("kombi", Some(name)) if is_name(name) => Ok(Self::Kombi(name.to_owned())),
            ("kombi", Some(_)) => {
                Err("a Kombi's name is lowercase letters, digits and `-`, 1 to 40".to_owned())
            }
            ("kombi", None) => Err("a Kombi's App needs the Kombi's name".to_owned()),
            _ => Err("the scope is `person` or `kombi`".to_owned()),
        }
    }

    /// The scope as one path segment: `person`, `kombi-<name>`.
    #[must_use]
    pub fn key(&self) -> String {
        match self {
            Self::Person => "person".to_owned(),
            Self::Kombi(name) => format!("kombi-{name}"),
        }
    }
}

fn is_name(name: &str) -> bool {
    (1..=40).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
}

/// An App that belongs to a person, as the platform recorded it: ids and a reference to the secret,
/// never a secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppRecord {
    /// The person's subject.
    pub person: String,
    /// Whom the App is for.
    pub scope: AppScope,
    /// The App's hook id: 128 random bits minted before the manifest was sent, the `{hook}` of its
    /// webhook address. Empty for a record made before webhooks.
    #[serde(default)]
    pub hook: String,
    /// The App's ID (the JWT's `iss`).
    pub app_id: u64,
    /// The App's slug: it commits as `<slug>[bot]`.
    pub slug: String,
    /// The account that owns the App on GitHub, and where the agent finds its installation.
    pub owner_login: String,
    /// Where the webhook secret was written: the one path the orchestrator may read. The private key
    /// is at [`key_path`](AppRecord::key_path).
    pub secret_path: SecretPath,
}

impl AppRecord {
    /// Where the private key was written: what an ExternalSecret of the agent's namespace reads. It
    /// follows from the App's ID, and it is never the record's `secret_path`.
    #[must_use]
    pub fn key_path(&self) -> SecretPath {
        SecretPath::key_of_app(self.app_id)
    }

    /// The Secret an agent's `github.app.privateKeySecretRef` names: `(name, key)`. An ExternalSecret
    /// of the agent's namespace copies [`key_path`](Self::key_path) into it.
    #[must_use]
    pub fn private_key_secret_ref(&self) -> (String, &'static str) {
        (
            format!("github-app-{}", self.app_id),
            PRIVATE_KEY_SECRET_KEY,
        )
    }
}

/// The key of the Secret that holds the private key (a PEM).
pub const PRIVATE_KEY_SECRET_KEY: &str = "private-key";

/// Why the registry failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RegistryError {
    /// The registry cannot be reached.
    #[error("the App registry is unavailable: {0}")]
    Unavailable(String),
}

/// Who owns which App. A record names an App and where its key is; it holds no secret.
pub trait AppRegistry: Send + Sync {
    /// Record `record`, replacing the person's App of the same scope.
    ///
    /// # Errors
    ///
    /// [`RegistryError`].
    fn record(&self, record: AppRecord) -> impl Future<Output = Result<(), RegistryError>> + Send;

    /// The App whose webhook address carries `hook`: how the orchestrator finds the App and the path
    /// of its secrets from a delivery.
    ///
    /// # Errors
    ///
    /// [`RegistryError`].
    fn find_by_hook(
        &self,
        hook: &str,
    ) -> impl Future<Output = Result<Option<AppRecord>, RegistryError>> + Send;

    /// The App of `person` for exactly `scope`.
    ///
    /// # Errors
    ///
    /// [`RegistryError`].
    fn find(
        &self,
        person: &str,
        scope: &AppScope,
    ) -> impl Future<Output = Result<Option<AppRecord>, RegistryError>> + Send;
}
