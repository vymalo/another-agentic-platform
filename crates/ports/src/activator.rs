//! The three seams of the activator (AD-058, slice P3b): [`Waker`], [`Upstream`] and [`CardSource`].
//!
//! While an agent sleeps its traffic reaches the activator, a small front that stays up. It answers the agent card
//! without waking anything ([`CardSource`]), holds any other request while the operator wakes the workload
//! ([`Waker`]), and forwards the request once the agent is `Ready` ([`Upstream`]). The activator only asks; the
//! operator scales (§21a). Each seam is a trait so that the Kubernetes adapters (ANR-1068) and the operator's wake
//! path (ANR-1067) are separate crates and the router is tested over the `Memory` fakes (AD-020).
//!
//! The agent is a [`RuntimeId`], the identity every other seam of this crate uses.

use std::future::Future;
use std::pin::Pin;

use futures::{Stream, StreamExt};

use crate::{BoxError, Classify, ErrorClass, RuntimeId};

/// How a wake ended, when it ended without an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WakeOutcome {
    /// The workload is `Ready` (or was already): a request may be forwarded.
    Ready,
    /// The operator gave up at the agent's own `wakeTimeout` (`scaling.wakeTimeout`). The caller is told to retry.
    TimedOut,
}

/// Why a [`Waker`] could not ask for, or learn the result of, a wake.
#[derive(Debug, thiserror::Error)]
pub enum WakeError {
    /// The operator could not be reached or did not answer. A later attempt may succeed.
    #[error("the wake could not be requested or followed")]
    Unavailable(#[source] BoxError),
    /// The operator refused, for a reason that no retry changes.
    #[error("the wake was refused: {0}")]
    Refused(RefusedReason),
}

/// Why a wake was refused. The activator answers `404` for [`Unknown`](Self::Unknown) and `409` for
/// [`Suspended`](Self::Suspended), neither with `Retry-After`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RefusedReason {
    /// The operator knows no such agent.
    Unknown,
    /// The agent is suspended by a person (`spec.suspend`), which is never woken (AD-058).
    Suspended,
}

impl std::fmt::Display for RefusedReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unknown => "unknown agent",
            Self::Suspended => "agent suspended",
        })
    }
}

impl Classify for WakeError {
    fn class(&self) -> ErrorClass {
        match self {
            Self::Unavailable(_) => ErrorClass::Transient,
            Self::Refused(_) => ErrorClass::Invalid,
        }
    }
}

/// Asks the operator to wake an agent and says when it is `Ready`: the seam's one call, `Wake(agent) -> Ready | Timeout`
/// of §21a.
///
/// **Who owns the deadline.** An adapter that knows the agent's `wakeTimeout` answers [`WakeOutcome::TimedOut`] at it.
/// The activator additionally bounds every wake by its own setting (default 5 m, the CRD's maximum, so it never cuts an agent
/// short below its own value), so a `Waker` that never answers still ends in a `503`; the two are the same answer to the
/// caller. **Cancel-safety:** at the activator's deadline the future returned by `wake` is dropped, so an implementation must
/// leave nothing half-done when it is dropped at any `.await`.
///
/// A wake of an agent that is already awake is [`WakeOutcome::Ready`] at once: the activator does not know whether the
/// agent sleeps, and asking is cheap.
pub trait Waker: Send + Sync {
    /// Wake `agent` and wait until it is `Ready`, or give up. The future may be dropped at the activator's deadline.
    ///
    /// # Errors
    ///
    /// [`WakeError`] when the operator cannot be asked or refuses.
    fn wake(
        &self,
        agent: &RuntimeId,
    ) -> impl Future<Output = Result<WakeOutcome, WakeError>> + Send;

    /// Wake `agent` for a request that goes to `route`, and wait until **that route's workload** is `Ready` (AD-059: a wake per
    /// revision). The activator is the service's permanent front, so it calls this for every request, awake or not, and keeps
    /// one wake in flight per `(agent, route)`. The default is [`wake`](Self::wake), the service's own wake, for a waker that
    /// cannot tell revisions apart. The same cancel-safety applies.
    ///
    /// # Errors
    ///
    /// [`WakeError`] when the operator cannot be asked or refuses.
    fn wake_route(
        &self,
        agent: &RuntimeId,
        route: &Route,
    ) -> impl Future<Output = Result<WakeOutcome, WakeError>> + Send {
        let _ = route;
        self.wake(agent)
    }
}

