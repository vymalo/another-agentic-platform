//! The activator (AD-058, slice P3b of [§21a](../../../docs/architecture/README.md)): the small
//! front that stays up while an agent sleeps.
//!
//! * The agent card is answered from a [`CardSource`] with **no wake at all**, so discovery needs no running agent. **One
//!   case amends AD-058 (3)** (AD-087): a sleeping agent whose card was **never seen** (`Ok(None)`) takes the wake path, as any
//!   other request does: it is woken, the request is forwarded, and the answer is kept ([`CardSource::remember`]) and given to
//!   the caller. A card that was seen is answered with no wake, as before.
//! * Any other request is buffered (up to [`Settings::max_body_bytes`], `413` past it), then waits on **one wake per agent**
//!   (single flight: concurrent requests for one agent make one call to the [`Waker`]) and is forwarded **once** through
//!   the [`Upstream`] when the agent is `Ready`.
//! * At the deadline ([`Settings::wake_timeout`], or the `Waker` saying `TimedOut`) the answer is `503` with `Retry-After`.
//!
//! It makes no other decision. **There is no authentication here**: AD-058 gives the activator none, the agent checks
//! the caller's token itself and the request is forwarded with its headers untouched. **The activator is therefore safe
//! only behind a NetworkPolicy that admits only the callers that may reach the agents**; that is a requirement on the chart
//! of ANR-1068, not something this crate can enforce. A forged `Host` header can name any agent in the namespace and wake
//! it, which is bounded here by [`Settings::max_in_flight`] and by the policy, not prevented.
//!
//! **Provisional (ANR-Q135):** which agent a request is for comes from the `Host` header (`<name>.<namespace>`, what a
//! Kubernetes Service name gives, optionally ending in [`Settings::host_suffix`]); the service's name selects the activator for good
//! (AD-059), and a wake is kept per revision. Both labels are DNS-1123 labels. The way an agent is identified is not decided, and every
//! default of [`Settings`] is provisional and set by the deployment.
//!
//! **The deadline is an upper bound.** [`Settings::wake_timeout`] caps every wake; an adapter that knows the agent's own
//! `scaling.wakeTimeout` (5 s to 5 m) answers `TimedOut` at it, sooner. The default is the CRD's maximum, so the router
//! never cuts an agent short below its own value. When the deadline fires the wake future is **dropped**, so a
//! [`Waker::wake`] must be cancel-safe. A wake is not cancelled when its *waiters* go away (asking the operator is
//! idempotent, and the next request would only ask again). A request that joins a wake already running shares the first
//! request's deadline, so it may wait less than `wake_timeout`.
//!
//! **The answer is streamed, the request is buffered.** The agent's body reaches the client chunk by chunk as the [`Upstream`]
//! produces it (SSE, A2A `message:stream`), so the activator never holds an answer whole. The request stays buffered: a wake may
//! have to replay it, and R5 will read its metadata. Time limits: [`Settings::forward_timeout`] covers the wait for the answer's
//! **head** (`504`); [`Settings::stream_idle_timeout`] ends a stream that stops producing chunks; an error in the agent's stream
//! ends it too. In both cases the head has been sent, so the client sees the connection end, and the metrics count it. The
//! `max_in_flight` permit is held until the stream ends or the client goes away.
//!
//! Routing by channel (AD-059, R5a) is a step between the request and [`Upstream::forward`], after the body is read and before
//! any wake. Without a [`ReleaseSource`] every request is [`Route::Default`]; with one, a service that has release channels goes
//! to [`Route::Revision`], and a release it does not know is refused (`400`), never replaced by the default.

#![warn(missing_docs)]

mod echo;
mod metrics;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use aap_ports::{
    Card, CardSource, NoReleases, RELEASE_CHANNELS_URI, RefusedReason, ReleaseSource, Route,
    RuntimeId, Upstream, UpstreamRequest, WakeError, WakeOutcome, Waker,
};
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::header::{CONTENT_LENGTH, CONTENT_TYPE, HOST, RETRY_AFTER};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode};
use axum::response::Response;
use futures::StreamExt;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};

use echo::Echo;

pub use metrics::{ActivatorMetrics, Outcome, StreamEnd, WakeKind};

/// The A2A card's path, and the older name of it, answered without a wake.
pub const DEFAULT_CARD_PATHS: [&str; 2] =
    ["/.well-known/agent-card.json", "/.well-known/agent.json"];

