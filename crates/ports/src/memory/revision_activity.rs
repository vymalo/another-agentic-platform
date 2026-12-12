//! `MemoryRevisionActivity`: a [`RevisionActivity`] that answers what a test scripted.

use std::collections::BTreeMap;
use std::sync::Arc;

use futures::future::BoxFuture;

use super::Cell;
use crate::testkit::RevisionActivityUnderTest;
use crate::{Drain, RevisionActivity, RevisionActivityError, RuntimeId};

#[derive(Default)]
struct State {
    answers: BTreeMap<RuntimeId, Drain>,
    broken: BTreeMap<RuntimeId, ()>,
    asked: Vec<RuntimeId>,
}

/// A scripted [`RevisionActivity`]. A revision with no script has no answer; one marked broken is unreachable.
/// Cheap to clone: every clone is a handle on the same script.
#[derive(Clone, Default)]
pub struct MemoryRevisionActivity {
    state: Arc<Cell<State>>,
}

impl MemoryRevisionActivity {
    /// No revision has an answer.
    pub fn new() -> Self {
        Self::default()
    }

    /// `revision` answers `drain` from now on, and is reachable.
    pub fn set(&self, revision: &RuntimeId, drain: Drain) {
        self.state.with(|s| {
            s.broken.remove(revision);
            s.answers.insert(revision.clone(), drain);
        });
    }

    /// `revision` cannot be reached until the next [`set`](Self::set).
    pub fn break_source(&self, revision: &RuntimeId) {
        self.state.with(|s| s.broken.insert(revision.clone(), ()));
    }

    /// The revisions asked, in order, one entry per call.
    pub fn asked(&self) -> Vec<RuntimeId> {
        self.state.with(|s| s.asked.clone())
    }
}

impl RevisionActivity for MemoryRevisionActivity {
    fn drain_of<'a>(
        &'a self,
        revision: &'a RuntimeId,
    ) -> BoxFuture<'a, Result<Drain, RevisionActivityError>> {
        Box::pin(async move {
            self.state.with(|s| {
                s.asked.push(revision.clone());
                if s.broken.contains_key(revision) {
                    return Err(RevisionActivityError::Unavailable(
                        "scripted: unreachable".into(),
                    ));
                }
                Ok(s.answers.get(revision).copied().unwrap_or(Drain::NoAnswer))
            })
        })
    }
}

impl RevisionActivityUnderTest for MemoryRevisionActivity {
    async fn set(&self, revision: &RuntimeId, drain: Drain) {
        Self::set(self, revision, drain);
    }

    async fn break_source(&self, revision: &RuntimeId) {
        Self::break_source(self, revision);
    }
}
