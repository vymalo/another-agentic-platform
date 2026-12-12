//! One counter in the Prometheus text format, in the style of the Platform API's (`aap-platform-api`, `metrics.rs`): no client
//! library. **Every label value is one of [`Outcome`]'s words**, chosen here and never taken from a request, so the series are
//! bounded and no agent name, path or header can reach them.

use std::sync::atomic::{AtomicU64, Ordering};

/// The name of the series.
pub const REQUESTS: &str = "aap_activator_requests_total";
/// The name of the stream-end series.
pub const STREAM_ENDS: &str = "aap_activator_stream_ends_total";
/// The name of the wake series.
pub const WAKES: &str = "aap_activator_wakes_total";

/// How a request ended: the closed set of the `outcome` label.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Outcome {
    /// The card was answered from the source (no wake).
    Card,
    /// The card source could not be read.
    CardUnavailable,
    /// Forwarded and answered.
    Forwarded,
    /// The agent could not be reached once awake, or answered an invalid status.
    UpstreamFailed,
    /// The agent did not answer within `forward_timeout`.
    UpstreamTimeout,
    /// The body was not read within `body_read_timeout`.
    BodyTimeout,
    /// Over `max_in_flight`: refused with no wake.
    Shed,
    /// The wake ended `TimedOut` or hit the activator's deadline.
    WakeTimeout,
    /// The wake failed or was refused.
    WakeFailed,
    /// The body was over the cap.
    TooLarge,
    /// The request named no agent or could not be forwarded as it was.
    BadRequest,
    /// The request named a release that is neither a channel nor a revision of the service (R5b). Refused with no wake.
    UnknownRelease,
    /// The request named its release in a way that could not be read (R5b). Refused with no wake.
    BadRelease,
    /// The service's release channels could not be read, so no channel was picked (R5b). Refused with no wake.
    ReleasesUnavailable,
}

impl Outcome {
    /// Every outcome, in declaration order (which is the `Ord` order).
    const ALL: [Self; 14] = [
        Self::Card,
        Self::CardUnavailable,
        Self::Forwarded,
        Self::UpstreamFailed,
        Self::UpstreamTimeout,
        Self::BodyTimeout,
        Self::Shed,
        Self::WakeTimeout,
        Self::WakeFailed,
        Self::TooLarge,
        Self::BadRequest,
        Self::UnknownRelease,
        Self::BadRelease,
        Self::ReleasesUnavailable,
    ];

    /// The label word.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Card => "card",
            Self::CardUnavailable => "card_unavailable",
            Self::Forwarded => "forwarded",
            Self::UpstreamFailed => "upstream_failed",
            Self::UpstreamTimeout => "upstream_timeout",
            Self::BodyTimeout => "body_timeout",
            Self::Shed => "shed",
            Self::WakeTimeout => "wake_timeout",
            Self::WakeFailed => "wake_failed",
            Self::TooLarge => "too_large",
            Self::BadRequest => "bad_request",
            Self::UnknownRelease => "unknown_release",
            Self::BadRelease => "bad_release",
            Self::ReleasesUnavailable => "releases_unavailable",
        }
    }
}

/// How a streamed answer ended: the closed set of the `end` label. Each stream is counted once, by how it ended; the request
/// itself is counted once as `forwarded`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum StreamEnd {
    /// The agent's stream finished.
    Complete,
    /// No chunk came within `stream_idle_timeout`.
    Idle,
    /// The agent's stream produced an error item.
    Failed,
    /// The stream reached `max_stream_duration`.
    MaxDuration,
    /// The client went away (the response body was dropped) before any of the above.
    Abandoned,
}

impl StreamEnd {
    /// Every end, in declaration order (which is the `Ord` order).
    const ALL: [Self; 5] = [
        Self::Complete,
        Self::Idle,
        Self::Failed,
        Self::MaxDuration,
        Self::Abandoned,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Idle => "idle",
            Self::Failed => "failed",
            Self::MaxDuration => "max_duration",
            Self::Abandoned => "abandoned",
        }
    }
}

/// How a wake call began: by this request (`started`), or by joining one in flight (`shared`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum WakeKind {
    /// This request made the call to the `Waker`.
    Started,
    /// This request waited on a call already made.
    Shared,
}

impl WakeKind {
    /// Every kind, in declaration order (which is the `Ord` order).
    const ALL: [Self; 2] = [Self::Started, Self::Shared];
}

/// The counters. Share it in an `Arc`. Each series is a fixed array of atomics indexed by the closed enum, so a count is
/// taken from synchronous code (a `Drop`, a stream's end) with no lock of any kind.
#[derive(Debug, Default)]
pub struct ActivatorMetrics {
    requests: [AtomicU64; 14],
    wakes: [AtomicU64; 2],
    ends: [AtomicU64; 5],
}

fn bump(slot: &AtomicU64) {
    slot.fetch_add(1, Ordering::Relaxed);
}

fn index<T: Copy + PartialEq>(all: &[T], one: T) -> usize {
    all.iter().position(|x| *x == one).unwrap_or(0)
}

impl ActivatorMetrics {
    pub(crate) fn request(&self, outcome: Outcome) {
        bump(&self.requests[index(&Outcome::ALL, outcome)]);
    }

    pub(crate) fn stream_end(&self, end: StreamEnd) {
        bump(&self.ends[index(&StreamEnd::ALL, end)]);
    }

    /// The count of streams that ended `end`.
    pub fn stream_ends(&self, end: StreamEnd) -> u64 {
        self.ends[index(&StreamEnd::ALL, end)].load(Ordering::Relaxed)
    }

    pub(crate) fn wake(&self, kind: WakeKind) {
        bump(&self.wakes[index(&WakeKind::ALL, kind)]);
    }

    /// The count of one outcome.
    pub fn requests(&self, outcome: Outcome) -> u64 {
        self.requests[index(&Outcome::ALL, outcome)].load(Ordering::Relaxed)
    }

    /// The exposition text. A series that never counted is not written.
    pub fn render(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "# HELP {REQUESTS} Requests of the activator, by outcome.\n# TYPE {REQUESTS} counter\n"
        ));
        for (o, n) in Outcome::ALL.iter().zip(&self.requests) {
            let n = n.load(Ordering::Relaxed);
            if n > 0 {
                out.push_str(&format!("{REQUESTS}{{outcome=\"{}\"}} {n}\n", o.label()));
            }
        }
        out.push_str(&format!(
            "# HELP {STREAM_ENDS} Streamed answers, by how they ended.\n# TYPE {STREAM_ENDS} counter\n"
        ));
        for (e, n) in StreamEnd::ALL.iter().zip(&self.ends) {
            let n = n.load(Ordering::Relaxed);
            if n > 0 {
                out.push_str(&format!("{STREAM_ENDS}{{end=\"{}\"}} {n}\n", e.label()));
            }
        }
        out.push_str(&format!(
            "# HELP {WAKES} Waiting requests, by whether they made the wake call or shared one.\n# TYPE {WAKES} counter\n"
        ));
        for (k, n) in WakeKind::ALL.iter().zip(&self.wakes) {
            let n = n.load(Ordering::Relaxed);
            if n > 0 {
                let word = match k {
                    WakeKind::Started => "started",
                    WakeKind::Shared => "shared",
                };
                out.push_str(&format!("{WAKES}{{kind=\"{word}\"}} {n}\n"));
            }
        }
        out
    }
}