/// What the deployment sets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// The largest request body buffered; a larger one is `413`. A body is held in memory for as long as the wake takes, so
    /// the cap is also the activator's memory bound per waiting request.
    pub max_body_bytes: usize,
    /// The upper bound of a wake, after which the caller is told to retry. The default is 5 m, the largest value the CRD allows
    /// for `scaling.wakeTimeout`, so that the agent's own (sooner) answer is what decides. Provisional.
    pub wake_timeout: Duration,
    /// The longest the agent may take to **start** answering (`Upstream::forward` returning the head); past it the answer is `504`. **After a `504` the agent may still have received
    /// the request and be processing it**: the future is dropped, the request is not recalled. A `POST` is not idempotent, so a
    /// client that retries can run it twice. Provisional.
    pub forward_timeout: Duration,
    /// The longest reading a request body may take; past it the answer is `408`. Provisional.
    pub body_read_timeout: Duration,
    /// The longest a streamed answer may go without a chunk. Past it the stream ends. The head has gone, so no status can say so,
    /// and the truncation shows on the wire only: on idle the client gets a chunked body **with no terminating chunk**; when the
    /// agent errors right after its first chunk the client may get an **empty reply** (the connection closed before the buffered
    /// head was flushed). Both are detectable over HTTP/1.1 chunked; **a close-delimited HTTP/1.0 client cannot detect either**.
    /// An error item of the agent's stream ends it the same way. Each stream is counted once by how it ended
    /// (`aap_activator_stream_ends_total{end="complete"|"idle"|"failed"|"abandoned"}`). Provisional.
    pub stream_idle_timeout: Duration,
    /// An optional bound on a stream's **total** time from the head onward, fixed once and not reset by chunks. `None` (the default)
    /// is off, because a long A2A task can legitimately stream for hours. **Without it, an agent that sends a chunk every less than
    /// `stream_idle_timeout` holds its `max_in_flight` permit and the client's connection with no upper bound**, and on a front shared
    /// by many agents a few such streams can shed everyone else. A shared front should set it, and ANR-1068's chart should give it a
    /// deployment value. When reached the stream ends like an idle one (an error item, the truncation visible on the wire), the permit
    /// is released and `aap_activator_stream_ends_total{end="max_duration"}` counts it. Provisional.
    pub max_stream_duration: Option<Duration>,
    /// How many non-card requests may be held or forwarded at once; past it the answer is `503` with `Retry-After` and no wake
    /// is started. Memory is bounded by this times `max_body_bytes`. Provisional.
    pub max_in_flight: usize,
    /// When set (`.svc.cluster.local`), the `Host` must be `<name>.<namespace>` followed by exactly this, so another suffix is
    /// `400`. When unset, only `<name>.<namespace>` is accepted. A leading `.` is added if missing. Provisional (ANR-Q135).
    pub host_suffix: Option<String>,
    /// The seconds the `Retry-After` header says.
    pub retry_after_secs: u32,
    /// The paths answered from the [`CardSource`], for `GET` and `HEAD`.
    pub card_paths: Vec<String>,
    /// The largest card kept from a card request that took the wake path; a larger answer is `502` (a card is a few kilobytes).
    /// Provisional.
    pub max_card_bytes: usize,
    /// The largest answer, or server-sent event, that is read whole so the release echo (rule 3 of the release-channels
    /// extension) can go into its JSON. A JSON answer over it is `502`; an event over it ends the stream. Only answers of a
    /// released service that was asked for the extension are held. Provisional.
    pub max_echo_bytes: usize,
    /// When set, the only namespace this activator serves: a `Host` that names another is `400`, with no wake and no call to
    /// the Kubernetes API. The `activator` command always sets it (one activator per namespace, ANR-Q135).
    pub namespace: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            max_body_bytes: 1024 * 1024,
            wake_timeout: Duration::from_secs(300),
            forward_timeout: Duration::from_secs(120),
            body_read_timeout: Duration::from_secs(30),
            stream_idle_timeout: Duration::from_secs(120),
            max_stream_duration: None,
            max_in_flight: 256,
            host_suffix: None,
            retry_after_secs: 10,
            card_paths: DEFAULT_CARD_PATHS.iter().map(|p| (*p).to_owned()).collect(),
            max_card_bytes: 1024 * 1024,
            max_echo_bytes: 1024 * 1024,
            namespace: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Flight {
    Ready,
    TimedOut,
    Unavailable,
    Refused(RefusedReason),
}

/// One wake per agent and route: a revision is woken, and waited for, on its own.
type FlightKey = (RuntimeId, Route);

type Flights = tokio::sync::Mutex<HashMap<FlightKey, watch::Receiver<Option<Flight>>>>;

struct Inner<W, U, C, R> {
    waker: Arc<W>,
    upstream: U,
    cards: C,
    releases: R,
    settings: Settings,
    permits: Arc<Semaphore>,
    flights: Arc<Flights>,
    metrics: Arc<ActivatorMetrics>,
}

/// The activator over its ports. `R` is the [`ReleaseSource`]; without one ([`NoReleases`]) every request is routed to the
/// agent's one workload.
pub struct Activator<W, U, C, R = NoReleases> {
    inner: Arc<Inner<W, U, C, R>>,
}

