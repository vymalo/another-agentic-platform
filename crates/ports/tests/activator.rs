//! The activator's three suites fail the fakes they are meant to fail. Every case of every suite has at least one
//! deliberately broken implementation here, and `#[should_panic]` shows the suite sees it.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::sync::Arc;

use tokio::sync::Mutex;

use aap_ports::testkit::{self, CardsUnderTest, UpstreamUnderTest, WakerUnderTest};
use aap_ports::{
    Card, CardError, CardSource, RefusedReason, Route, RuntimeId, Upstream, UpstreamError,
    UpstreamRequest, UpstreamResponse, WakeError, WakeOutcome, Waker,
};

// ---------------------------------------------------------------------------------------------------------- Waker

#[derive(Clone, Copy, PartialEq)]
enum WakeFault {
    Sound,
    ReadyWhenTimedOut,
    ErrOnGiveUp,
    ReadyWhenUnreachable,
    OneAnswerForEveryAgent,
    FailsTheSecondWake,
    RefusalLosesItsReason,
    RefusalIsRetryable,
}

#[derive(Clone, Copy)]
enum Script {
    Ready,
    TimedOut,
    Fail,
    Refuse(RefusedReason),
}

#[derive(Clone)]
struct FaultyWaker {
    fault: WakeFault,
    scripts: Arc<Mutex<BTreeMap<RuntimeId, Script>>>,
    last: Arc<Mutex<Option<Script>>>,
    calls: Arc<Mutex<BTreeMap<RuntimeId, u32>>>,
}

fn waker(fault: WakeFault) -> FaultyWaker {
    FaultyWaker {
        fault,
        scripts: Arc::default(),
        last: Arc::default(),
        calls: Arc::default(),
    }
}

impl FaultyWaker {
    async fn set(&self, agent: &RuntimeId, s: Script) {
        self.scripts.lock().await.insert(agent.clone(), s);
        *self.last.lock().await = Some(s);
    }
}

impl Waker for FaultyWaker {
    async fn wake(&self, agent: &RuntimeId) -> Result<WakeOutcome, WakeError> {
        let n = {
            let mut c = self.calls.lock().await;
            let n = c.entry(agent.clone()).or_default();
            *n += 1;
            *n
        };
        if self.fault == WakeFault::FailsTheSecondWake && n >= 2 {
            return Err(WakeError::Unavailable("second".into()));
        }
        let script = if self.fault == WakeFault::OneAnswerForEveryAgent {
            *self.last.lock().await
        } else {
            self.scripts.lock().await.get(agent).copied()
        }
        .unwrap_or(Script::Ready);
        match script {
            Script::Ready => Ok(WakeOutcome::Ready),
            Script::TimedOut if self.fault == WakeFault::ReadyWhenTimedOut => {
                Ok(WakeOutcome::Ready)
            }
            Script::TimedOut if self.fault == WakeFault::ErrOnGiveUp => {
                Err(WakeError::Unavailable("gave up".into()))
            }
            Script::TimedOut => Ok(WakeOutcome::TimedOut),
            Script::Fail if self.fault == WakeFault::ReadyWhenUnreachable => Ok(WakeOutcome::Ready),
            Script::Fail => Err(WakeError::Unavailable("down".into())),
            Script::Refuse(_) if self.fault == WakeFault::RefusalLosesItsReason => {
                Err(WakeError::Refused(RefusedReason::Unknown))
            }
            Script::Refuse(_) if self.fault == WakeFault::RefusalIsRetryable => {
                Err(WakeError::Unavailable("refused".into()))
            }
            Script::Refuse(why) => Err(WakeError::Refused(why)),
        }
    }
}

impl WakerUnderTest for FaultyWaker {
    async fn script_ready(&self, agent: &RuntimeId) {
        self.set(agent, Script::Ready).await;
    }
    async fn script_timed_out(&self, agent: &RuntimeId) {
        self.set(agent, Script::TimedOut).await;
    }
    async fn script_failure(&self, agent: &RuntimeId) {
        self.set(agent, Script::Fail).await;
    }
    async fn script_refuse(&self, agent: &RuntimeId, why: RefusedReason) {
        self.set(agent, Script::Refuse(why)).await;
    }
}

