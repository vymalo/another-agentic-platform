//! `GithubAppSource`: the GitHub App a person made for an agent (ADR 0131, decision 8).
//!
//! A person makes an App through the platform's manifest flow, one for all their agents or one for a single
//! Kombi. The operator asks this port for the App of an agent whose config says `github.identity`, and reads
//! the answer as if the config had named it: `id`, `owners` and the Secret key of the private key. **The
//! answer holds no secret**: the key is in a Secret of the agent's namespace that an ExternalSecret fills.

use futures::future::BoxFuture;

use crate::{BoxError, Classify, ErrorClass};

/// An App as the directory names it: neutral, with no Kubernetes or CRD type. The private key is a key of a Secret in the
/// agent's own namespace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GithubAppRef {
    /// The App's ID (the JWT's `iss`).
    pub id: String,
    /// The accounts whose installation is looked up. At least one.
    pub owners: Vec<String>,
    /// The Secret that holds the private key.
    pub secret_name: String,
    /// The key of that Secret (a PEM).
    pub secret_key: String,
}

/// Why an App could not be looked up. Never carries a credential.
#[derive(Debug, thiserror::Error)]
pub enum GithubAppSourceError {
    /// The source could not be reached, or refused this operator's credential. The pass is tried again.
    #[error("the GitHub App directory is unavailable")]
    Unavailable(#[source] BoxError),
    /// The source answered something this operator does not understand.
    #[error("the GitHub App directory answered something this operator does not understand: {0}")]
    Invalid(String),
}

impl Classify for GithubAppSourceError {
    fn class(&self) -> ErrorClass {
        match self {
            Self::Unavailable(_) => ErrorClass::Transient,
            Self::Invalid(_) => ErrorClass::Invalid,
        }
    }
}

/// Finds the App of a person's agent. Object safe, so the controller holds one without a type parameter.
pub trait GithubAppSource: Send + Sync {
    /// The App the agent (`kombi`, the name of its `AgentService`) of `person` (its `spec.account`) acts as: the
    /// Kombi's own, else the person's. `None`: the person has made none.
    ///
    /// # Errors
    ///
    /// [`GithubAppSourceError`]. **An error is not "none"**: the caller does not fail the config for it.
    fn app_of<'a>(
        &'a self,
        person: &'a str,
        kombi: &'a str,
    ) -> BoxFuture<'a, Result<Option<GithubAppRef>, GithubAppSourceError>>;
}

/// The default: this operator has no directory, so it finds no App.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoGithubAppSource;

impl GithubAppSource for NoGithubAppSource {
    fn app_of<'a>(
        &'a self,
        _person: &'a str,
        _kombi: &'a str,
    ) -> BoxFuture<'a, Result<Option<GithubAppRef>, GithubAppSourceError>> {
        Box::pin(async { Ok(None) })
    }
}
