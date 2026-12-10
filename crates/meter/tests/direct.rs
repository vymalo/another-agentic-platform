//! The pod-minute meter driven directly (ANR-673, AD-069), at times of each case's own choosing: `Meter::pass` and
//! `Meter::close_vanished` over the in-memory sink, accounts and tombstone store, with no operator and no API server.
//! What the operator's wiring does with it (the pods read, the leader gate, the `ConfigMap` store) is
//! `aap-controller`'s `tests/meter.rs`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use aap_meter::{MemoryCounters, Meter, MeterConfig, erase_accounts, erase_sink, metering, metric};
use aap_usage::{
    AccountSource, AccountUnavailable, MemoryAccounts, MemoryUsageSink, PodKind, PodMinuteEvent,
    PodRef, UsageError, UsageSink, event_id,
};
use metering::PodFacts;
use serde_json::{Value, json};

const NS: &str = "team";
const KEY: &str = "node-type";

/// A sink or a source that the case keeps a handle on while the operator owns the other.
struct Shared<T>(Arc<T>);
impl<T: UsageSink> UsageSink for Shared<T> {
    async fn send(&self, e: PodMinuteEvent) -> Result<(), UsageError> {
        self.0.send(e).await
    }
    fn outcomes(&self) -> Option<Vec<aap_usage::Outcome>> {
        self.0.outcomes()
    }
}
impl<T: AccountSource> AccountSource for Shared<T> {
    async fn account(&self, p: &PodRef) -> Result<Option<String>, AccountUnavailable> {
        self.0.account(p).await
    }
}

/// The annotation that carries a run pod's full id (ANR-1160).
const RUN_ID: &str = "adam.vymalo.com/run-id";