#[tokio::test]
#[should_panic(expected = "left: Ready")]
async fn a_waker_that_reports_ready_for_a_give_up_fails_the_suite() {
    testkit::activator::a_wake_that_gives_up_is_timed_out_not_an_error(waker(
        WakeFault::ReadyWhenTimedOut,
    ))
    .await;
}

#[tokio::test]
#[should_panic(expected = "gave up")]
async fn a_waker_that_errs_on_a_give_up_fails_the_suite() {
    testkit::activator::a_wake_that_gives_up_is_timed_out_not_an_error(waker(
        WakeFault::ErrOnGiveUp,
    ))
    .await;
}

#[tokio::test]
#[should_panic(expected = "on an `Ok` value: Ready")]
async fn a_waker_that_is_ready_when_the_operator_is_unreachable_fails_the_suite() {
    testkit::activator::an_unreachable_operator_is_a_transient_error(waker(
        WakeFault::ReadyWhenUnreachable,
    ))
    .await;
}

#[tokio::test]
#[should_panic(expected = "w.wake(&one).await.is_err()")]
async fn a_waker_with_one_answer_for_every_agent_fails_the_suite() {
    testkit::activator::agents_do_not_mix(waker(WakeFault::OneAnswerForEveryAgent)).await;
}

#[tokio::test]
#[should_panic(expected = "Unavailable(\"second\")")]
async fn a_waker_that_fails_the_second_wake_fails_the_suite() {
    testkit::activator::waking_an_agent_that_is_awake_is_ready_and_repeatable(waker(
        WakeFault::FailsTheSecondWake,
    ))
    .await;
}

#[tokio::test]
#[should_panic(expected = "Refused(Unknown)")]
async fn a_waker_that_loses_the_refusal_reason_fails_the_suite() {
    testkit::activator::a_refusal_carries_its_reason_and_is_not_retryable(waker(
        WakeFault::RefusalLosesItsReason,
    ))
    .await;
}

#[tokio::test]
#[should_panic(expected = "Unavailable(\"refused\")")]
async fn a_waker_that_makes_a_refusal_retryable_fails_the_suite() {
    testkit::activator::a_refusal_carries_its_reason_and_is_not_retryable(waker(
        WakeFault::RefusalIsRetryable,
    ))
    .await;
}

// -------------------------------------------------------------------------------------------------------- Upstream

#[derive(Clone, Copy, PartialEq)]
enum UpFault {
    Sound,
    DropsAHeader,
    DropsTheBody,
    ErrsOnA4xx,
    DuplicatesTheForward,
    OkWhenUnreachable,
    AltersTheAnswer,
    ReordersTheChunks,
    DropsAChunk,
    FailureBecomesACleanEnd,
}

type Answer = (u16, Vec<(String, String)>, Vec<Vec<u8>>);

#[derive(Clone)]
struct FaultyUpstream {
    fault: UpFault,
    answer: Arc<Mutex<Option<Answer>>>,
    then_fail: Arc<Mutex<bool>>,
    broken: Arc<Mutex<bool>>,
    seen: Arc<Mutex<Vec<(RuntimeId, UpstreamRequest)>>>,
}

fn upstream(fault: UpFault) -> FaultyUpstream {
    FaultyUpstream {
        fault,
        answer: Arc::default(),
        then_fail: Arc::default(),
        broken: Arc::default(),
        seen: Arc::default(),
    }
}

