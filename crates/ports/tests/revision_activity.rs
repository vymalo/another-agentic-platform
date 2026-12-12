//! The revision activity suite fails the sources it is meant to fail: one that calls an unreachable revision drained,
//! one that calls a revision nobody answers for drained, one that answers the same for every revision.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use futures::future::BoxFuture;
use tokio::sync::Mutex;

use aap_ports::testkit::{self, RevisionActivityUnderTest};
use aap_ports::{Drain, NoRevisionActivity, RevisionActivity, RevisionActivityError, RuntimeId};

#[derive(Clone, Copy, PartialEq)]
enum Fault {
    UnreachableIsDrained,
    SilenceIsDrained,
    OneAnswerForEveryone,
}

#[derive(Clone)]
struct Faulty {
    fault: Fault,
    last: Arc<Mutex<Option<Drain>>>,
    broken: Arc<Mutex<Vec<RuntimeId>>>,
    answers: Arc<Mutex<Vec<(RuntimeId, Drain)>>>,
}

fn faulty(fault: Fault) -> Faulty {
    Faulty {
        fault,
        last: Arc::default(),
        broken: Arc::default(),
        answers: Arc::default(),
    }
}

impl RevisionActivity for Faulty {
    fn drain_of<'a>(
        &'a self,
        revision: &'a RuntimeId,
    ) -> BoxFuture<'a, Result<Drain, RevisionActivityError>> {
        Box::pin(async move {
            if self.broken.lock().await.contains(revision) {
                return if self.fault == Fault::UnreachableIsDrained {
                    Ok(Drain::Drained)
                } else {
                    Err(RevisionActivityError::Unavailable("down".into()))
                };
            }
            if self.fault == Fault::OneAnswerForEveryone {
                return Ok((*self.last.lock().await).unwrap_or(Drain::NoAnswer));
            }
            let silent = if self.fault == Fault::SilenceIsDrained {
                Drain::Drained
            } else {
                Drain::NoAnswer
            };
            Ok(self
                .answers
                .lock()
                .await
                .iter()
                .rev()
                .find(|(i, _)| i == revision)
                .map_or(silent, |(_, a)| *a))
        })
    }
}

impl RevisionActivityUnderTest for Faulty {
    async fn set(&self, revision: &RuntimeId, drain: Drain) {
        self.broken.lock().await.retain(|i| i != revision);
        *self.last.lock().await = Some(drain);
        self.answers.lock().await.push((revision.clone(), drain));
    }

    async fn break_source(&self, revision: &RuntimeId) {
        self.broken.lock().await.push(revision.clone());
    }
}

#[tokio::test]
#[should_panic]
async fn a_source_that_calls_an_unreachable_revision_drained_fails_the_suite() {
    testkit::revision_activity::an_unreachable_revision_is_an_error_not_drained(faulty(
        Fault::UnreachableIsDrained,
    ))
    .await;
}

#[tokio::test]
#[should_panic]
async fn a_source_that_calls_silence_drained_fails_the_suite() {
    testkit::revision_activity::a_revision_nobody_answers_for_has_no_answer(faulty(
        Fault::SilenceIsDrained,
    ))
    .await;
}

#[tokio::test]
#[should_panic]
async fn a_source_that_answers_the_same_for_every_revision_fails_the_suite() {
    testkit::revision_activity::revisions_do_not_mix(faulty(Fault::OneAnswerForEveryone)).await;
}

#[tokio::test]
async fn the_production_adapter_has_no_answer_until_the_agent_can_give_one() {
    let got = NoRevisionActivity
        .drain_of(&RuntimeId::new("team", "chat-r1"))
        .await
        .unwrap();
    assert_eq!(got, Drain::NoAnswer);
}