/// adam-rs's `adam-env-kubernetes` `names::run_hash` (at `e8809b4d`), copied for the fixtures: the label a coder
/// puts on a run pod is this hash of the run id, never the id.
fn run_hash(run: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(run.as_bytes())
        .iter()
        .take(6)
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn config() -> MeterConfig {
    MeterConfig {
        source: "meter-test".to_owned(),
        node_type_label_key: Some(KEY.to_owned()),
        period: Duration::from_millis(20),
        ..MeterConfig::default()
    }
}

struct Direct {
    sink: Arc<MemoryUsageSink>,
    accounts: Arc<MemoryAccounts>,
    metrics: Arc<MemoryCounters>,
    meter: Meter,
}

fn direct(configure: impl FnOnce(&mut MeterConfig)) -> Direct {
    let sink = Arc::new(MemoryUsageSink::new());
    let accounts = Arc::new(MemoryAccounts::new());
    accounts.set_run("coder", "run-1", "acct-1");
    let metrics = Arc::new(MemoryCounters::new());
    let mut cfg = config();
    cfg.skew_secs = 0;
    configure(&mut cfg);
    let meter = Meter::new(
        erase_sink(Shared(sink.clone())),
        erase_accounts(Shared(accounts.clone())),
        cfg,
        metrics.clone(),
    );
    Direct {
        sink,
        accounts,
        metrics,
        meter,
    }
}

/// Makes `pod` a pod of the run `run`, as the coder labels and annotates it.
fn set_run(pod: &mut PodFacts, run: &str) {
    pod.labels
        .insert("adam.vymalo.com/run".into(), run_hash(run));
    pod.annotations.insert(RUN_ID.into(), run.into());
}

fn affinity(values: &[&str]) -> Value {
    json!({ "requiredDuringSchedulingIgnoredDuringExecution": { "nodeSelectorTerms": [
        { "matchExpressions": [{ "key": KEY, "operator": "In", "values": values }] }
    ]}})
}

/// A run pod's facts, Running since `start`.
fn facts(uid: &str, start: i64) -> PodFacts {
    let labels = [
        ("app.kubernetes.io/managed-by", "adam-coder"),
        ("app.kubernetes.io/component", "run"),
        ("app.kubernetes.io/name", "coder-run"),
    ];
    let mut labels: std::collections::BTreeMap<String, String> = labels
        .iter()
        .map(|(k, v)| ((*k).into(), (*v).into()))
        .collect();
    labels.insert("adam.vymalo.com/run".into(), run_hash("run-1"));
    PodFacts {
        namespace: NS.into(),
        uid: uid.into(),
        labels,
        annotations: [
            ("agents.vymalo.com/size-weight".to_owned(), "1".to_owned()),
            (RUN_ID.to_owned(), "run-1".to_owned()),
        ]
        .into(),
        phase: "Running".into(),
        started_at: Some(start),
        has_container_status: true,
        node_affinity: Some(affinity(&["big"])),
        ..PodFacts::default()
    }
}

fn minutes_of(d: &Direct, uid: &str) -> Vec<u64> {
    d.sink
        .taken()
        .iter()
        .filter(|e| e.event_id == event_id(uid, e.minute))
        .map(|e| e.minute)
        .collect()
}

#[tokio::test]
async fn a_pod_that_vanishes_is_closed_through_the_minute_it_was_last_seen_running() {
    let d = direct(|_| {});
    let pod = facts("uid-1", 600); // minute 10
    d.meter.pass(std::slice::from_ref(&pod), 1_000).await; // minute 16: 10..=15 are over
    assert_eq!(minutes_of(&d, "uid-1"), (10..16).collect::<Vec<_>>());
    d.meter.pass(&[pod], 1_100).await; // seen Running in minute 18 (second 1100); 16 and 17 are over
    assert_eq!(minutes_of(&d, "uid-1"), (10..18).collect::<Vec<_>>());
    // Gone from a complete listing, at 1_300 (minute 21): closed through minute 18, the one it was last seen in.
    let n = d.meter.close_vanished(&Default::default(), 1_300).await;
    assert_eq!(n, 1);
    assert_eq!(minutes_of(&d, "uid-1"), (10..19).collect::<Vec<_>>());
    // Closed once: nothing more, however often it is asked.
    assert_eq!(d.meter.close_vanished(&Default::default(), 1_400).await, 0);
    d.meter.pass(&[], 1_500).await;
    assert_eq!(minutes_of(&d, "uid-1"), (10..19).collect::<Vec<_>>());
}

#[tokio::test]
async fn a_vanished_pod_whose_last_minute_is_not_over_waits_for_it() {
    let d = direct(|_| {});
    d.meter.pass(&[facts("uid-1", 600)], 1_100).await; // last seen in minute 18
    // Vanished at 1_110, still inside minute 18: that minute is not over, so it is not billed yet.
    assert_eq!(d.meter.close_vanished(&Default::default(), 1_110).await, 0);
    assert_eq!(minutes_of(&d, "uid-1").last(), Some(&17));
    // Once it is over, it is.
    assert_eq!(d.meter.close_vanished(&Default::default(), 1_141).await, 1);
    assert_eq!(minutes_of(&d, "uid-1").last(), Some(&18));
}

#[tokio::test]
async fn a_pod_still_listed_is_not_closed() {
    let d = direct(|_| {});
    let pod = facts("uid-1", 600);
    d.meter.pass(std::slice::from_ref(&pod), 1_100).await;
    let listed = ["uid-1".to_owned()].into_iter().collect();
    assert_eq!(d.meter.close_vanished(&listed, 1_300).await, 0);
    assert_eq!(minutes_of(&d, "uid-1").last(), Some(&17));
}

#[tokio::test]
async fn a_terminating_pod_is_not_billed_into_the_minute_its_grace_ends_in() {
    let d = direct(|c| c.skew_secs = 5);
    let mut pod = facts("uid-1", 120); // minute 2
    pod.deleted_at = Some(270); // the grace ends in minute 4
    d.meter.pass(&[pod.clone()], 200).await; // minute 3 is under way
    assert_eq!(minutes_of(&d, "uid-1"), vec![2]);
    d.meter.pass(&[pod.clone()], 250).await; // minute 4 is under way, the grace end is still ahead
    assert_eq!(minutes_of(&d, "uid-1"), vec![2, 3]);
    d.meter.pass(&[pod], 400).await; // the grace end has passed: it ended in minute 4
    assert_eq!(minutes_of(&d, "uid-1"), vec![2, 3, 4]);
}

#[tokio::test]
async fn a_run_pod_is_asked_for_by_its_run_id_annotation_and_never_by_its_hash_label() {
    // ANR-1160: the coder labels a run pod with the 12-digit hash of the run id and annotates it with the id; the
    // broker binds the id, so the meter asks by the annotation and sends it on the line.
    let id = "0f3c2a9e-1b7d-8e4a-9c21-6d5b7a8e9f10";
    let d = direct(|_| {});
    d.accounts.set_run("coder", id, "acct-id");
    // A source that also knew the hash would hand it out: it must never be asked for it.
    d.accounts.set_run("coder", &run_hash(id), "acct-hash");
    let mut pod = facts("uid-id", 600);
    set_run(&mut pod, id);
    assert_ne!(pod.labels["adam.vymalo.com/run"], id);
    d.meter.pass(&[pod], 600 + 3 * 60).await;
    assert_eq!(minutes_of(&d, "uid-id"), vec![10, 11, 12]);
    let lines = d.sink.taken();
    assert!(
        lines
            .iter()
            .all(|e| e.subject == "acct-id" && e.run.as_deref() == Some(id))
    );
    assert_eq!(
        d.accounts.asked(),
        vec![PodRef::Run {
            service: "coder".into(),
            run: id.into()
        }]
    );

    // The hash label alone is no identity: no line, no question, the minutes counted as `no-identity`.
    let d = direct(|_| {});
    d.accounts.set_run("coder", &run_hash("run-1"), "acct-hash");
    let mut only_label = facts("uid-label", 600);
    only_label.annotations.remove(RUN_ID);
    d.meter.pass(&[only_label], 600 + 3 * 60).await;
    assert!(d.sink.taken().is_empty());
    assert!(d.accounts.asked().is_empty());
    assert_eq!(
        d.metrics
            .get(metric::METER_UNATTRIBUTED, &[("reason", "no-identity")]),
        3
    );
}

#[tokio::test]
async fn an_account_that_becomes_known_later_gets_the_earlier_minutes() {
    let d = direct(|_| {});
    d.accounts.set_broken(false);
    let mut pod = facts("uid-9", 600);
    set_run(&mut pod, "run-late");
    d.meter.pass(&[pod.clone()], 1_000).await;
    d.meter.pass(&[pod.clone()], 1_020).await;
    assert!(d.sink.taken().is_empty());
    // Counted once, however many passes retried it.
    assert_eq!(
        d.metrics
            .get(metric::METER_UNATTRIBUTED, &[("reason", "unknown-account")]),
        7
    );
    d.accounts.set_run("coder", "run-late", "acct-late");
    d.meter.pass(&[pod], 1_040).await;
    assert_eq!(minutes_of(&d, "uid-9"), (10..17).collect::<Vec<_>>());
    assert!(d.sink.taken().iter().all(|e| e.subject == "acct-late"));
}

#[tokio::test]
async fn an_unknown_account_is_given_up_when_its_minutes_pass_the_backfill_bound() {
    let d = direct(|_| {});
    let day = 24 * 60 * 60;
    let mut pod = facts("uid-9", 600);
    set_run(&mut pod, "run-never");
    d.meter.pass(&[pod.clone()], 1_000).await;
    d.meter.pass(&[pod], 1_000 + day + 600).await;
    assert!(d.sink.taken().is_empty());
    assert!(d.metrics.get(metric::METER_BACKFILL_SKIPPED, &[]) >= 6);
}

#[tokio::test]
async fn two_pods_with_big_backlogs_both_progress_in_one_pass() {
    let d = direct(|c| c.max_events_per_pass = 10);
    let (a, b) = (facts("uid-a", 600), facts("uid-b", 600));
    let sent = d.meter.pass(&[a, b], 600 + 100 * 60).await; // 100 minutes each
    assert_eq!(sent, 10);
    assert_eq!(minutes_of(&d, "uid-a").len(), 5);
    assert_eq!(minutes_of(&d, "uid-b").len(), 5);
}

#[tokio::test]
async fn a_finished_pod_that_says_when_nowhere_gives_no_line_once_counted() {
    let d = direct(|_| {});
    let mut pod = facts("uid-1", 600);
    pod.phase = "Failed".into();
    d.meter.pass(&[pod.clone()], 5_000).await;
    d.meter.pass(&[pod], 5_100).await;
    assert!(d.sink.taken().is_empty());
    assert_eq!(
        d.metrics
            .get(metric::METER_UNATTRIBUTED, &[("reason", "no-end")]),
        1
    );
}

#[tokio::test]
async fn an_invalid_event_is_dropped_counted_and_not_retried() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let calls = Arc::new(AtomicUsize::new(0));
    let metrics = Arc::new(MemoryCounters::new());
    let counter = calls.clone();
    let sink: aap_meter::SinkFn = Arc::new(move |_e| {
        counter.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Err(UsageError::Invalid { field: "subject" }) })
    });
    let accounts = Arc::new(MemoryAccounts::new());
    accounts.set_run("coder", "run-1", "acct-1");
    let mut cfg = config();
    cfg.skew_secs = 0;
    let meter = Meter::new(sink, erase_accounts(Shared(accounts)), cfg, metrics.clone());
    let pod = facts("uid-1", 600);
    meter.pass(std::slice::from_ref(&pod), 1_000).await;
    assert_eq!(calls.load(Ordering::SeqCst), 6);
    meter.pass(&[pod], 1_000).await;
    assert_eq!(
        calls.load(Ordering::SeqCst),
        6,
        "an invalid minute is never retried"
    );
    assert_eq!(metrics.get(metric::METER_INVALID, &[]), 6);
    assert_eq!(metrics.get(metric::METER_SEND_FAILURES, &[]), 0);
    let _ = metering::BACKFILL_MINUTES;
}