impl Upstream for FaultyUpstream {
    async fn forward(
        &self,
        agent: &RuntimeId,
        _route: &Route,
        mut request: UpstreamRequest,
    ) -> Result<UpstreamResponse, UpstreamError> {
        match self.fault {
            UpFault::DropsAHeader => {
                request.headers.pop();
            }
            UpFault::DropsTheBody => request.body.clear(),
            _ => {}
        }
        {
            let mut seen = self.seen.lock().await;
            seen.push((agent.clone(), request.clone()));
            if self.fault == UpFault::DuplicatesTheForward {
                seen.push((agent.clone(), request));
            }
        }
        if *self.broken.lock().await {
            return if self.fault == UpFault::OkWhenUnreachable {
                Ok(UpstreamResponse::buffered(200, vec![], b"ok".to_vec()))
            } else {
                Err(UpstreamError::Unavailable("down".into()))
            };
        }
        let (status, headers, mut chunks) = self
            .answer
            .lock()
            .await
            .clone()
            .unwrap_or_else(|| (200, vec![], vec![b"ok".to_vec()]));
        if self.fault == UpFault::ErrsOnA4xx && status >= 400 {
            return Err(UpstreamError::Unavailable("4xx".into()));
        }
        match self.fault {
            UpFault::AltersTheAnswer => chunks.push(vec![b'!']),
            UpFault::ReordersTheChunks => chunks.reverse(),
            UpFault::DropsAChunk => {
                chunks.pop();
            }
            _ => {}
        }
        let mut items: Vec<Result<Vec<u8>, UpstreamError>> = chunks.into_iter().map(Ok).collect();
        if *self.then_fail.lock().await && self.fault != UpFault::FailureBecomesACleanEnd {
            items.push(Err(UpstreamError::Unavailable("stream failed".into())));
        }
        Ok(UpstreamResponse {
            status,
            headers,
            body: Box::pin(futures::stream::iter(items)),
        })
    }
}

impl UpstreamUnderTest for FaultyUpstream {
    async fn answer(&self, status: u16, headers: Vec<(String, String)>, chunks: Vec<Vec<u8>>) {
        *self.answer.lock().await = Some((status, headers, chunks));
    }
    async fn answer_then_fail(
        &self,
        status: u16,
        headers: Vec<(String, String)>,
        chunks: Vec<Vec<u8>>,
    ) {
        *self.answer.lock().await = Some((status, headers, chunks));
        *self.then_fail.lock().await = true;
    }
    async fn break_upstream(&self) {
        *self.broken.lock().await = true;
    }
    async fn received(&self) -> Vec<(RuntimeId, UpstreamRequest)> {
        self.seen.lock().await.clone()
    }
}

#[tokio::test]
#[should_panic(expected = "headers: [(\"content-type\", \"application/json\")], body: [123")]
async fn an_upstream_that_drops_a_header_fails_the_suite() {
    testkit::activator::the_request_reaches_the_agent_unchanged(upstream(UpFault::DropsAHeader))
        .await;
}

#[tokio::test]
#[should_panic(expected = "body: [] })]")]
async fn an_upstream_that_drops_the_body_fails_the_suite() {
    testkit::activator::the_request_reaches_the_agent_unchanged(upstream(UpFault::DropsTheBody))
        .await;
}

#[tokio::test]
#[should_panic(expected = "Unavailable(\"4xx\")")]
async fn an_upstream_that_turns_a_4xx_into_an_error_fails_the_suite() {
    testkit::activator::the_answer_comes_back_unchanged_whatever_its_status(upstream(
        UpFault::ErrsOnA4xx,
    ))
    .await;
}

#[tokio::test]
#[should_panic(expected = "the body arrives unchanged")]
async fn an_upstream_that_alters_the_answer_fails_the_suite() {
    testkit::activator::the_answer_comes_back_unchanged_whatever_its_status(upstream(
        UpFault::AltersTheAnswer,
    ))
    .await;
}

#[tokio::test]
#[should_panic(expected = "a chunk is lost")]
async fn an_upstream_that_drops_a_chunk_fails_the_suite() {
    testkit::activator::the_chunks_of_the_body_arrive_in_order_and_all_of_them(upstream(
        UpFault::DropsAChunk,
    ))
    .await;
}