impl<W, U, C, R> Clone for Activator<W, U, C, R> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<W, U, C> Activator<W, U, C>
where
    W: Waker + 'static,
    U: Upstream + 'static,
    C: CardSource + 'static,
{
    /// An activator that wakes through `waker`, forwards through `upstream` and answers cards from `cards`. It knows no
    /// release channels: use [`with_releases`](Self::with_releases) for that.
    pub fn new(waker: W, upstream: U, cards: C, settings: Settings) -> Self {
        Self::with_releases(waker, upstream, cards, NoReleases, settings)
    }
}

impl<W, U, C, R> Activator<W, U, C, R>
where
    W: Waker + 'static,
    U: Upstream + 'static,
    C: CardSource + 'static,
    R: ReleaseSource + 'static,
{
    /// [`new`](Self::new) with the release channels of the services in `releases` (AD-059, R5): a request for a service that
    /// has them is routed to the workload of the revision it names, or of the default channel.
    pub fn with_releases(
        waker: W,
        upstream: U,
        cards: C,
        releases: R,
        mut settings: Settings,
    ) -> Self {
        if let Some(sfx) = settings.host_suffix.as_mut()
            && !sfx.starts_with('.')
        {
            sfx.insert(0, '.');
        }
        let permits = Arc::new(Semaphore::new(settings.max_in_flight));
        Self {
            inner: Arc::new(Inner {
                waker: Arc::new(waker),
                upstream,
                cards,
                releases,
                settings,
                permits,
                flights: Arc::default(),
                metrics: Arc::default(),
            }),
        }
    }

    /// The counters, for the binary's metrics listener.
    pub fn metrics(&self) -> Arc<ActivatorMetrics> {
        Arc::clone(&self.inner.metrics)
    }

    /// The router: every path is the activator's, there is no other route.
    pub fn router(&self) -> Router {
        Router::new()
            .fallback(handle::<W, U, C, R>)
            .with_state(self.clone())
    }

    /// Where a request for `agent` goes (AD-059, R5). A service with no release channels keeps [`Route::Default`]. One that
    /// has them goes to the revision of the channel the request names, in the message metadata under the extension's URI
    /// and only when the `A2A-Extensions` header activates it, or to the default channel's revision. A release that is
    /// neither a channel nor a listed revision is refused, never replaced by the default (the extension, *Resolution*).
    async fn route(
        &self,
        agent: &RuntimeId,
        path: &str,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Result<(Route, Option<Echo>), Box<(Response, Outcome)>> {
        let s = &self.inner.settings;
        let map = match self.inner.releases.releases(agent).await {
            Ok(None) => return Ok((Route::Default, None)),
            Ok(Some(map)) => map,
            // Not knowing the channels is not a licence to pick one: the caller retries.
            Err(_) => {
                return Err(Box::new((
                    reply(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "releases_unavailable",
                        Some(s.retry_after_secs),
                    ),
                    Outcome::ReleasesUnavailable,
                )));
            }
        };
        let activated = headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("a2a-extensions"))
            .flat_map(|(_, v)| v.split(','))
            .any(|u| u.trim() == RELEASE_CHANNELS_URI);
        let requested = if activated {
            match requested_release(body) {
                Ok(r) => r,
                Err(()) => {
                    return Err(Box::new((
                        reply(StatusCode::BAD_REQUEST, "bad_release", None),
                        Outcome::BadRelease,
                    )));
                }
            }
        } else {
            None
        };
        match map.select(requested.as_deref()) {
            Ok(selection) => {
                // Rule 3: the answer says what was asked and which revision served, when the caller activated the extension and
                // the request starts a task.
                let echo = (activated && echo::starts_task(path, body)).then(|| Echo {
                    requested: selection.requested,
                    revision: selection.revision.clone(),
                });
                Ok((Route::Revision(selection.revision), echo))
            }
            Err(aap_ports::UnknownRelease(name)) => {
                // The value is the caller's: JSON-escaped, and cut so the answer stays small.
                let name: String = name.chars().take(128).collect();
                let body = serde_json::json!({ "error": "unknown_release", "release": name });
                let mut r = Response::new(Body::from(body.to_string()));
                *r.status_mut() = StatusCode::BAD_REQUEST;
                r.headers_mut()
                    .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
                Err(Box::new((r, Outcome::UnknownRelease)))
            }
        }
    }

    /// The card with the release-channels params of `agent`, when it has release channels (rule of *Discovery*). A service with
    /// none gets its card as it is. Not knowing the channels is `503`, as in routing: a card that hid them would send a client
    /// to the default channel without saying so.
    async fn decorated(
        &self,
        agent: &RuntimeId,
        card: Vec<u8>,
    ) -> Result<Vec<u8>, Box<(Response, Outcome)>> {
        match self.inner.releases.releases(agent).await {
            Ok(None) => Ok(card),
            Ok(Some(map)) => Ok(echo::card_with_params(&card, agent.name(), &map)),
            Err(_) => Err(Box::new((
                reply(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "releases_unavailable",
                    Some(self.inner.settings.retry_after_secs),
                ),
                Outcome::ReleasesUnavailable,
            ))),
        }
    }

    /// Wait for the wake of `agent` for `route`, making the call to the `Waker` only if no one has. A wake is kept per revision.
    async fn wake(&self, agent: &RuntimeId, route: &Route) -> Flight {
        let key: FlightKey = (agent.clone(), route.clone());
        let mut rx = {
            let mut flights = self.inner.flights.lock().await;
            if let Some(rx) = flights.get(&key) {
                self.inner.metrics.wake(WakeKind::Shared);
                rx.clone()
            } else {
                self.inner.metrics.wake(WakeKind::Started);
                let (tx, rx) = watch::channel(None);
                flights.insert(key.clone(), rx.clone());
                let inner = Arc::clone(&self.inner);
                let agent = agent.clone();
                let route = route.clone();
                // The wake runs on a task of its own, and a second task waits for it: a panic in the `Waker` comes back
                // as a `JoinError` there, so the entry is removed whatever happened (no `Drop` to do it, which could not
                // await the lock).
                let work = tokio::spawn({
                    let inner = Arc::clone(&inner);
                    let agent = agent.clone();
                    let route = route.clone();
                    async move {
                        tokio::time::timeout(
                            inner.settings.wake_timeout,
                            inner.waker.wake_route(&agent, &route),
                        )
                        .await
                    }
                });
                tokio::spawn(async move {
                    let flight = match work.await {
                        Ok(Ok(Ok(WakeOutcome::Ready))) => Flight::Ready,
                        Ok(Ok(Ok(WakeOutcome::TimedOut)) | Err(_)) => Flight::TimedOut,
                        Ok(Ok(Err(WakeError::Unavailable(_)))) | Err(_) => Flight::Unavailable,
                        Ok(Ok(Err(WakeError::Refused(why)))) => Flight::Refused(why),
                    };
                    // The entry goes first, so a request that arrives after the answer makes a wake of its own; a
                    // request that joined before it reads the value from its receiver.
                    inner.flights.lock().await.remove(&key);
                    let _ = tx.send(Some(flight));
                });
                rx
            }
        };
        match rx.wait_for(Option::is_some).await {
            Ok(v) => v.clone().unwrap_or(Flight::Unavailable),
            // The task ended without an answer (a panic): the caller is told to retry.
            Err(_) => Flight::Unavailable,
        }
    }
}