#[tokio::test]
async fn a_pod_that_vanishes_while_terminating_is_billed_only_through_its_last_seen_minute() {
    let d = direct(|_| {});
    let mut pod = facts("uid-1", 600); // minute 10
    pod.deleted_at = Some(5_000); // the grace period ends far ahead (minute 83)
    d.meter.pass(std::slice::from_ref(&pod), 1_100).await; // seen Running in minute 18
    d.meter.close_vanished(&Default::default(), 9_000).await;
    let minutes = minutes_of(&d, "uid-1");
    assert_eq!(
        minutes.last(),
        Some(&18),
        "never to the grace end: {minutes:?}"
    );
}

#[tokio::test]
async fn a_period_never_sends_more_than_its_cap_between_the_pass_and_the_close() {
    let d = direct(|c| c.max_events_per_pass = 4);
    // B is seen once (minute 10 is over at 700), then vanishes.
    d.meter.pass(&[facts("uid-b", 600)], 700).await;
    assert_eq!(minutes_of(&d, "uid-b"), vec![10]);
    let before = d.sink.taken().len();
    // The next period: A has a backlog of 6 and takes the whole budget of 4; B's close gets nothing this period.
    let a = facts("uid-a", 600);
    let sent = d.meter.pass(std::slice::from_ref(&a), 1_000).await;
    let closed = d
        .meter
        .close_vanished(&["uid-a".to_owned()].into_iter().collect(), 1_000)
        .await;
    assert_eq!((sent, closed), (4, 0));
    assert_eq!(d.sink.taken().len() - before, 4);
    // The period after: A's last two minutes, then what is left goes to B's close.
    let sent = d.meter.pass(std::slice::from_ref(&a), 1_000).await;
    let closed = d
        .meter
        .close_vanished(&["uid-a".to_owned()].into_iter().collect(), 1_000)
        .await;
    assert_eq!((sent, closed), (2, 1));
    assert_eq!(minutes_of(&d, "uid-b"), vec![10, 11]);
}

