//! [`KubernetesWaker`]: asks the operator to wake an agent by writing the `agents.vymalo.com/wake-at` annotation of its
//! `AgentService`, and watches the object until the agent is `Ready`.
//!
//! The activator only asks, the operator scales (§21a): the annotation is the whole request (`aap_api::WAKE_AT_ANNOTATION`,
//! level-triggered, any value that differs from the one the agent fell asleep with is a wake). Nothing here touches a workload,
//! a Service or a status.
//!
//! * **Ready** is `status.runtime.phase == Ready` and `status.sleep` absent. An agent that is already so is `Ready` at once,
//!   with no write.
//! * **Refused(Unknown)**: no such `AgentService`, at the read or while waiting. **Refused(Suspended)**: `spec.suspend`, a
//!   person's choice, which is never woken.
//! * **TimedOut** at the agent's own `scaling.wakeTimeout` (60 s when absent or unreadable), counted from the call.
//! * Every other failure of the API server is [`WakeError::Unavailable`]: a later attempt may succeed.
//!
//! **Cancel-safe**: the future holds only a read, one patch and a watch, and keeps nothing between them, so dropping it at any
//! `.await` leaves nothing half-done (a patch that was sent is a wake request, which is idempotent).

use std::fmt;
use std::pin::pin;
use std::time::Duration;

use aap_api::{AgentService, DEFAULT_WAKE_TIMEOUT, RuntimePhase, WAKE_AT_ANNOTATION};
use aap_ports::{RefusedReason, RuntimeId, WakeError, WakeOutcome, Waker};
use futures::StreamExt;
use kube::api::{Patch, PatchParams};
use kube::runtime::{WatchStreamExt, watcher};
use kube::{Api, Client};
use serde_json::json;
use tokio::time::Instant;

/// The field manager of the patch: what `managedFields` of the object shows the activator as.
pub const FIELD_MANAGER: &str = "aap-activator";

/// Consecutive failures of the watch that end the wake as `Unavailable`: the watcher retries on its own with a backoff, and a
/// wake that cannot see the object for this many tries tells the caller to come back.
const WATCH_FAILURES: u32 = 3;

/// A [`Waker`] over the Kubernetes API. Cheap to clone.
#[derive(Clone)]
pub struct KubernetesWaker {
    client: Client,
}

impl fmt::Debug for KubernetesWaker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KubernetesWaker").finish_non_exhaustive()
    }
}

impl KubernetesWaker {
    /// A waker that asks the API server `client` talks to. It needs `get`, `list`, `watch` and `patch` on `agentservices` in the
    /// namespaces it is asked about.
    #[must_use]
    pub fn new(client: Client) -> Self {
        Self { client }
    }
}

/// Whether the agent can take a request: its runtime is `Ready` and it holds no sleep record (a record that has `waking` in it
/// is a wake that has not ended).
#[must_use]
pub fn is_ready(agent: &AgentService) -> bool {
    agent.status.as_ref().is_some_and(|status| {
        status
            .runtime
            .as_ref()
            .is_some_and(|runtime| runtime.phase == RuntimePhase::Ready)
            && status.sleep.is_none()
    })
}

/// How long a wake of `agent` may take: its `scaling.wakeTimeout`, else [`DEFAULT_WAKE_TIMEOUT`]. A value that is no duration is
/// the default too (the CRD admits only `5s` to `5m`, so this is a value the API server did not check).
#[must_use]
pub fn wake_timeout(agent: &AgentService) -> Duration {
    agent
        .spec
        .scaling
        .wake_timeout
        .as_deref()
        .and_then(aap_api::parse_scaling_duration)
        .unwrap_or(DEFAULT_WAKE_TIMEOUT)
}

/// The `404` of a missing object, and nothing else: its `details` name the service and the resource (a `404` for a resource type
/// the server does not serve has none, and is not "no such agent").
fn is_gone(status: &kube::core::Status, name: &str) -> bool {
    status.code == 404
        && status.reason == "NotFound"
        && status
            .details
            .as_ref()
            .is_some_and(|d| d.name == name && d.kind == "agentservices")
}

