//! `RouteProvider`: puts an agent on a hostname (AD-090, AD-020).
//!
//! A route names its agent and the hostnames it answers to. A provider, chosen by the operator's file, makes
//! those hostnames reach the agent's front Service. This crate names no Kubernetes type: the `Ingress`
//! provider is a later crate, and Gateway API is not built.
//!
//! Three rules hold for every provider:
//!
//! * **Refuse before exposing.** A refusal ([`RouteState::Refused`]) changes nothing: what the route had before
//!   stays as it was, and a route that never had anything stays unexposed.
//! * **A hostname names one route**, within one namespace. A second claim is refused, not merged.
//! * **A public route needs the provider's leave.** A provider built with `allow_public` false refuses it.
//!
//! [`NoRouteProvider`] is `none`: it checks the route and exposes nothing.

use futures::future::BoxFuture;

use crate::{BoxError, Classify, ErrorClass};

/// The most hostnames one route lists. The CRD holds the same bound.
pub const MAX_HOSTNAMES: usize = 8;

/// The longest hostname, as DNS allows.
pub const MAX_HOSTNAME_CHARS: usize = 253;

/// Which route: its namespace and name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RouteId {
    /// The namespace of the route, and of the agent it names.
    pub namespace: String,
    /// The route's name.
    pub name: String,
}

impl RouteId {
    /// The route `name` of `namespace`.
    pub fn new(namespace: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            namespace: namespace.into(),
            name: name.into(),
        }
    }
}

impl std::fmt::Display for RouteId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.namespace, self.name)
    }
}

/// What a provider is asked to make real. The backend is always the agent's front Service, named like the
/// agent, in the route's namespace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteSpec {
    /// The route.
    pub id: RouteId,
    /// The agent, which is also the name of its Service.
    pub agent: String,
    /// 1 to [`MAX_HOSTNAMES`] lowercase DNS names, each once, no wildcard.
    pub hostnames: Vec<String>,
    /// The route is reachable beyond the cluster's own network.
    pub public: bool,
    /// The name of a TLS Secret, never a value (AD-024).
    pub tls_secret: Option<String>,
}

impl RouteSpec {
    /// Whether the spec is one a provider may be asked about: an agent, 1 to [`MAX_HOSTNAMES`] hostnames, each
    /// a lowercase DNS name with no wildcard, none twice.
    ///
    /// # Errors
    ///
    /// [`RouteError::Invalid`] naming the first fault.
    pub fn check(&self) -> Result<(), RouteError> {
        let bad = |why: String| Err(RouteError::Invalid(why));
        if self.agent.is_empty() {
            return bad("the route names no agent".to_owned());
        }
        if self.hostnames.is_empty() || self.hostnames.len() > MAX_HOSTNAMES {
            return bad(format!(
                "a route lists 1 to {MAX_HOSTNAMES} hostnames, not {}",
                self.hostnames.len()
            ));
        }
        for (at, host) in self.hostnames.iter().enumerate() {
            if host.contains('*') {
                return bad(format!("hostname {host:?}: a wildcard is not allowed"));
            }
            if !is_hostname(host) {
                return bad(format!(
                    "hostname {host:?} is not a lowercase DNS name of two or more labels"
                ));
            }
            if self.hostnames[..at].contains(host) {
                return bad(format!("hostname {host:?} is listed twice"));
            }
        }
        Ok(())
    }
}

/// A lowercase DNS name of at most [`MAX_HOSTNAME_CHARS`] characters and two or more labels of 1 to 63
/// characters: letters, digits and `-`, not starting or ending with `-`.
fn is_hostname(host: &str) -> bool {
    if host.is_empty() || host.len() > MAX_HOSTNAME_CHARS {
        return false;
    }
    let mut labels = 0;
    for label in host.split('.') {
        labels += 1;
        let ok = (1..=63).contains(&label.len())
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !ok {
            return false;
        }
    }
    labels >= 2
}