#[tokio::test]
async fn a_pod_that_sends_nothing_leaves_its_share_to_the_others() {
    let d = direct(|c| c.max_events_per_pass = 10);
    let mut stranger = facts("uid-s", 600);
    set_run(&mut stranger, "run-unknown");
    let sent = d
        .meter
        .pass(
            &[stranger, facts("uid-a", 600), facts("uid-b", 600)],
            600 + 100 * 60,
        )
        .await;
    assert_eq!(sent, 10, "the whole budget is spent");
    assert_eq!(minutes_of(&d, "uid-a").len(), 5);
    assert_eq!(minutes_of(&d, "uid-b").len(), 5);
}

#[tokio::test]
async fn a_vanished_pod_whose_account_is_not_known_is_kept_until_it_is() {
    let d = direct(|_| {});
    let mut pod = facts("uid-9", 600);
    set_run(&mut pod, "run-late");
    d.meter.pass(std::slice::from_ref(&pod), 1_100).await;
    d.meter.close_vanished(&Default::default(), 1_300).await;
    assert!(d.sink.taken().is_empty());
    d.accounts.set_run("coder", "run-late", "acct-late");
    d.meter.close_vanished(&Default::default(), 1_400).await;
    assert_eq!(minutes_of(&d, "uid-9"), (10..19).collect::<Vec<_>>());
}

#[tokio::test]
async fn a_pod_whose_app_container_never_started_is_counted_as_no_start_once() {
    let d = direct(|_| {});
    let mut pod = facts("uid-1", 600);
    pod.started_at = None;
    d.meter.pass(std::slice::from_ref(&pod), 5_000).await;
    d.meter.pass(std::slice::from_ref(&pod), 5_100).await;
    assert!(d.sink.taken().is_empty());
    assert_eq!(
        d.metrics
            .get(metric::METER_UNATTRIBUTED, &[("reason", "no-start")]),
        1
    );
}

// ---- delivery survives a restart (ANR-1151): the cursor that is known delivered moves on the collector's answer

/// A meter that tracks the sink's acknowledgements, over a sink the case keeps a handle on.
fn acked(sink: &Arc<MemoryUsageSink>, metrics: &Arc<MemoryCounters>) -> Meter {
    let accounts = Arc::new(MemoryAccounts::new());
    accounts.set_run("coder", "run-1", "acct-1");
    let mut cfg = config();
    cfg.skew_secs = 0;
    let (send, outcomes) = aap_meter::erase_sink_with_outcomes(Shared(sink.clone()));
    Meter::new(send, erase_accounts(Shared(accounts)), cfg, metrics.clone()).with_outcomes(outcomes)
}

fn ids(from: u64, to: u64) -> Vec<String> {
    (from..to).map(|m| event_id("uid-1", m)).collect()
}

#[tokio::test]
async fn a_silent_collector_leaves_the_acknowledged_cursor_where_it_was() {
    let sink = Arc::new(MemoryUsageSink::new());
    sink.hold_outcomes(aap_usage::Fate::Delivered); // taken, not acknowledged
    let metrics = Arc::new(MemoryCounters::new());
    let meter = acked(&sink, &metrics);
    meter.pass(&[facts("uid-1", 600)], 1_000).await; // minutes 10..16 are over and handed over
    assert_eq!(sink.taken().len(), 6);
    // Nothing was acknowledged: the first minute not known delivered is still the first.
    assert_eq!(meter.acknowledged_through("uid-1"), Some(10));
    assert_eq!(meter.unacknowledged("uid-1"), 6);
    // Passes go by with the collector still silent: the cursor does not move, and nothing is sent twice.
    meter.pass(&[facts("uid-1", 600)], 1_010).await;
    meter.settle(1_020);
    assert_eq!(meter.acknowledged_through("uid-1"), Some(10));
    assert_eq!(sink.taken().len(), 6);
    assert_eq!(metrics.get(metric::METER_DELIVERED, &[]), 0);
}

#[tokio::test]
async fn an_acknowledgement_moves_the_cursor() {
    let sink = Arc::new(MemoryUsageSink::new());
    sink.hold_outcomes(aap_usage::Fate::Delivered);
    let metrics = Arc::new(MemoryCounters::new());
    let meter = acked(&sink, &metrics);
    meter.pass(&[facts("uid-1", 600)], 1_000).await;
    assert_eq!(sink.settle(Some(2)), 2); // a 200 for the first two
    meter.settle(1_001);
    assert_eq!(meter.acknowledged_through("uid-1"), Some(12));
    assert_eq!(sink.settle(None), 4); // and for the rest
    meter.settle(1_002);
    assert_eq!(meter.acknowledged_through("uid-1"), Some(16));
    assert_eq!(meter.unacknowledged("uid-1"), 0);
    assert_eq!(metrics.get(metric::METER_DELIVERED, &[]), 6);
}

