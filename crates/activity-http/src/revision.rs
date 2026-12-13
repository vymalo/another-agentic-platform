//! The HTTP [`RevisionActivity`] (AD-059, R4b): asks the Service of a revision `<service>-r<n>` for
//! `GET /internal/activity/revision` (the `revision-activity/v1` answer of the agent) and says whether the revision is
//! drained.
//!
//! **A false "drained" deletes a workload under live runs**, so only one answer says it: status `200`, the right
//! `extension`, and `openRuns` the whole number `0`. A missing `openRuns` is [`Drain::NoAnswer`]. Everything else (a
//! refusal, a 5xx, a timeout, a redirect, a wrong `extension`, a body that is not what the contract says) is an error,
//! and the caller keeps the revision.

use std::fmt;
use std::time::Duration;

use aap_ports::{ActivityError, Drain, RevisionActivity, RevisionActivityError, RuntimeId};
use futures::future::BoxFuture;

use crate::HttpActivity;

/// The `extension` member the answer must carry: it names the contract the reader checked (*unverified* until adam-rs#962
/// is released: read from its description on 2026-12-13, not from a deployed agent).
pub const REVISION_ACTIVITY_EXTENSION: &str =
    "https://agents.vymalo.com/a2a/extensions/revision-activity/v1";

/// The path of the route, after the activity route's own address.
const SUFFIX: &str = "/revision";

/// A [`RevisionActivity`] over HTTP. It shares the client (no proxy, no redirect), the timeout and the bearer source of
/// the [`HttpActivity`] it is made from, so the activity token (never the A2A token) is the one sent. Cheap to clone.
#[derive(Clone)]
pub struct HttpRevisionActivity {
    source: HttpActivity,
}

impl fmt::Debug for HttpRevisionActivity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpRevisionActivity")
            .finish_non_exhaustive()
    }
}

impl HttpRevisionActivity {
    /// A source that asks `<the address `activity` asks>/revision`: for [`HttpActivity::in_cluster`] that is
    /// `http://<service>-r<n>.<namespace>.svc:<port>/internal/activity/revision`, the Service the platform already makes
    /// for a revision workload (`RuntimeId::name` is `<service>-r<n>`).
    #[must_use]
    pub fn new(activity: &HttpActivity) -> Self {
        Self {
            source: activity.clone(),
        }
    }

    /// The address of the revision's route.
    #[must_use]
    pub fn url_of(&self, revision: &RuntimeId) -> String {
        format!(
            "{}{SUFFIX}",
            self.source.url_of(revision).trim_end_matches('/')
        )
    }
}

impl RevisionActivity for HttpRevisionActivity {
    fn drain_of<'a>(
        &'a self,
        revision: &'a RuntimeId,
    ) -> BoxFuture<'a, Result<Drain, RevisionActivityError>> {
        Box::pin(async move {
            let body = self
                .source
                .fetch(self.url_of(revision), None::<Duration>)
                .await
                .map_err(error_of)?;
            parse(&body)
        })
    }
}

/// An error of the shared fetch, as the port's: a refusal is not drained and not malformed, it is a source that could not
/// be asked (the token may be rotated and the next pass may succeed).
fn error_of(e: ActivityError) -> RevisionActivityError {
    match e {
        ActivityError::Unavailable { source, .. } => RevisionActivityError::Unavailable(source),
        e @ ActivityError::Refused { .. } => RevisionActivityError::Unavailable(Box::new(e)),
        ActivityError::Invalid(why) => RevisionActivityError::Invalid(why),
    }
}

/// `{"extension": <URI>, "replayEpoch": 3, "minReplayEpoch": 2, "openRuns": 2}`. `openRuns` is a whole number, or absent
/// when the agent cannot count; the epochs are not read (the count already covers them).
fn parse(body: &[u8]) -> Result<Drain, RevisionActivityError> {
    let invalid = |why: &str| RevisionActivityError::Invalid(why.to_owned());
    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| invalid("the answer is not JSON"))?;
    // The check comes first: an answer that is not this contract's says nothing about drain, whatever `openRuns` holds.
    if value.get("extension").and_then(serde_json::Value::as_str)
        != Some(REVISION_ACTIVITY_EXTENSION)
    {
        return Err(invalid(
            "`extension` is missing or is not revision-activity/v1",
        ));
    }
    match value.get("openRuns") {
        None => Ok(Drain::NoAnswer),
        Some(n) => match n.as_u64() {
            Some(0) => Ok(Drain::Drained),
            Some(runs) => Ok(Drain::Open { runs }),
            // `null`, a string, a negative number or a fraction: never read as zero.
            None => Err(invalid("`openRuns` is not a whole number")),
        },
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn body(open_runs: &str) -> Vec<u8> {
        format!(
            "{{\"extension\":\"{REVISION_ACTIVITY_EXTENSION}\",\"replayEpoch\":3,\"minReplayEpoch\":2{open_runs}}}"
        )
        .into_bytes()
    }

    #[test]
    fn only_a_whole_zero_is_drained() {
        assert_eq!(parse(&body(",\"openRuns\":0")).unwrap(), Drain::Drained);
        assert_eq!(
            parse(&body(",\"openRuns\":2")).unwrap(),
            Drain::Open { runs: 2 }
        );
        assert_eq!(parse(&body("")).unwrap(), Drain::NoAnswer);
        for bad in ["null", "\"0\"", "0.0", "-0", "-1", "false", "[]", "1e0"] {
            assert!(
                parse(&body(&format!(",\"openRuns\":{bad}"))).is_err(),
                "{bad} must not be read"
            );
        }
    }

    #[test]
    fn the_address_is_the_revisions_own_service() {
        let activity = HttpActivity::in_cluster(8081, Duration::from_secs(3), None).unwrap();
        assert_eq!(
            HttpRevisionActivity::new(&activity).url_of(&RuntimeId::new("agents", "coder-r2")),
            "http://coder-r2.agents.svc:8081/internal/activity/revision"
        );
    }
}