#[tokio::test]
#[should_panic(expected = "a chunk is lost")]
async fn an_upstream_that_reorders_the_chunks_fails_the_suite() {
    testkit::activator::the_chunks_of_the_body_arrive_in_order_and_all_of_them(upstream(
        UpFault::ReordersTheChunks,
    ))
    .await;
}

#[tokio::test]
#[should_panic(expected = "the failure is an error item, not a clean end")]
async fn an_upstream_that_turns_a_stream_failure_into_a_clean_end_fails_the_suite() {
    testkit::activator::a_failure_after_the_head_is_an_error_item_after_the_chunks_before_it(
        upstream(UpFault::FailureBecomesACleanEnd),
    )
    .await;
}

#[tokio::test]
#[should_panic(expected = "left: 4")]
async fn an_upstream_that_duplicates_a_forward_fails_the_suite() {
    testkit::activator::each_call_is_one_forward(upstream(UpFault::DuplicatesTheForward)).await;
}

#[tokio::test]
#[should_panic(expected = "on an `Ok` value: UpstreamResponse")]
async fn an_upstream_that_is_ok_when_unreachable_fails_the_suite() {
    testkit::activator::an_unreachable_agent_is_a_transient_error(upstream(
        UpFault::OkWhenUnreachable,
    ))
    .await;
}

// ---------------------------------------------------------------------------------------------------------- Cards

#[derive(Clone, Copy, PartialEq)]
enum CardFault {
    Sound,
    MutatesTheBytes,
    MutatesTheContentType,
    ErrsForAMissingCard,
    OneCardForEveryAgent,
    NeverErrors,
    NeverRecovers,
    NeverRemembers,
}

#[derive(Clone)]
struct FaultyCards {
    fault: CardFault,
    cards: Arc<Mutex<BTreeMap<RuntimeId, Card>>>,
    last: Arc<Mutex<Option<Card>>>,
    broken: Arc<Mutex<bool>>,
    ever_broken: Arc<Mutex<bool>>,
}

fn cards(fault: CardFault) -> FaultyCards {
    FaultyCards {
        fault,
        cards: Arc::default(),
        last: Arc::default(),
        broken: Arc::default(),
        ever_broken: Arc::default(),
    }
}

impl CardSource for FaultyCards {
    async fn card(&self, agent: &RuntimeId) -> Result<Option<Card>, CardError> {
        if *self.broken.lock().await && self.fault != CardFault::NeverErrors {
            return Err(CardError::Unavailable("down".into()));
        }
        if *self.ever_broken.lock().await && self.fault == CardFault::NeverRecovers {
            return Err(CardError::Unavailable("still down".into()));
        }
        let found = if self.fault == CardFault::OneCardForEveryAgent {
            self.last.lock().await.clone()
        } else {
            self.cards.lock().await.get(agent).cloned()
        };
        match found {
            None if self.fault == CardFault::ErrsForAMissingCard => {
                Err(CardError::Unavailable("missing".into()))
            }
            None => Ok(None),
            Some(mut c) => {
                match self.fault {
                    CardFault::MutatesTheBytes => c.bytes.reverse(),
                    CardFault::MutatesTheContentType => c.content_type.push_str("; charset=x"),
                    _ => {}
                }
                Ok(Some(c))
            }
        }
    }
    async fn remember(&self, agent: &RuntimeId, card: Card) {
        if self.remembers() {
            *self.last.lock().await = Some(card.clone());
            self.cards.lock().await.insert(agent.clone(), card);
        }
    }
}

impl FaultyCards {
    fn remembers(&self) -> bool {
        self.fault != CardFault::NeverRemembers
    }
}

impl CardsUnderTest for FaultyCards {
    async fn put(&self, agent: &RuntimeId, card: Card) {
        *self.last.lock().await = Some(card.clone());
        self.cards.lock().await.insert(agent.clone(), card);
    }
    async fn break_source(&self) {
        *self.broken.lock().await = true;
        *self.ever_broken.lock().await = true;
    }
    async fn mend(&self) {
        *self.broken.lock().await = false;
    }
}