#[tokio::test]
async fn a_refusal_for_good_is_counted_and_never_sent_again() {
    let sink = Arc::new(MemoryUsageSink::new());
    sink.hold_outcomes(aap_usage::Fate::Refused);
    let metrics = Arc::new(MemoryCounters::new());
    let meter = acked(&sink, &metrics);
    meter.pass(&[facts("uid-1", 600)], 1_000).await;
    sink.settle(None);
    meter.settle(1_001);
    assert_eq!(meter.unacknowledged("uid-1"), 0);
    assert_eq!(metrics.get(metric::METER_REFUSED, &[]), 6);
    meter.pass(&[facts("uid-1", 600)], 1_002).await;
    assert_eq!(sink.taken().len(), 6, "a refused minute is not sent again");
}

#[tokio::test]
async fn a_restart_in_the_middle_of_a_batch_leaves_no_gap_for_a_listed_pod_and_repeats_only_by_id()
{
    // The collector keeps what it was given across the operator's restart; the operator does not.
    let sink = Arc::new(MemoryUsageSink::new());
    sink.hold_outcomes(aap_usage::Fate::Delivered);
    let first = acked(&sink, &Arc::new(MemoryCounters::new()));
    let pod = facts("uid-1", 600);
    first.pass(std::slice::from_ref(&pod), 1_000).await; // minutes 10..16 handed over
    sink.settle(Some(3)); // three acknowledged, then the operator dies with three in flight
    drop(first);
    // The restarted operator has no cursor; the pod is still listed, so it re-derives its minutes.
    let second = acked(&sink, &Arc::new(MemoryCounters::new()));
    second.pass(&[pod], 1_100).await; // minutes 10..18
    let taken = sink.taken();
    let mut by_id: std::collections::BTreeMap<String, PodMinuteEvent> = Default::default();
    for e in &taken {
        // A repeat is the same event (the account of a run pod is the same): the collector dedupes it on its id.
        if let Some(before) = by_id.insert(e.event_id.clone(), e.clone()) {
            assert_eq!(&before, e);
        }
    }
    let mut want = ids(10, 18);
    want.sort();
    assert_eq!(by_id.keys().cloned().collect::<Vec<_>>(), want, "no gap");
    assert!(taken.len() > by_id.len(), "the restart repeated minutes");
}

#[tokio::test]
async fn a_minute_never_acknowledged_expires_at_the_backfill_bound_and_is_counted() {
    let sink = Arc::new(MemoryUsageSink::new());
    sink.hold_outcomes(aap_usage::Fate::Delivered);
    let metrics = Arc::new(MemoryCounters::new());
    let meter = acked(&sink, &metrics);
    meter.pass(&[facts("uid-1", 600)], 1_000).await;
    meter.settle(1_000 + 24 * 3600 - 1);
    assert_eq!(meter.unacknowledged("uid-1"), 6, "still within the bound");
    meter.settle(1_000 + 24 * 3600 + 1);
    assert_eq!(meter.unacknowledged("uid-1"), 0);
    assert_eq!(metrics.get(metric::METER_UNACKNOWLEDGED, &[]), 6);
}

/// A sink written as before the outcomes existed: it keeps the default `outcomes()`.
struct Plain(Arc<MemoryUsageSink>);
impl UsageSink for Plain {
    async fn send(&self, e: PodMinuteEvent) -> Result<(), UsageError> {
        self.0.send(e).await
    }
}

#[tokio::test]
async fn a_sink_that_reports_no_outcomes_is_not_tracked_and_leaks_nothing() {
    // Through the function `Operator::with_meter` calls.
    let inner = Arc::new(MemoryUsageSink::new());
    let metrics = Arc::new(MemoryCounters::new());
    let (send, outcomes) = aap_meter::erase_sink_with_outcomes(Plain(inner.clone()));
    let accounts = Arc::new(MemoryAccounts::new());
    accounts.set_run("coder", "run-1", "acct-1");
    let mut cfg = config();
    cfg.skew_secs = 0;
    let meter = Meter::new(send, erase_accounts(Shared(accounts)), cfg, metrics.clone())
        .with_outcomes(outcomes);
    meter.pass(&[facts("uid-1", 600)], 1_000).await;
    assert_eq!(inner.taken().len(), 6);
    assert_eq!(
        meter.unacknowledged("uid-1"),
        0,
        "nothing is pending: the sink says nothing"
    );
    meter.settle(1_000 + 25 * 3600);
    assert_eq!(metrics.get(metric::METER_UNACKNOWLEDGED, &[]), 0);
    // A pod that vanishes is closed and forgotten as it always was.
    assert_eq!(meter.close_vanished(&Default::default(), 1_300).await, 1);
    assert_eq!(meter.acknowledged_through("uid-1"), None);
}

#[tokio::test]
async fn acknowledgements_that_arrive_while_no_pass_runs_are_drained_by_settle_alone() {
    // A replica that follows lists and sends nothing, but still settles (`run` does): what the collector
    // acknowledged meanwhile clears, and a pass after the change of leader sends nothing again.
    let sink = Arc::new(MemoryUsageSink::new());
    sink.hold_outcomes(aap_usage::Fate::Delivered);
    let metrics = Arc::new(MemoryCounters::new());
    let meter = acked(&sink, &metrics);
    meter.pass(&[facts("uid-1", 600)], 1_000).await;
    sink.settle(None); // acknowledged while this replica did not lead
    meter.settle(1_030);
    assert_eq!(meter.unacknowledged("uid-1"), 0);
    assert_eq!(metrics.get(metric::METER_DELIVERED, &[]), 6);
    meter.pass(&[facts("uid-1", 600)], 1_010).await;
    assert_eq!(sink.taken().len(), 6);
}