/// The refusal an object's own state gives, or `None` when it may be woken.
fn refusal(agent: &AgentService) -> Option<WakeError> {
    agent
        .spec
        .suspend
        .then_some(WakeError::Refused(RefusedReason::Suspended))
}

fn unavailable(e: impl std::error::Error + Send + Sync + 'static) -> WakeError {
    WakeError::Unavailable(Box::new(e))
}

/// What a read or a patch of the object came to.
fn read_error(e: kube::Error, name: &str) -> WakeError {
    match e {
        kube::Error::Api(status) if is_gone(&status, name) => {
            WakeError::Refused(RefusedReason::Unknown)
        }
        e => unavailable(e),
    }
}

impl Waker for KubernetesWaker {
    async fn wake(&self, agent: &RuntimeId) -> Result<WakeOutcome, WakeError> {
        let name = agent.name();
        let api: Api<AgentService> = Api::namespaced(self.client.clone(), agent.scope());
        let current = api.get(name).await.map_err(|e| read_error(e, name))?;
        if let Some(refused) = refusal(&current) {
            return Err(refused);
        }
        if is_ready(&current) {
            return Ok(WakeOutcome::Ready);
        }
        let deadline = Instant::now() + wake_timeout(&current);
        match tokio::time::timeout_at(deadline, ask_and_follow(&api, name)).await {
            Ok(outcome) => outcome,
            Err(_) => Ok(WakeOutcome::TimedOut),
        }
    }
}

/// The verdict of an object seen while waiting, or `None` while the wait goes on.
fn verdict(agent: &AgentService) -> Option<Result<WakeOutcome, WakeError>> {
    if let Some(refused) = refusal(agent) {
        return Some(Err(refused));
    }
    is_ready(agent).then_some(Ok(WakeOutcome::Ready))
}

async fn ask_and_follow(api: &Api<AgentService>, name: &str) -> Result<WakeOutcome, WakeError> {
    let now = k8s_openapi::jiff::Timestamp::now().to_string();
    let params = PatchParams {
        field_manager: Some(FIELD_MANAGER.to_owned()),
        ..PatchParams::default()
    };
    let patch = Patch::Merge(json!({ "metadata": { "annotations": { WAKE_AT_ANNOTATION: now } } }));
    let patched = api
        .patch(name, &params, &patch)
        .await
        .map_err(|e| read_error(e, name))?;
    if let Some(done) = verdict(&patched) {
        return done;
    }
    // The watch lists the object first (the state after the patch), then follows it; the watcher relists on its own when the
    // server forgets its version, and the backoff spaces the retries of a server that is down.
    let config = watcher::Config::default().fields(&format!("metadata.name={name}"));
    let mut events = pin!(watcher(api.clone(), config).default_backoff());
    let mut failures = 0u32;
    let mut listed = false;
    while let Some(event) = events.next().await {
        match event {
            Ok(watcher::Event::Apply(object) | watcher::Event::InitApply(object)) => {
                failures = 0;
                listed = true;
                if let Some(done) = verdict(&object) {
                    return done;
                }
            }
            Ok(watcher::Event::Delete(_)) => {
                return Err(WakeError::Refused(RefusedReason::Unknown));
            }
            Ok(watcher::Event::Init) => listed = false,
            // A list that has no object: it was deleted between the patch and the list.
            Ok(watcher::Event::InitDone) if !listed => {
                return Err(WakeError::Refused(RefusedReason::Unknown));
            }
            Ok(watcher::Event::InitDone) => {}
            Err(e) => {
                failures += 1;
                if failures >= WATCH_FAILURES {
                    return Err(unavailable(e));
                }
            }
        }
    }
    // The watcher never ends; if it does, the wake cannot be followed.
    Err(WakeError::Unavailable(
        "the watch of the agent ended".into(),
    ))
}