/// Where a request goes among the places an agent can be reached. AD-059 (R5) makes the activator the release-channels A2A
/// front. The activator resolves the route before it forwards, so an [`Upstream`] never learns how a route was chosen.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Route {
    /// The agent's one workload.
    #[default]
    Default,
    /// The workload of one revision of the agent, by its name (`<service>-r<n>`). The request is for the service, so the
    /// agent passed to [`Upstream::forward`] is still the service.
    Revision(String),
}

/// The URI of the release-channels A2A extension (`docs/extensions/release-channels-v1.md`): the value of the
/// `A2A-Extensions` header that activates it, and the key of the message metadata that names the release.
pub const RELEASE_CHANNELS_URI: &str =
    "https://agents.vymalo.com/a2a/extensions/release-channels/v1";

/// The release channels of one service as a router needs them: which revision each channel names, and which revisions may
/// be named directly (the `channels` and `revisions` of the extension's card params).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseMap {
    default_channel: String,
    channels: std::collections::BTreeMap<String, String>,
    revisions: Vec<String>,
}

/// What a request for a release resolved to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    /// What the caller asked for: `None` when it named nothing and got the default channel.
    pub requested: Option<String>,
    /// The revision it resolves to.
    pub revision: String,
}

/// A request named a release that is neither a channel nor a listed revision. It carries the name the caller gave.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("unknown release")]
pub struct UnknownRelease(pub String);

impl ReleaseMap {
    /// The map of a service, or `None` when it is not whole: `default_channel` must be a channel, and every channel's target
    /// must be one of `revisions` (the extension: "each channel's target is always listed").
    #[must_use]
    pub fn new(
        default_channel: impl Into<String>,
        channels: std::collections::BTreeMap<String, String>,
        revisions: Vec<String>,
    ) -> Option<Self> {
        let default_channel = default_channel.into();
        let whole = channels.contains_key(&default_channel)
            && channels.values().all(|r| revisions.contains(r));
        whole.then_some(Self {
            default_channel,
            channels,
            revisions,
        })
    }

    /// The channel a request that names none gets.
    #[must_use]
    pub fn default_channel(&self) -> &str {
        &self.default_channel
    }

    /// Channel name to revision name: the `channels` of the card params.
    #[must_use]
    pub fn channels(&self) -> &std::collections::BTreeMap<String, String> {
        &self.channels
    }

    /// The revisions that may be named directly, in the order the source gave them (newest first): the `revisions` of the
    /// card params.
    #[must_use]
    pub fn revisions(&self) -> &[String] {
        &self.revisions
    }

    /// The revision a request resolves to (extension, *Resolution*). `None` is the default channel. A name that is a channel
    /// goes first, then one that is a listed revision. **Anything else is an error and never the default** (fail closed).
    ///
    /// # Errors
    ///
    /// [`UnknownRelease`] with the name given.
    pub fn select(&self, requested: Option<&str>) -> Result<Selection, UnknownRelease> {
        let Some(name) = requested else {
            // `new` made sure the default channel and its target exist.
            let revision = self
                .channels
                .get(&self.default_channel)
                .cloned()
                .unwrap_or_default();
            return Ok(Selection {
                requested: None,
                revision,
            });
        };
        let revision = self
            .channels
            .get(name)
            .or_else(|| self.revisions.iter().find(|r| *r == name))
            .ok_or_else(|| UnknownRelease(name.to_owned()))?;
        Ok(Selection {
            requested: Some(name.to_owned()),
            revision: revision.clone(),
        })
    }
}