// ---- the facts of a vanished pod are persisted (ANR-1198)

use aap_usage::{MemoryTombstones, Tombstone, TombstoneError, TombstoneStore};

/// A tombstone store the case keeps a handle on while the meter owns the other.
struct SharedStore(Arc<MemoryTombstones>);
impl TombstoneStore for SharedStore {
    async fn load(&self, scope: &str) -> Result<aap_usage::Loaded, TombstoneError> {
        self.0.load(scope).await
    }
    async fn save(&self, namespace: &str, set: &[Tombstone]) -> Result<(), TombstoneError> {
        self.0.save(namespace, set).await
    }
}

fn scopes() -> Vec<String> {
    vec![NS.to_owned()]
}

/// A meter that reports acknowledgements and keeps tombstones in `store`; `skew` is zero so times are the case's.
fn durable(
    sink: &Arc<MemoryUsageSink>,
    store: &Arc<MemoryTombstones>,
    metrics: &Arc<MemoryCounters>,
) -> Meter {
    acked(sink, metrics).with_tombstones(aap_meter::erase_tombstones(SharedStore(store.clone())))
}

fn minutes_on(sink: &MemoryUsageSink, uid: &str) -> Vec<u64> {
    let mut m: Vec<u64> = sink
        .taken()
        .iter()
        .filter(|e| e.event_id == event_id(uid, e.minute))
        .map(|e| e.minute)
        .collect();
    m.sort_unstable();
    m.dedup();
    m
}

/// A pod seen Running at 1_000, listed no more at 1_100, whose minutes 10..=16 are handed over and not acknowledged.
async fn vanish(meter: &Meter, uid: &str) {
    let pod = facts(uid, 600);
    meter.pass(std::slice::from_ref(&pod), 1_000).await;
    meter.close_vanished(&HashSet::new(), 1_100).await;
}

use std::collections::HashSet;

#[tokio::test]
async fn a_vanished_pod_is_written_down_before_its_minutes_are_sent() {
    // The collector is down: nothing is taken. The tombstone is there all the same, and a crash now loses nothing.
    let (sink, store, metrics) = (
        Arc::new(MemoryUsageSink::new()),
        Arc::new(MemoryTombstones::new()),
        Arc::new(MemoryCounters::new()),
    );
    let meter = durable(&sink, &store, &metrics);
    assert!(meter.restore(&scopes()).await);
    let pod = facts("uid-1", 600);
    meter.pass(std::slice::from_ref(&pod), 1_000).await; // 10..16 taken
    sink.set_down(true);
    meter.close_vanished(&HashSet::new(), 1_100).await; // minute 16 cannot be sent
    let stored = store.stored(NS);
    assert_eq!(stored.len(), 1, "one tombstone");
    let t = &stored[0];
    assert_eq!(
        (t.uid.as_str(), t.namespace.as_str(), t.subject.as_deref()),
        ("uid-1", NS, Some("acct-1"))
    );
    // The collector acknowledged 10..16 at once, so the first minute not known delivered is the one still to send.
    assert_eq!((t.started_at, t.ended_at, t.first_minute), (600, 1_001, 16));
    assert_eq!(
        (t.weight_quarters, t.pod_kind, t.node_type.as_str()),
        (4, PodKind::Run, "big")
    );
    assert_eq!(metrics.get(metric::METER_TOMBSTONES_WRITTEN, &[]), 1);
}

#[tokio::test]
async fn a_crash_loses_no_minute_of_a_vanished_pod() {
    let (sink, store, metrics) = (
        Arc::new(MemoryUsageSink::new()),
        Arc::new(MemoryTombstones::new()),
        Arc::new(MemoryCounters::new()),
    );
    sink.hold_outcomes(aap_usage::Fate::Delivered); // the collector has acknowledged nothing
    let first = durable(&sink, &store, &metrics);
    first.restore(&scopes()).await;
    vanish(&first, "uid-1").await;
    assert_eq!(minutes_on(&sink, "uid-1"), (10..=16).collect::<Vec<_>>());
    assert_eq!(store.stored(NS).len(), 1);
    // The operator dies with those minutes in its queue: the queue, the cursors and the meter are gone.
    drop(first);
    let lost = Arc::new(MemoryUsageSink::new()); // what the restarted operator's own sink holds: nothing
    let second_metrics = Arc::new(MemoryCounters::new());
    let second = durable(&lost, &store, &second_metrics);
    assert!(second.restore(&scopes()).await);
    assert_eq!(
        second_metrics.get(metric::METER_TOMBSTONES_RESTORED, &[]),
        1
    );
    second.replay(1_200).await;
    assert_eq!(
        minutes_on(&lost, "uid-1"),
        (10..=16).collect::<Vec<_>>(),
        "every minute from the first one not acknowledged, none lost"
    );
    // Repeats are only by event id: the same event (a run's account is recorded in the tombstone; an agent pod's is the
    // last one its source named, or asked again when it named none).
    let before = sink.taken();
    for e in lost.taken() {
        let same = before
            .iter()
            .find(|b| b.event_id == e.event_id)
            .expect("a repeat of an id");
        assert_eq!(same, &e);
    }
}