/// Why a provider declined a valid route. Each is a reason of the route's `Accepted=False` condition.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RouteRefusal {
    /// Another route of the namespace already claims the hostname.
    HostnameClaimed {
        /// The hostname.
        hostname: String,
        /// The route that holds it.
        by: RouteId,
    },
    /// The route is public and this provider does not allow public routes.
    PublicNotAllowed,
}

impl std::fmt::Display for RouteRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::HostnameClaimed { hostname, by } => {
                write!(f, "the hostname {hostname} is claimed by the route {by}")
            }
            Self::PublicNotAllowed => f.write_str("this provider does not allow public routes"),
        }
    }
}

/// What a provider says of a route.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RouteState {
    /// The hostnames reach the agent.
    Programmed,
    /// The route is valid and the provider exposes nothing (the `none` provider).
    NotExposed,
    /// The provider declined the route and changed nothing.
    Refused(RouteRefusal),
}

impl RouteState {
    /// Whether the hostnames reach the agent: only [`RouteState::Programmed`].
    pub const fn is_programmed(&self) -> bool {
        matches!(self, Self::Programmed)
    }
}

/// Why a provider could not answer. A refusal is a [`RouteState`], not an error.
#[derive(Debug, thiserror::Error)]
pub enum RouteError {
    /// The backend could not be reached or did not answer in time.
    #[error("the route backend is unavailable")]
    Unavailable(#[source] BoxError),
    /// The spec is not one any provider accepts; the same spec never succeeds.
    #[error("the route is invalid: {0}")]
    Invalid(String),
}

impl Classify for RouteError {
    fn class(&self) -> ErrorClass {
        match self {
            Self::Unavailable(_) => ErrorClass::Transient,
            Self::Invalid(_) => ErrorClass::Invalid,
        }
    }
}

/// Makes a route's hostnames reach its agent. Object safe, so the controller holds one without a type
/// parameter. Every method is idempotent; the [`RouteId`] is the only identity.
pub trait RouteProvider: Send + Sync {
    /// Make `route` real, or say why not. A route that already exists is replaced: the hostnames it no longer
    /// lists are released. A refusal changes nothing.
    ///
    /// # Errors
    ///
    /// [`RouteError::Invalid`] when [`RouteSpec::check`] fails; [`RouteError::Unavailable`] when the backend
    /// cannot be reached. Neither changes anything.
    fn ensure<'a>(&'a self, route: &'a RouteSpec) -> BoxFuture<'a, Result<RouteState, RouteError>>;

    /// Remove the route and release its hostnames. A route that does not exist is not an error.
    ///
    /// # Errors
    ///
    /// [`RouteError::Unavailable`] when the backend cannot be reached.
    fn delete<'a>(&'a self, id: &'a RouteId) -> BoxFuture<'a, Result<(), RouteError>>;

    /// What the provider holds for the route now, or `None` when it holds nothing.
    ///
    /// # Errors
    ///
    /// [`RouteError::Unavailable`] when the backend cannot be reached.
    fn state<'a>(
        &'a self,
        id: &'a RouteId,
    ) -> BoxFuture<'a, Result<Option<RouteState>, RouteError>>;
}

/// The `none` provider: it checks a route and exposes nothing, so a route that names it is valid and
/// [`RouteState::NotExposed`]. The operator's default.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoRouteProvider;

impl RouteProvider for NoRouteProvider {
    fn ensure<'a>(&'a self, route: &'a RouteSpec) -> BoxFuture<'a, Result<RouteState, RouteError>> {
        Box::pin(async move {
            route.check()?;
            Ok(RouteState::NotExposed)
        })
    }

    fn delete<'a>(&'a self, _id: &'a RouteId) -> BoxFuture<'a, Result<(), RouteError>> {
        Box::pin(async { Ok(()) })
    }

    fn state<'a>(
        &'a self,
        _id: &'a RouteId,
    ) -> BoxFuture<'a, Result<Option<RouteState>, RouteError>> {
        Box::pin(async { Ok(None) })
    }
}