fn reply(status: StatusCode, reason: &'static str, retry_after: Option<u32>) -> Response {
    let mut r = Response::new(Body::from(format!("{{\"error\":\"{reason}\"}}")));
    *r.status_mut() = status;
    r.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    if let Some(s) = retry_after {
        r.headers_mut().insert(RETRY_AFTER, HeaderValue::from(s));
    }
    r
}

/// The release a request names: `message.metadata.<extension URI>.release`, as a bare message or inside JSON-RPC `params`.
/// `Ok(None)` is a body that names none (or is not JSON: the agent refuses it, as it would without the front). `Err` is a
/// `release` that is there and is not a string.
fn requested_release(body: &[u8]) -> Result<Option<String>, ()> {
    let Ok(doc) = serde_json::from_slice::<serde_json::Value>(body) else {
        return Ok(None);
    };
    let message = doc
        .get("message")
        .or_else(|| doc.pointer("/params/message"));
    match message
        .and_then(|m| m.pointer("/metadata"))
        .and_then(|m| m.get(RELEASE_CHANNELS_URI))
        .and_then(|e| e.get("release"))
    {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(r)) => Ok(Some(r.clone())),
        Some(_) => Err(()),
    }
}

/// A DNS-1123 label: lowercase alphanumerics and `-`, not starting or ending with `-`, at most 63 characters.
fn dns_label(l: &str) -> bool {
    !l.is_empty()
        && l.len() <= 63
        && !l.starts_with('-')
        && !l.ends_with('-')
        && l.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// `<name>.<namespace>` followed by exactly `suffix` (or by nothing when there is none), with an optional port. Anything else
/// names no agent: a further label, another suffix, an upper-case or malformed label.
fn agent_from_host(host: &str, suffix: Option<&str>) -> Option<RuntimeId> {
    // Host names are case-insensitive (RFC 9110 §7.2) and may end in the root dot: both are normalised before the DNS-1123
    // rules, which stay as strict as they were (one trailing dot only; an upper-case suffix setting is lower-cased too).
    let host = host.to_ascii_lowercase();
    let suffix = suffix.map(str::to_ascii_lowercase);
    let suffix = suffix.as_deref();
    let host = host.as_str();
    let host = host.rsplit_once(':').map_or(host, |(h, p)| {
        if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) {
            h
        } else {
            host
        }
    });
    let host = host.strip_suffix('.').unwrap_or(host);
    let rest = match suffix {
        Some(sfx) => host.strip_suffix(sfx)?,
        None => host,
    };
    let (name, scope) = rest.split_once('.')?;
    (dns_label(name) && dns_label(scope)).then(|| RuntimeId::new(scope, name))
}

