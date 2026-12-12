//! [`KubernetesReleases`]: the release channels of a service, read from its `AgentService` (AD-059, R5b).
//!
//! * **Where the channels come from.** `spec.release.defaultChannel` names the default, and `status.channels` (written by the
//!   controller, never by this crate) says which revision each channel names. The revisions that may be named directly are those of
//!   `status.revisions` that are not `Retired`. The activator never resolves a config or a digest.
//! * **No release, no map.** A service without `spec.release` is `Ok(None)`: every request keeps [`Route::Default`](aap_ports::Route::Default).
//!   So does a service the API server does not know, so the wake path says what it always said.
//! * **Fail closed.** A service with `spec.release` whose `status.channels` is empty (the controller has not resolved it yet) or
//!   does not make a whole map is [`ReleaseError::Unavailable`], and the caller retries. Nothing here falls back to the default.
//! * **One `get` per request** (the activator's role has `get` on `agentservices`). A request reaches the activator only while the
//!   agent sleeps, so the read is as rare as a wake.

use std::fmt;

use aap_api::{AgentService, RevisionPhase};
use aap_ports::{ReleaseError, ReleaseMap, ReleaseSource, RuntimeId};
use kube::{Api, Client};

/// A [`ReleaseSource`] over the `AgentService`s of a cluster. Cheap to clone.
#[derive(Clone)]
pub struct KubernetesReleases {
    client: Client,
}

impl fmt::Debug for KubernetesReleases {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KubernetesReleases").finish_non_exhaustive()
    }
}

impl KubernetesReleases {
    /// A source that reads through `client`. It needs `get` on `agentservices`.
    #[must_use]
    pub fn new(client: Client) -> Self {
        Self { client }
    }
}

/// Why a service's channels cannot be told yet.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct NotWhole(&'static str);

/// The channels of one `AgentService`, as the activator needs them.
///
/// # Errors
///
/// [`ReleaseError::Unavailable`] when the service has `spec.release` and its status does not give a whole map: no
/// `status.channels` yet, or a default channel or a target the status does not name.
pub fn release_map(service: &AgentService) -> Result<Option<ReleaseMap>, ReleaseError> {
    let Some(release) = &service.spec.release else {
        return Ok(None);
    };
    let status = service.status.as_ref();
    let channels = status.map(|s| s.channels.clone()).unwrap_or_default();
    if channels.is_empty() {
        return Err(unavailable(
            "the controller has not written status.channels",
        ));
    }
    let revisions: Vec<String> = status
        .map(|s| {
            s.revisions
                .iter()
                .filter(|r| r.phase != RevisionPhase::Retired)
                .map(|r| r.name.clone())
                .collect()
        })
        .unwrap_or_default();
    ReleaseMap::new(release.default_channel.clone(), channels, revisions)
        .map(Some)
        .ok_or_else(|| {
            unavailable("status.channels does not fit spec.release and status.revisions")
        })
}

fn unavailable(why: &'static str) -> ReleaseError {
    ReleaseError::Unavailable(Box::new(NotWhole(why)))
}

impl ReleaseSource for KubernetesReleases {
    async fn releases(&self, agent: &RuntimeId) -> Result<Option<ReleaseMap>, ReleaseError> {
        let api: Api<AgentService> = Api::namespaced(self.client.clone(), agent.scope());
        match api.get_opt(agent.name()).await {
            Ok(Some(service)) => release_map(&service),
            // Unknown here: the wake path answers for it, as it did before R5.
            Ok(None) => Ok(None),
            Err(e) => Err(ReleaseError::Unavailable(Box::new(e))),
        }
    }
}