#[tokio::test]
async fn a_failover_loses_no_minute_and_the_old_leader_writes_nothing_more() {
    let (sink, store, metrics) = (
        Arc::new(MemoryUsageSink::new()),
        Arc::new(MemoryTombstones::new()),
        Arc::new(MemoryCounters::new()),
    );
    sink.hold_outcomes(aap_usage::Fate::Delivered);
    let old = durable(&sink, &store, &metrics);
    old.restore(&scopes()).await;
    vanish(&old, "uid-1").await;
    // The lease moves: the old leader is a follower now, and a pod that vanishes in its memory is not written.
    old.lose_leadership();
    let other = facts("uid-2", 600);
    old.pass(std::slice::from_ref(&other), 1_000).await;
    let before = store.stored(NS);
    assert_eq!(old.close_vanished(&HashSet::new(), 1_100).await, 0);
    assert_eq!(
        store.stored(NS),
        before,
        "a replica that does not lead, or has not read the store, writes nothing"
    );
    // The new leader reads the set and sends what the old one's queue took with it.
    let fresh = Arc::new(MemoryUsageSink::new());
    let new = durable(&fresh, &store, &Arc::new(MemoryCounters::new()));
    new.restore(&scopes()).await;
    new.replay(1_200).await;
    assert_eq!(minutes_on(&fresh, "uid-1"), (10..=16).collect::<Vec<_>>());
    assert!(
        minutes_on(&fresh, "uid-2").is_empty(),
        "uid-2 was never written down"
    );
}

#[tokio::test]
async fn a_tombstone_is_deleted_when_its_minutes_are_acknowledged() {
    let (sink, store, metrics) = (
        Arc::new(MemoryUsageSink::new()),
        Arc::new(MemoryTombstones::new()),
        Arc::new(MemoryCounters::new()),
    );
    sink.hold_outcomes(aap_usage::Fate::Delivered);
    let meter = durable(&sink, &store, &metrics);
    meter.restore(&scopes()).await;
    vanish(&meter, "uid-1").await;
    assert_eq!(store.stored(NS).len(), 1);
    meter.replay(1_200).await;
    assert_eq!(
        store.stored(NS).len(),
        1,
        "unacknowledged: the tombstone stays"
    );
    sink.settle(Some(3));
    meter.replay(1_300).await;
    assert_eq!(
        store.stored(NS).len(),
        1,
        "three of seven acknowledged is not all"
    );
    sink.settle(None);
    meter.replay(1_400).await;
    assert!(
        store.stored(NS).is_empty(),
        "acknowledged: the tombstone is deleted"
    );
    assert_eq!(meter.tombstones_held(NS), 0);
    assert_eq!(metrics.get(metric::METER_TOMBSTONES_RELEASED, &[]), 1);
}

#[tokio::test]
async fn a_refusal_for_good_also_releases_the_tombstone() {
    let (sink, store, metrics) = (
        Arc::new(MemoryUsageSink::new()),
        Arc::new(MemoryTombstones::new()),
        Arc::new(MemoryCounters::new()),
    );
    sink.hold_outcomes(aap_usage::Fate::Refused);
    let meter = durable(&sink, &store, &metrics);
    meter.restore(&scopes()).await;
    vanish(&meter, "uid-1").await;
    sink.settle(None);
    meter.replay(1_400).await;
    assert!(store.stored(NS).is_empty());
}

#[tokio::test]
async fn a_pod_with_nothing_outstanding_gets_no_tombstone_and_no_write() {
    let (sink, store, metrics) = (
        Arc::new(MemoryUsageSink::new()),
        Arc::new(MemoryTombstones::new()),
        Arc::new(MemoryCounters::new()),
    );
    let meter = durable(&sink, &store, &metrics);
    meter.restore(&scopes()).await;
    // Everything is sent and acknowledged (the sink answers at once) before the pod is gone: nothing to remember.
    let pod = facts("uid-1", 600);
    meter.pass(std::slice::from_ref(&pod), 1_000).await;
    let mut finished = pod.clone();
    finished.phase = "Succeeded".into();
    finished.finished_at = Some(960);
    meter.pass(&[finished], 1_030).await; // all of it handed over, in one more pass
    meter.close_vanished(&HashSet::new(), 1_100).await;
    assert_eq!(store.calls().0, 0, "no write at all");
    assert!(store.stored(NS).is_empty());
}

#[tokio::test]
async fn a_tombstone_older_than_the_backfill_bound_is_deleted_without_a_line() {
    let (sink, store, metrics) = (
        Arc::new(MemoryUsageSink::new()),
        Arc::new(MemoryTombstones::new()),
        Arc::new(MemoryCounters::new()),
    );
    let now: i64 = 10_000_000;
    let mut t = aap_usage::testkit::tombstones::tombstone(NS, "uid-old");
    t.written_at = now - 24 * 3600 - 1;
    t.started_at = now - 25 * 3600;
    t.ended_at = now - 24 * 3600;
    t.first_minute = u64::try_from(t.started_at / 60).unwrap();
    store.seed(NS, vec![t]);
    let meter = durable(&sink, &store, &metrics);
    assert!(meter.restore(&scopes()).await);
    meter.replay(now).await;
    assert!(sink.taken().is_empty());
    assert!(store.stored(NS).is_empty());
    assert_eq!(metrics.get(metric::METER_TOMBSTONES_EXPIRED, &[]), 1);
}