/// The headers that describe one connection, not the message (RFC 9110 §7.6.1): dropped in both directions, with every
/// header the `Connection` header names.
const HOP_BY_HOP: [&str; 8] = [
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

fn strip_hop_by_hop(headers: &[(String, String)]) -> Vec<(String, String)> {
    // Names are compared in lower case: hyper lower-cases a request's, but an `Upstream` adapter hands back whatever case the
    // agent wrote, and header names are case-insensitive (RFC 9110 §5.1). The tokens `Connection` names are trimmed and
    // lower-cased for the same reason.
    let named: Vec<String> = headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("connection"))
        .flat_map(|(_, v)| v.split(',').map(|t| t.trim().to_ascii_lowercase()))
        .filter(|t| !t.is_empty())
        .collect();
    headers
        .iter()
        .filter(|(k, _)| {
            let k = k.to_ascii_lowercase();
            !HOP_BY_HOP.contains(&k.as_str()) && !named.contains(&k)
        })
        .cloned()
        .collect()
}

async fn handle<W, U, C, R>(State(a): State<Activator<W, U, C, R>>, request: Request) -> Response
where
    W: Waker + 'static,
    U: Upstream + 'static,
    C: CardSource + 'static,
    R: ReleaseSource + 'static,
{
    let (response, outcome) = serve(&a, request).await;
    a.inner.metrics.request(outcome);
    response
}

