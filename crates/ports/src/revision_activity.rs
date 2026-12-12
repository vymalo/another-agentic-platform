//! `RevisionActivity`: whether a revision still has open runs (AD-059, §10a, slice R4b).
//!
//! Per-revision activity changes per run, so it is a record the agent keeps, not CRD status (AD-016). The drain
//! controller only asks this port. The answer is the agent's: zero open runs for every epoch the revision serves, some
//! open runs, or **no answer**. Only [`Drain::Drained`] lets a revision go. No answer and an error both keep it.

use futures::future::BoxFuture;

use crate::{BoxError, Classify, ErrorClass, RuntimeId};

/// What is known of a revision's open runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drain {
    /// Zero open runs for every epoch the revision serves.
    Drained,
    /// At least one run is open.
    Open {
        /// How many runs are open, over all epochs.
        runs: u64,
    },
    /// Nobody can say. This is not "drained".
    NoAnswer,
}

impl Drain {
    /// Whether the revision may be retired: only a positive answer of zero.
    pub const fn is_drained(&self) -> bool {
        matches!(self, Self::Drained)
    }
}

/// Why the activity of a revision could not be read. A caller keeps the revision.
#[derive(Debug, thiserror::Error)]
pub enum RevisionActivityError {
    /// The source could not be reached or did not answer in time.
    #[error("the activity of the revision is unavailable")]
    Unavailable(#[source] BoxError),
    /// The source answered something this operator does not understand.
    #[error("the activity answer for the revision was malformed: {0}")]
    Invalid(String),
}

impl Classify for RevisionActivityError {
    fn class(&self) -> ErrorClass {
        match self {
            Self::Unavailable(_) => ErrorClass::Transient,
            Self::Invalid(_) => ErrorClass::Invalid,
        }
    }
}

/// Says whether a revision is drained. Object safe, so the controller holds one without a type parameter.
pub trait RevisionActivity: Send + Sync {
    /// Whether the revision workload `revision` (`<service>-r<n>`) has open runs.
    ///
    /// # Errors
    ///
    /// [`RevisionActivityError`] when the source cannot be asked or its answer is not understood. **An error is not
    /// drained**: the caller keeps the revision.
    fn drain_of<'a>(
        &'a self,
        revision: &'a RuntimeId,
    ) -> BoxFuture<'a, Result<Drain, RevisionActivityError>>;
}

/// The production adapter until the agent can answer per revision (the adam-side activity extension is proposed, not
/// built): it never has an answer, so no revision is retired outside tests.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoRevisionActivity;

impl RevisionActivity for NoRevisionActivity {
    fn drain_of<'a>(
        &'a self,
        _revision: &'a RuntimeId,
    ) -> BoxFuture<'a, Result<Drain, RevisionActivityError>> {
        Box::pin(async { Ok(Drain::NoAnswer) })
    }
}