#[tokio::test]
async fn a_full_namespace_keeps_metering_from_memory_and_counts_what_has_no_tombstone() {
    let (sink, store, metrics) = (
        Arc::new(MemoryUsageSink::new()),
        Arc::new(MemoryTombstones::new()),
        Arc::new(MemoryCounters::new()),
    );
    sink.hold_outcomes(aap_usage::Fate::Delivered);
    let meter = durable(&sink, &store, &metrics);
    meter.restore(&scopes()).await;
    let n = aap_usage::MAX_TOMBSTONES + 1;
    let pods: Vec<PodFacts> = (0..n).map(|i| facts(&format!("uid-{i:04}"), 600)).collect();
    meter.pass(&pods, 1_000).await;
    meter.close_vanished(&HashSet::new(), 1_100).await;
    assert_eq!(
        store.stored(NS).len(),
        aap_usage::MAX_TOMBSTONES,
        "the set stops at the bound"
    );
    assert_eq!(metrics.get(metric::METER_TOMBSTONES_UNBACKED, &[]), 1);
    for i in 0..n {
        assert_eq!(
            minutes_on(&sink, &format!("uid-{i:04}")),
            (10..=16).collect::<Vec<_>>(),
            "pod {i} is metered whether or not it has a tombstone"
        );
    }
}

#[tokio::test]
async fn a_store_that_cannot_hold_the_set_leaves_the_pods_metered_from_memory() {
    let (sink, store, metrics) = (
        Arc::new(MemoryUsageSink::new()),
        Arc::new(MemoryTombstones::new()),
        Arc::new(MemoryCounters::new()),
    );
    sink.hold_outcomes(aap_usage::Fate::Delivered);
    store.set_capacity(Some(1));
    let meter = durable(&sink, &store, &metrics);
    meter.restore(&scopes()).await;
    let pods = [facts("uid-1", 600), facts("uid-2", 600)];
    meter.pass(&pods, 1_000).await;
    meter.close_vanished(&HashSet::new(), 1_100).await;
    assert!(
        store.stored(NS).is_empty(),
        "a refused write changes nothing"
    );
    assert_eq!(metrics.get(metric::METER_TOMBSTONES_UNBACKED, &[]), 2);
    assert_eq!(minutes_on(&sink, "uid-1"), (10..=16).collect::<Vec<_>>());
    assert_eq!(minutes_on(&sink, "uid-2"), (10..=16).collect::<Vec<_>>());
}

#[tokio::test]
async fn a_store_that_is_down_holds_the_pod_until_it_is_written() {
    let (sink, store, metrics) = (
        Arc::new(MemoryUsageSink::new()),
        Arc::new(MemoryTombstones::new()),
        Arc::new(MemoryCounters::new()),
    );
    sink.hold_outcomes(aap_usage::Fate::Delivered);
    let meter = durable(&sink, &store, &metrics);
    meter.restore(&scopes()).await;
    let pod = facts("uid-1", 600);
    meter.pass(std::slice::from_ref(&pod), 1_000).await; // 10..16
    store.set_down(true);
    meter.close_vanished(&HashSet::new(), 1_100).await;
    assert_eq!(
        minutes_on(&sink, "uid-1"),
        (10..16).collect::<Vec<_>>(),
        "minute 16 waits: nothing is sent unwritten"
    );
    assert!(metrics.get(metric::METER_TOMBSTONE_ERRORS, &[("op", "save")]) >= 1);
    store.set_down(false);
    meter.close_vanished(&HashSet::new(), 1_160).await;
    assert_eq!(store.stored(NS).len(), 1);
    assert_eq!(minutes_on(&sink, "uid-1"), (10..=16).collect::<Vec<_>>());
}

#[tokio::test]
async fn nothing_is_written_before_the_store_was_read_and_a_conflict_makes_it_read_again() {
    let (sink, store, metrics) = (
        Arc::new(MemoryUsageSink::new()),
        Arc::new(MemoryTombstones::new()),
        Arc::new(MemoryCounters::new()),
    );
    sink.hold_outcomes(aap_usage::Fate::Delivered);
    // Another leader's tombstone is in the store; this meter has not read it.
    let theirs = aap_usage::testkit::tombstones::tombstone(NS, "uid-theirs");
    store.seed(NS, vec![theirs]);
    let meter = durable(&sink, &store, &metrics);
    let pod = facts("uid-1", 600);
    meter.pass(std::slice::from_ref(&pod), 1_000).await;
    assert_eq!(meter.close_vanished(&HashSet::new(), 1_100).await, 0);
    assert_eq!(
        store.stored(NS).len(),
        1,
        "unread: not a byte written over theirs"
    );
    // A write that finds the set changed asks to read again, and the next pass does.
    assert!(meter.restore(&scopes()).await);
    store.fail_next_save(TombstoneError::Conflict);
    meter.close_vanished(&HashSet::new(), 1_100).await;
    assert_eq!(store.stored(NS).len(), 1, "the conflict wrote nothing");
    assert!(meter.restore(&scopes()).await, "it reads again");
    meter.close_vanished(&HashSet::new(), 1_160).await;
    let uids: Vec<String> = store.stored(NS).into_iter().map(|t| t.uid).collect();
    assert_eq!(uids, ["uid-1", "uid-theirs"], "both are kept");
}