async fn serve<W, U, C, R>(a: &Activator<W, U, C, R>, request: Request) -> (Response, Outcome)
where
    W: Waker + 'static,
    U: Upstream + 'static,
    C: CardSource + 'static,
    R: ReleaseSource + 'static,
{
    let s = &a.inner.settings;
    let Some(agent) = request
        .headers()
        .get(HOST)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| agent_from_host(h, s.host_suffix.as_deref()))
    else {
        return (
            reply(StatusCode::BAD_REQUEST, "no_agent", None),
            Outcome::BadRequest,
        );
    };

    if s.namespace.as_deref().is_some_and(|ns| ns != agent.scope()) {
        return (
            reply(StatusCode::BAD_REQUEST, "no_agent", None),
            Outcome::BadRequest,
        );
    }

    let is_card = matches!(*request.method(), Method::GET | Method::HEAD)
        && s.card_paths.iter().any(|p| p == request.uri().path());
    // A card never seen takes the wake path (AD-087); only a `GET`'s answer is a card to keep.
    let mut keep_card = false;
    if is_card {
        match a.inner.cards.card(&agent).await {
            Ok(Some(card)) => {
                let bytes = match a.decorated(&agent, card.bytes).await {
                    Ok(b) => b,
                    Err(refused) => return *refused,
                };
                let mut r = Response::new(if request.method() == Method::HEAD {
                    Body::empty()
                } else {
                    Body::from(bytes)
                });
                if let Ok(v) = HeaderValue::from_str(&card.content_type) {
                    r.headers_mut().insert(CONTENT_TYPE, v);
                }
                return (r, Outcome::Card);
            }
            Ok(None) => keep_card = *request.method() == Method::GET,
            Err(_) => {
                return (
                    reply(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "card_unavailable",
                        Some(s.retry_after_secs),
                    ),
                    Outcome::CardUnavailable,
                );
            }
        }
    }

    // A request that declares a body over the cap is refused before anything is held or woken.
    let declared = match declared_length(request.headers()) {
        Ok(n) => n,
        Err(()) => {
            return (
                reply(StatusCode::BAD_REQUEST, "bad_content_length", None),
                Outcome::BadRequest,
            );
        }
    };
    if declared.is_some_and(|n| n > s.max_body_bytes as u64) {
        return (
            reply(StatusCode::PAYLOAD_TOO_LARGE, "body_too_large", None),
            Outcome::TooLarge,
        );
    }

    // Past the limit nothing is buffered and no wake is started, so a flood of forged hosts cannot start wakes or hold memory.
    let Ok(permit) = Arc::clone(&a.inner.permits).try_acquire_owned() else {
        return (
            reply(
                StatusCode::SERVICE_UNAVAILABLE,
                "busy",
                Some(s.retry_after_secs),
            ),
            Outcome::Shed,
        );
    };

    let (parts, body) = request.into_parts();
    let mut headers = Vec::with_capacity(parts.headers.len());
    for (k, v) in &parts.headers {
        let Ok(v) = v.to_str() else {
            return (
                reply(StatusCode::BAD_REQUEST, "bad_header", None),
                Outcome::BadRequest,
            );
        };
        headers.push((k.as_str().to_owned(), v.to_owned()));
    }
    let body = match read_body(body, s.max_body_bytes, s.body_read_timeout).await {
        Ok(b) => b,
        Err(BodyFail::TooLarge) => {
            return (
                reply(StatusCode::PAYLOAD_TOO_LARGE, "body_too_large", None),
                Outcome::TooLarge,
            );
        }
        Err(BodyFail::Timeout) => {
            return (
                reply(StatusCode::REQUEST_TIMEOUT, "body_timeout", None),
                Outcome::BodyTimeout,
            );
        }
        Err(BodyFail::Unreadable) => {
            return (
                reply(StatusCode::BAD_REQUEST, "body_unreadable", None),
                Outcome::BadRequest,
            );
        }
    };

    // Before any wake: a refused release must not start one.
    let path = parts.uri.path().to_owned();
    let (route, echo) = match a.route(&agent, &path, &headers, &body).await {
        Ok(routed) => routed,
        Err(refused) => return *refused,
    };

    match a.wake(&agent, &route).await {
        Flight::Ready => {}
        Flight::TimedOut => {
            return (
                reply(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "wake_timeout",
                    Some(s.retry_after_secs),
                ),
                Outcome::WakeTimeout,
            );
        }
        Flight::Unavailable => {
            return (
                reply(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "wake_unavailable",
                    Some(s.retry_after_secs),
                ),
                Outcome::WakeFailed,
            );
        }
        // Neither is worth a retry: an unknown agent is not there, a suspended one is a person's choice (AD-058).
        Flight::Refused(RefusedReason::Suspended) => {
            return (
                reply(StatusCode::CONFLICT, "agent_suspended", None),
                Outcome::WakeFailed,
            );
        }
        Flight::Refused(RefusedReason::Unknown) => {
            return (
                reply(StatusCode::NOT_FOUND, "agent_unknown", None),
                Outcome::WakeFailed,
            );
        }
        // A reason added to the `#[non_exhaustive]` enum later: refused, and not worth a retry, but not known to be "unknown".
        // `409 agent_refused` says that and claims nothing else.
        Flight::Refused(_) => {
            return (
                reply(StatusCode::CONFLICT, "agent_refused", None),
                Outcome::WakeFailed,
            );
        }
    }

    let forwarded = UpstreamRequest {
        method: parts.method.as_str().to_owned(),
        path_and_query: parts
            .uri
            .path_and_query()
            .map_or_else(|| "/".to_owned(), |p| p.as_str().to_owned()),
        headers: strip_hop_by_hop(&headers),
        body: body.to_vec(),
    };
    match tokio::time::timeout(
        s.forward_timeout,
        a.inner.upstream.forward(&agent, &route, forwarded),
    )
    .await
    {
        Err(_) => (
            reply(StatusCode::GATEWAY_TIMEOUT, "upstream_timeout", None),
            Outcome::UpstreamTimeout,
        ),
        Ok(Ok(answer)) => {
            // A status that is not a valid HTTP status is the agent's fault and the caller's `502`.
            let Ok(status) = StatusCode::from_u16(answer.status) else {
                return (
                    reply(StatusCode::BAD_GATEWAY, "upstream_invalid_status", None),
                    Outcome::UpstreamFailed,
                );
            };
            let content_type = answer
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
                .map(|(_, v)| v.clone());
            let stream = guarded(
                answer.body,
                s.stream_idle_timeout,
                s.max_stream_duration,
                permit,
                Arc::clone(&a.inner.metrics),
            );
            let kind = echo::kind_of(content_type.as_deref());
            let mut r = if let (Some(e), true, true) =
                (&echo, status.is_success(), kind != echo::Kind::Other)
            {
                if kind == echo::Kind::Json {
                    let Some(bytes) = collect_card(stream, s.max_echo_bytes).await else {
                        return (
                            reply(StatusCode::BAD_GATEWAY, "upstream_invalid_answer", None),
                            Outcome::UpstreamFailed,
                        );
                    };
                    Response::new(Body::from(echo::echo_json(&bytes, e)))
                } else {
                    Response::new(Body::from_stream(echo::echo_events(
                        stream,
                        e.clone(),
                        s.max_echo_bytes,
                    )))
                }
            } else if keep_card && status == StatusCode::OK {
                // The card is read whole (within its cap) so it can be kept, and then given to the caller.
                let Some(bytes) = collect_card(stream, s.max_card_bytes).await else {
                    return (
                        reply(StatusCode::BAD_GATEWAY, "upstream_invalid_card", None),
                        Outcome::UpstreamFailed,
                    );
                };
                // What is kept is the agent's own card; the params are the control plane's and move with the channels.
                let seen = bytes.to_vec();
                let bytes = match a.decorated(&agent, seen.clone()).await {
                    Ok(b) => axum::body::Bytes::from(b),
                    Err(refused) => return *refused,
                };
                a.inner
                    .cards
                    .remember(
                        &agent,
                        Card {
                            content_type: content_type
                                .unwrap_or_else(|| "application/json".to_owned()),
                            bytes: seen,
                        },
                    )
                    .await;
                Response::new(Body::from(bytes))
            } else {
                Response::new(Body::from_stream(stream))
            };
            *r.status_mut() = status;
            for (k, v) in strip_hop_by_hop(&answer.headers) {
                // No length is promised: the body is streamed, so the server chooses chunked encoding. An upstream's own length
                // would be a second, and perhaps wrong, one.
                if k.eq_ignore_ascii_case("content-length") {
                    continue;
                }
                if let (Ok(k), Ok(v)) = (HeaderName::try_from(k), HeaderValue::try_from(v)) {
                    r.headers_mut().append(k, v);
                }
            }
            (r, Outcome::Forwarded)
        }
        Ok(Err(_)) => (
            reply(StatusCode::BAD_GATEWAY, "upstream_unavailable", None),
            Outcome::UpstreamFailed,
        ),
    }
}