#[tokio::test]
#[should_panic(expected = "bytes: [125, 34, 120")]
async fn a_card_source_that_mutates_the_bytes_fails_the_suite() {
    testkit::activator::a_card_is_served_as_published(cards(CardFault::MutatesTheBytes)).await;
}

#[tokio::test]
#[should_panic(expected = "charset=x")]
async fn a_card_source_that_mutates_the_content_type_fails_the_suite() {
    testkit::activator::a_card_is_served_as_published(cards(CardFault::MutatesTheContentType))
        .await;
}

#[tokio::test]
#[should_panic(expected = "Unavailable(\"missing\")")]
async fn a_card_source_that_errs_for_a_missing_card_fails_the_suite() {
    testkit::activator::an_agent_with_no_card_is_none_not_an_error(cards(
        CardFault::ErrsForAMissingCard,
    ))
    .await;
}

#[tokio::test]
#[should_panic(expected = "right: None")]
async fn a_card_source_with_one_card_for_every_agent_fails_the_suite() {
    testkit::activator::cards_do_not_mix(cards(CardFault::OneCardForEveryAgent)).await;
}

#[tokio::test]
#[should_panic(expected = "on an `Ok` value: Some(Card")]
async fn a_card_source_that_never_errors_fails_the_suite() {
    testkit::activator::an_unreadable_source_is_an_error_then_recovers(cards(
        CardFault::NeverErrors,
    ))
    .await;
}

#[tokio::test]
#[should_panic(expected = "still down")]
async fn a_card_source_that_never_recovers_fails_the_suite() {
    testkit::activator::an_unreadable_source_is_an_error_then_recovers(cards(
        CardFault::NeverRecovers,
    ))
    .await;
}

#[tokio::test]
#[should_panic(expected = "the card the wake path brought is kept")]
async fn a_card_source_that_forgets_what_it_is_told_to_remember_fails_the_suite() {
    testkit::activator::a_remembered_card_is_served_by_the_next_call(cards(
        CardFault::NeverRemembers,
    ))
    .await;
}

// The controls: the same fakes with no fault pass every case, so each `should_panic` above is the fault's doing.

#[tokio::test]
async fn the_sound_waker_passes_every_case() {
    use testkit::activator as t;
    let w = || waker(WakeFault::Sound);
    t::a_scripted_wake_ends_ready(w()).await;
    t::waking_an_agent_that_is_awake_is_ready_and_repeatable(w()).await;
    t::a_wake_that_gives_up_is_timed_out_not_an_error(w()).await;
    t::an_unreachable_operator_is_a_transient_error(w()).await;
    t::a_refusal_carries_its_reason_and_is_not_retryable(w()).await;
    t::agents_do_not_mix(w()).await;
}

#[tokio::test]
async fn the_sound_upstream_passes_every_case() {
    use testkit::activator as t;
    let u = || upstream(UpFault::Sound);
    t::the_request_reaches_the_agent_unchanged(u()).await;
    t::the_answer_comes_back_unchanged_whatever_its_status(u()).await;
    t::the_chunks_of_the_body_arrive_in_order_and_all_of_them(u()).await;
    t::a_failure_after_the_head_is_an_error_item_after_the_chunks_before_it(u()).await;
    t::each_call_is_one_forward(u()).await;
    t::an_unreachable_agent_is_a_transient_error(u()).await;
}

#[tokio::test]
async fn the_sound_card_source_passes_every_case() {
    use testkit::activator as t;
    let c = || cards(CardFault::Sound);
    t::a_card_is_served_as_published(c()).await;
    t::an_agent_with_no_card_is_none_not_an_error(c()).await;
    t::cards_do_not_mix(c()).await;
    t::a_remembered_card_is_served_by_the_next_call(c()).await;
    t::an_unreadable_source_is_an_error_then_recovers(c()).await;
}
