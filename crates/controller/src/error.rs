//! The controller's errors. Each has a class (`aap_ports::Classify`): the error policy decides from
//! the class, never from the variant.

use std::time::Duration;

use aap_ports::{Classify, ErrorClass, GithubAppSourceError, RouteError, RuntimeError, StoreError};
use kube::runtime::finalizer;

/// Why a pass failed, as opposed to what it found: a service that is blocked, invalid or unwell is
/// a *status*, and the pass that wrote it succeeded.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The Kubernetes API refused or could not be reached.
    #[error("the Kubernetes API: {0}")]
    Kube(#[source] kube::Error),
    /// A `RuntimeProvider` call failed.
    #[error("the runtime provider: {0}")]
    Runtime(#[from] RuntimeError),
    /// A `StoreProvisioner` call failed.
    #[error("the store provisioner: {0}")]
    Store(#[from] StoreError),
    /// The directory of GitHub Apps could not be asked (ADR 0131). The pass is tried again: it is not a config that is wrong.
    #[error("the GitHub App directory: {0}")]
    GithubApps(#[from] GithubAppSourceError),
    /// A `RouteProvider` call failed: the provider's backend could not be reached.
    #[error("the route provider: {0}")]
    Route(#[from] RouteError),
    /// An object the API server sent lacks what every object has.
    #[error("malformed object: {0}")]
    Malformed(&'static str),
    /// Adding or removing the finalizer failed, or the work it wraps did.
    #[error("finalizer: {0}")]
    Finalizer(#[source] Box<finalizer::Error<Error>>),
    /// The API server answered 404 to the write of a shared object's `status`: it does not serve the subresource (the
    /// operator was rolled out before the CRDs chart, `deploy/operator-crds`, which gives these kinds one), or the object
    /// was deleted a moment ago. Its class is `Internal`, so the retries back off from 30 s to 10 minutes instead of
    /// asking every 5 s as for an object that is gone, and each is a warning that says what to do.
    #[error(
        "the API server answered 404 to the write of the status of {kind} {name}: the CRDs chart (deploy/operator-crds) is older than the operator and does not give the kind a status subresource, or the object was just deleted; install the CRDs chart first"
    )]
    StatusNotServed {
        /// The controller's name for the kind.
        kind: &'static str,
        /// The object's name.
        name: String,
    },
    /// The pass did not finish in [`Options::pass_timeout`](crate::Options::pass_timeout): a request to the
    /// API server or to a provider was never answered. The pass was dropped; the next one starts afresh.
    #[error(
        "the pass did not finish within {0:?}: a request to the Kubernetes API or to a provider was never answered"
    )]
    TimedOut(Duration),
}

impl From<kube::Error> for Error {
    fn from(e: kube::Error) -> Self {
        Self::Kube(e)
    }
}

pub(crate) fn kube_class(e: &kube::Error) -> ErrorClass {
    match e {
        kube::Error::Api(status) => match status.code {
            404 => ErrorClass::NotFound,
            409 => ErrorClass::Conflict,
            400 | 422 => ErrorClass::Invalid,
            // The operator's own RBAC is wrong, or a webhook is down: the deployment fixes it, and
            // it may be fixed while we wait.
            401 | 403 => ErrorClass::Internal,
            429 | 500..=599 => ErrorClass::Transient,
            _ => ErrorClass::Internal,
        },
        // Connection refused, a timeout, a body that did not parse: the API server is the next
        // thing that changes, so look again.
        _ => ErrorClass::Transient,
    }
}

impl Classify for Error {
    fn class(&self) -> ErrorClass {
        match self {
            Self::Kube(e) => kube_class(e),
            Self::Runtime(e) => e.class(),
            Self::Store(e) => e.class(),
            Self::GithubApps(e) => e.class(),
            Self::Route(e) => e.class(),
            Self::Malformed(_) | Self::StatusNotServed { .. } => ErrorClass::Internal,
            // Whatever was asked may well be answered next time, from another connection.
            Self::TimedOut(_) => ErrorClass::Transient,
            Self::Finalizer(f) => match &**f {
                finalizer::Error::ApplyFailed(e) | finalizer::Error::CleanupFailed(e) => e.class(),
                // The finalizer is a JSON patch that first `test`s what it saw, so that it never overwrites
                // someone else's. A reconcile that ran on a cached object an earlier pass had already
                // changed fails that test, and the API server says 422 (409 for a conflict): a lost race,
                // not bad input. The change that beat us is on its way as a watch event.
                finalizer::Error::AddFinalizer(e) | finalizer::Error::RemoveFinalizer(e) => {
                    match kube_class(e) {
                        ErrorClass::Invalid => ErrorClass::Conflict,
                        other => other,
                    }
                }
                finalizer::Error::UnnamedObject | finalizer::Error::InvalidFinalizer => {
                    ErrorClass::Internal
                }
            },
        }
    }
}

/// The label of a class in a metric.
pub(crate) fn class_label(class: ErrorClass) -> &'static str {
    match class {
        ErrorClass::Transient => "transient",
        ErrorClass::Conflict => "conflict",
        ErrorClass::Invalid => "invalid",
        ErrorClass::NotFound => "not_found",
        ErrorClass::Unsupported => "unsupported",
        ErrorClass::Internal => "internal",
        // `ErrorClass` is non-exhaustive.
        _ => "other",
    }
}