/// The whole answer of a card request, or `None` when it is longer than `cap` or its stream ends in an error.
async fn collect_card(
    stream: impl futures::Stream<Item = Result<axum::body::Bytes, StreamEnded>> + Send,
    cap: usize,
) -> Option<axum::body::Bytes> {
    let mut stream = std::pin::pin!(stream);
    let mut whole: Vec<u8> = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.ok()?;
        if whole.len().saturating_add(chunk.len()) > cap {
            return None;
        }
        whole.extend_from_slice(&chunk);
    }
    Some(axum::body::Bytes::from(whole))
}

/// The declared body length, read as RFC 9110 §8.6 has it: every `Content-Length` field and every element of a comma-separated
/// list is digits only (so no `+`, `-` or inner space), leading zeros are fine, and they must all be the same number, or the
/// request is ambiguous and refused. A number too large for `u64` is read as `u64::MAX`, which is over any cap.
fn declared_length(headers: &axum::http::HeaderMap) -> Result<Option<u64>, ()> {
    let mut found: Option<u64> = None;
    for value in headers.get_all(CONTENT_LENGTH) {
        let text = value.to_str().map_err(|_| ())?;
        for element in text.split(',') {
            let element = element.trim_matches(|c| c == ' ' || c == '\t');
            if element.is_empty() || !element.bytes().all(|b| b.is_ascii_digit()) {
                return Err(());
            }
            let n = element.parse::<u64>().unwrap_or(u64::MAX);
            match found {
                Some(prev) if prev != n => return Err(()),
                _ => found = Some(n),
            }
        }
    }
    Ok(found)
}

/// The end of a streamed answer that did not finish: the head has gone, so the only thing left is to end the connection, which is
/// what an `Err` item of a body does. The text names the reason and nothing the agent said.
#[derive(Debug)]
struct StreamEnded(&'static str);

impl std::fmt::Display for StreamEnded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for StreamEnded {}

/// The agent's body, chunk by chunk, to the client. It ends the stream (an `Err` item, so the connection ends) when no chunk comes
/// within `idle` or the agent's stream fails, and counts either. **The `max_in_flight` permit lives in this stream's state**: it
/// is released when the stream ends or when the client goes away and the response body, and with it this stream, is dropped.
fn guarded(
    body: aap_ports::BodyStream,
    idle: Duration,
    max_total: Option<Duration>,
    permit: OwnedSemaphorePermit,
    metrics: Arc<ActivatorMetrics>,
) -> impl futures::Stream<Item = Result<axum::body::Bytes, StreamEnded>> + Send + 'static {
    let ending = Ending {
        metrics,
        done: false,
    };
    // One deadline, fixed when the stream starts (the head has just been returned) and never moved by a chunk.
    let deadline = max_total.map(|d| tokio::time::Instant::now() + d);
    futures::stream::unfold(Some((body, permit, ending)), move |state| async move {
        let (mut body, permit, ending) = state?;
        let now = tokio::time::Instant::now();
        let wait = match deadline {
            Some(d) => idle.min(d.saturating_duration_since(now)),
            None => idle,
        };
        match tokio::time::timeout(wait, body.next()).await {
            Err(_) => {
                if deadline.is_some_and(|d| tokio::time::Instant::now() >= d) {
                    ending.finish(StreamEnd::MaxDuration);
                    Some((Err(StreamEnded("stream max duration")), None))
                } else {
                    ending.finish(StreamEnd::Idle);
                    Some((Err(StreamEnded("stream idle")), None))
                }
            }
            Ok(None) => {
                ending.finish(StreamEnd::Complete);
                None
            }
            Ok(Some(Ok(chunk))) => Some((
                Ok(axum::body::Bytes::from(chunk)),
                Some((body, permit, ending)),
            )),
            Ok(Some(Err(_))) => {
                ending.finish(StreamEnd::Failed);
                Some((Err(StreamEnded("stream failed")), None))
            }
        }
    })
}