/// Why a [`ReleaseSource`] could not answer.
#[derive(Debug, thiserror::Error)]
pub enum ReleaseError {
    /// The source could not be read. A later attempt may succeed.
    #[error("the release channels are unavailable")]
    Unavailable(#[source] BoxError),
}

impl Classify for ReleaseError {
    fn class(&self) -> ErrorClass {
        ErrorClass::Transient
    }
}

/// The release channels of a service, for the activator's routing step (AD-059, R5). A service without `spec.release` has
/// none, and its requests keep [`Route::Default`].
pub trait ReleaseSource: Send + Sync {
    /// The channels of `agent`, or `None` when it has no release channels.
    ///
    /// # Errors
    ///
    /// [`ReleaseError`] when the source cannot be read. A service with no channels is `Ok(None)`, never an error.
    fn releases(
        &self,
        agent: &RuntimeId,
    ) -> impl Future<Output = Result<Option<ReleaseMap>, ReleaseError>> + Send;
}

/// A [`ReleaseSource`] that knows no channels: every request is [`Route::Default`], as before R5.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoReleases;

impl ReleaseSource for NoReleases {
    async fn releases(&self, _agent: &RuntimeId) -> Result<Option<ReleaseMap>, ReleaseError> {
        Ok(None)
    }
}

/// A buffered request to an agent, in the neutral terms of HTTP: no `http` crate type crosses the seam.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpstreamRequest {
    /// The method, as sent (`POST`).
    pub method: String,
    /// The path and query, as received, starting with `/`.
    pub path_and_query: String,
    /// Header names (lowercase) and values, in order. The activator has already dropped the hop-by-hop ones.
    pub headers: Vec<(String, String)>,
    /// The whole body.
    pub body: Vec<u8>,
}

/// The body of an agent's answer: byte chunks, in order, as they arrive. An `Err` item ends the answer (the head has been
/// sent by then, so the activator can only end the connection). No HTTP library type appears here (AD-020).
pub type BodyStream = Pin<Box<dyn Stream<Item = Result<Vec<u8>, UpstreamError>> + Send>>;

/// An agent's answer: its head, and its body **as a stream**, so that a streamed answer (SSE, A2A `message:stream`) reaches the
/// caller as it is produced and the activator never holds it whole.
pub struct UpstreamResponse {
    /// The status code.
    pub status: u16,
    /// Header names and values, in order.
    pub headers: Vec<(String, String)>,
    /// The body, chunk by chunk.
    pub body: BodyStream,
}

impl UpstreamResponse {
    /// An answer whose body is already whole: one chunk, or none when `body` is empty.
    pub fn buffered(status: u16, headers: Vec<(String, String)>, body: Vec<u8>) -> Self {
        let chunks: Vec<Result<Vec<u8>, UpstreamError>> = if body.is_empty() {
            Vec::new()
        } else {
            vec![Ok(body)]
        };
        Self {
            status,
            headers,
            body: Box::pin(futures::stream::iter(chunks)),
        }
    }

    /// Read the whole body, for a caller that has no use for a stream (tests, mostly).
    ///
    /// # Errors
    ///
    /// The first error item of the stream.
    pub async fn collect_body(self) -> Result<Vec<u8>, UpstreamError> {
        let mut body = self.body;
        let mut out = Vec::new();
        while let Some(chunk) = body.next().await {
            out.extend(chunk?);
        }
        Ok(out)
    }
}

impl std::fmt::Debug for UpstreamResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpstreamResponse")
            .field("status", &self.status)
            .field("headers", &self.headers)
            .finish_non_exhaustive()
    }
}

/// Why a request could not be forwarded.
#[derive(Debug, thiserror::Error)]
pub enum UpstreamError {
    /// The agent could not be reached or did not answer (the activator answers `502`), **or** its body failed after the head: then
    /// this is the error item of the [`BodyStream`], and the answer ends there (the activator can only end the connection).
    #[error("the agent could not be reached")]
    Unavailable(#[source] BoxError),
}

impl Classify for UpstreamError {
    fn class(&self) -> ErrorClass {
        ErrorClass::Transient
    }
}

/// Forwards one buffered request to an agent that is `Ready` and returns its answer's head and a body stream. **Once per request**: an implementation never retries a
/// request that may have reached the agent, because A2A methods are not idempotent.
pub trait Upstream: Send + Sync {
    /// Send `request` to `agent` by `route` and return its answer.
    ///
    /// # Errors
    ///
    /// [`UpstreamError`] when the agent cannot be reached before it answers. An answer with a 4xx or 5xx status is an `Ok`; a
    /// failure after the head is an `Err` item of the body.
    fn forward(
        &self,
        agent: &RuntimeId,
        route: &Route,
        request: UpstreamRequest,
    ) -> impl Future<Output = Result<UpstreamResponse, UpstreamError>> + Send;
}

/// An agent card as the activator serves it: the bytes the agent published, and their media type. The activator never
/// reads or rewrites them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    /// The `Content-Type` of `bytes` (`application/json`).
    pub content_type: String,
    /// The card, as published.
    pub bytes: Vec<u8>,
}