/// Counts how a stream ended. If it is dropped without [`finish`](Self::finish), the client went away first (or never started to
/// read), which is `abandoned`: dropping the response body drops the stream and with it this guard.
struct Ending {
    metrics: Arc<ActivatorMetrics>,
    done: bool,
}

impl Ending {
    fn finish(mut self, end: StreamEnd) {
        self.done = true;
        self.metrics.stream_end(end);
    }
}

impl Drop for Ending {
    fn drop(&mut self) {
        if !self.done {
            self.metrics.stream_end(StreamEnd::Abandoned);
        }
    }
}

enum BodyFail {
    TooLarge,
    Timeout,
    Unreadable,
}

/// Read a whole body of at most `cap` bytes within `timeout`. This is the fallback for a body with no `Content-Length`
/// (chunked): the declared case is refused earlier.
async fn read_body(
    body: Body,
    cap: usize,
    timeout: Duration,
) -> Result<axum::body::Bytes, BodyFail> {
    match tokio::time::timeout(timeout, to_bytes(body, cap)).await {
        Err(_) => Err(BodyFail::Timeout),
        Ok(Ok(b)) => Ok(b),
        Ok(Err(e)) => {
            // `to_bytes` reports a length-limit error as a boxed `LengthLimitError` whose Display is "length limit exceeded"; the
            // only other failure is the peer going away mid-body. There is no direct dependency to downcast with, so the text is
            // matched, and `a_body_over_the_cap_with_no_content_length_is_413` pins it: if axum changes the text that test fails.
            let too_large = std::error::Error::source(&e)
                .is_some_and(|s| s.to_string().contains("length limit"));
            Err(if too_large {
                BodyFail::TooLarge
            } else {
                BodyFail::Unreadable
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_names_the_agent() {
        let id = |ns: &str, n: &str| Some(RuntimeId::new(ns, n));
        assert_eq!(agent_from_host("coder.team-a", None), id("team-a", "coder"));
        assert_eq!(
            agent_from_host("coder.team-a:8080", None),
            id("team-a", "coder")
        );
        assert_eq!(
            agent_from_host("coder.team-a.svc", None),
            None,
            "no further label without a suffix"
        );
        assert_eq!(agent_from_host("localhost", None), None);
        // Case and one root dot are normalised; anything else that was refused still is.
        assert_eq!(agent_from_host("Coder.TEAM-a", None), id("team-a", "coder"));
        assert_eq!(
            agent_from_host("coder.team-a.", None),
            id("team-a", "coder")
        );
        assert_eq!(agent_from_host("coder.team-a..", None), None);
        assert_eq!(agent_from_host("coder_x.team-a", None), None);
        assert_eq!(agent_from_host(".team-a", None), None);
        assert_eq!(agent_from_host("a b.c", None), None);
        assert_eq!(agent_from_host("-a.b", None), None);
        assert_eq!(agent_from_host("a-.b", None), None);
        assert_eq!(
            agent_from_host(&format!("{}.b", "a".repeat(64)), None),
            None
        );
        assert_eq!(
            agent_from_host(&format!("{}.b", "a".repeat(63)), None).map(|_| ()),
            Some(())
        );
    }

    #[test]
    fn a_suffix_is_matched_exactly() {
        let sfx = Some(".svc.cluster.local");
        let id = Some(RuntimeId::new("team-a", "coder"));
        assert_eq!(agent_from_host("coder.team-a.svc.cluster.local", sfx), id);
        assert_eq!(
            agent_from_host("coder.team-a.svc.cluster.local:8080", sfx),
            id
        );
        assert_eq!(agent_from_host("coder.team-a.evil.example", sfx), None);
        assert_eq!(agent_from_host("coder.team-a", sfx), None);
        assert_eq!(
            agent_from_host("x.coder.team-a.svc.cluster.local", sfx),
            None
        );
        assert_eq!(
            agent_from_host("coder.team-a.svc.cluster.local.evil.example", sfx),
            None
        );
    }

    #[test]
    fn hop_by_hop_headers_and_those_named_by_connection_are_dropped() {
        let h = |k: &str, v: &str| (k.to_owned(), v.to_owned());
        let got = strip_hop_by_hop(&[
            h("connection", "x-private, keep-alive"),
            h("x-private", "1"),
            h("keep-alive", "timeout=5"),
            h("transfer-encoding", "chunked"),
            h("authorization", "Bearer t"),
        ]);
        assert_eq!(got, vec![h("authorization", "Bearer t")]);
    }
}