/// Why a [`CardSource`] could not answer.
#[derive(Debug, thiserror::Error)]
pub enum CardError {
    /// The source could not be read. A later attempt may succeed.
    #[error("the card is unavailable")]
    Unavailable(#[source] BoxError),
}

impl Classify for CardError {
    fn class(&self) -> ErrorClass {
        ErrorClass::Transient
    }
}

/// The card of an agent, readable while the agent sleeps. The registry holds no card body (it lists each agent's card
/// `href`, §21a), so an adapter keeps its own copy of what the agent last served.
///
/// **A card that was never seen is not "no such agent"**: `Ok(None)` makes the activator take the wake path for the card
/// request (wake, forward, [`remember`](Self::remember) the answer) instead of answering `404` (AD-058 amended, AD-087). A card
/// that was seen is answered with no wake.
pub trait CardSource: Send + Sync {
    /// The card of `agent`, or `None` when the source has none.
    ///
    /// # Errors
    ///
    /// [`CardError`] when the source cannot be read. A missing card is `Ok(None)`.
    fn card(
        &self,
        agent: &RuntimeId,
    ) -> impl Future<Output = Result<Option<Card>, CardError>> + Send;

    /// Keep `card`, the answer an agent gave to a card request that went through the wake path (a sleeping agent whose card
    /// the source had never seen), so the next request for it is answered with no wake. The source may refuse what is not a
    /// card, silently: the activator has already answered the caller. The default keeps nothing, which is a source whose cards
    /// come from elsewhere only.
    fn remember(&self, agent: &RuntimeId, card: Card) -> impl Future<Output = ()> + Send {
        let _ = (agent, card);
        async {}
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod release_map_tests {
    use std::collections::BTreeMap;

    use super::{ReleaseMap, UnknownRelease};

    fn map() -> ReleaseMap {
        ReleaseMap::new(
            "production",
            BTreeMap::from([
                ("production".to_owned(), "coder-r1".to_owned()),
                ("staging".to_owned(), "coder-r2".to_owned()),
            ]),
            vec!["coder-r2".to_owned(), "coder-r1".to_owned()],
        )
        .unwrap()
    }

    #[test]
    fn no_name_is_the_default_channel_a_channel_or_a_listed_revision_is_found() {
        let m = map();
        assert_eq!(m.select(None).unwrap().revision, "coder-r1");
        assert_eq!(m.select(None).unwrap().requested, None);
        let s = m.select(Some("staging")).unwrap();
        assert_eq!(
            (s.requested.as_deref(), s.revision.as_str()),
            (Some("staging"), "coder-r2")
        );
        assert_eq!(m.select(Some("coder-r1")).unwrap().revision, "coder-r1");
    }

    #[test]
    fn anything_else_is_unknown_and_never_the_default() {
        assert_eq!(
            map().select(Some("canary")),
            Err(UnknownRelease("canary".to_owned()))
        );
        assert_eq!(map().select(Some("")), Err(UnknownRelease(String::new())));
    }

    #[test]
    fn a_map_that_is_not_whole_is_refused() {
        let channels = BTreeMap::from([("production".to_owned(), "coder-r1".to_owned())]);
        assert!(
            ReleaseMap::new("staging", channels.clone(), vec!["coder-r1".to_owned()]).is_none()
        );
        assert!(ReleaseMap::new("production", channels, vec![]).is_none());
    }
}
