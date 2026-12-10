use super::*;
use crate::MemoryCounters;
use serde_json::json;
use tokio::sync::Mutex;

fn pod(status: serde_json::Value) -> Pod {
    serde_json::from_value(json!({
        "apiVersion": "v1", "kind": "Pod",
        "metadata": { "name": "p", "namespace": "n", "uid": "u" },
        "status": status,
    }))
    .unwrap()
}

fn container(name: &str, state: serde_json::Value, last: serde_json::Value) -> serde_json::Value {
    let mut c = json!({ "name": name, "image": "x", "imageID": "x", "ready": true, "restartCount": 1, "state": state });
    if !last.is_null() {
        c["lastState"] = last;
    }
    c
}

#[test]
fn a_restarted_container_does_not_move_the_start_forward() {
    let p = pod(json!({ "phase": "Running", "containerStatuses": [container(
        "main",
        json!({ "running": { "startedAt": "2026-11-27T10:30:00Z" } }),
        json!({ "terminated": { "exitCode": 1, "startedAt": "2026-11-27T10:00:00Z", "finishedAt": "2026-11-27T10:29:00Z" } }),
    )]}));
    let f = facts_of(&p).unwrap();
    let ten = "2026-11-27T10:00:00Z"
        .parse::<k8s_openapi::jiff::Timestamp>()
        .unwrap()
        .as_second();
    assert_eq!(
        f.started_at,
        Some(ten),
        "the run before the restart is where the pod began"
    );
}

fn at(t: &str) -> i64 {
    t.parse::<k8s_openapi::jiff::Timestamp>()
        .unwrap()
        .as_second()
}

#[test]
fn a_container_that_is_waiting_does_not_hide_the_one_that_runs() {
    let p = pod(json!({
        "phase": "Running",
        "containerStatuses": [
            container("a", json!({ "waiting": { "reason": "CrashLoopBackOff" } }), json!(null)),
            container("b", json!({ "running": { "startedAt": "2026-11-27T10:05:00Z" } }), json!(null)),
        ]
    }));
    let f = facts_of(&p).unwrap();
    assert_eq!(f.started_at, Some(at("2026-11-27T10:05:00Z")));
    assert!(f.has_container_status);
}

#[test]
fn an_init_container_that_ran_while_pending_does_not_start_the_billing() {
    // The init container ran 12:00 to 12:05 while the pod was Pending; the app container started at 12:08.
    let p = pod(json!({
        "phase": "Running",
        "startTime": "2026-11-27T11:59:00Z",
        "initContainerStatuses": [container(
            "init",
            json!({ "terminated": { "exitCode": 0, "startedAt": "2026-11-27T12:00:00Z", "finishedAt": "2026-11-27T12:05:00Z" } }),
            json!(null))],
        "containerStatuses": [container(
            "main", json!({ "running": { "startedAt": "2026-11-27T12:08:00Z" } }), json!(null))],
    }));
    assert_eq!(
        facts_of(&p).unwrap().started_at,
        Some(at("2026-11-27T12:08:00Z"))
    );
}

#[test]
fn a_native_sidecar_that_started_before_the_main_container_does_not_move_the_start() {
    let p = pod(json!({
        "phase": "Running",
        "initContainerStatuses": [container(
            "sidecar", json!({ "running": { "startedAt": "2026-11-27T12:01:00Z" } }), json!(null))],
        "containerStatuses": [container(
            "main", json!({ "running": { "startedAt": "2026-11-27T12:08:00Z" } }), json!(null))],
    }));
    assert_eq!(
        facts_of(&p).unwrap().started_at,
        Some(at("2026-11-27T12:08:00Z"))
    );
}

#[test]
fn a_crash_loop_that_never_started_has_no_start_and_the_pod_start_time_is_not_borrowed() {
    let p = pod(json!({
        "phase": "Running", "startTime": "2026-11-27T09:59:00Z",
        "containerStatuses": [container("a", json!({ "waiting": { "reason": "CrashLoopBackOff" } }), json!(null))]
    }));
    let f = facts_of(&p).unwrap();
    assert_eq!(f.started_at, None);
    assert_eq!(
        metering::minutes(&f, at("2026-11-27T10:10:00Z"), 0),
        Err(metering::Unmetered::NoStart)
    );
}

#[test]
fn finished_needs_every_container_to_have_finished() {
    let done = |t: &str| json!({ "terminated": { "exitCode": 0, "startedAt": "2026-11-27T10:00:00Z", "finishedAt": t } });
    let p = pod(json!({ "phase": "Running", "containerStatuses": [
        container("a", done("2026-11-27T10:05:00Z"), json!(null)),
        container("b", json!({ "running": { "startedAt": "2026-11-27T10:00:00Z" } }), json!(null)),
    ]}));
    assert_eq!(facts_of(&p).unwrap().finished_at, None);
    let p = pod(json!({ "phase": "Succeeded", "containerStatuses": [
        container("a", done("2026-11-27T10:05:00Z"), json!(null)),
        container("b", done("2026-11-27T10:07:00Z"), json!(null)),
    ]}));
    let f = facts_of(&p).unwrap();
    assert!(f.finished_at.unwrap() > f.started_at.unwrap());
}

use aap_usage::{MemoryAccounts, MemoryUsageSink};
use std::sync::atomic::{AtomicI64, Ordering};

fn run_pod_facts(start: i64) -> PodFacts {
    PodFacts {
        uid: "uid-1".into(),
        labels: [
            ("app.kubernetes.io/managed-by", "adam-coder"),
            ("app.kubernetes.io/component", "run"),
            ("app.kubernetes.io/name", "coder-run"),
            // The coder's hash label; the run is the annotation.
            ("adam.vymalo.com/run", "0123456789ab"),
        ]
        .iter()
        .map(|(k, v)| ((*k).into(), (*v).into()))
        .collect(),
        annotations: [
            ("agents.vymalo.com/size-weight".to_owned(), "1".to_owned()),
            ("adam.vymalo.com/run-id".to_owned(), "run-1".to_owned()),
        ]
        .into(),
        phase: "Running".into(),
        started_at: Some(start),
        has_container_status: true,
        node_affinity: Some(json!({ "requiredDuringSchedulingIgnoredDuringExecution": {
            "nodeSelectorTerms": [{ "matchExpressions": [
                { "key": "node-type", "operator": "In", "values": ["big"] }] }] } })),
        ..PodFacts::default()
    }
}

#[tokio::test]
async fn a_slow_listing_stamps_the_time_before_it_and_a_pod_that_vanishes_is_billed_to_that_minute()
{
    let sink = Arc::new(MemoryUsageSink::new());
    struct S(Arc<MemoryUsageSink>);
    impl UsageSink for S {
        async fn send(&self, e: PodMinuteEvent) -> Result<(), UsageError> {
            self.0.send(e).await
        }
    }
    struct A;
    impl AccountSource for A {
        async fn account(&self, _: &PodRef) -> Result<Option<String>, AccountUnavailable> {
            Ok(Some("acct".into()))
        }
    }
    let _ = MemoryAccounts::new();
    let meter = Meter::new(
        erase_sink(S(sink.clone())),
        erase_accounts(A),
        MeterConfig {
            node_type_label_key: Some("node-type".into()),
            skew_secs: 0,
            ..MeterConfig::default()
        },
        Arc::new(MemoryCounters::new()),
    );
    let clock = Arc::new(AtomicI64::new(1_020)); // minute 17
    let c = clock.clone();
    let read = move || c.load(Ordering::SeqCst);
    // The list starts at 1_020 (minute 17), takes until 1_100 (minute 18), and shows the pod Running.
    let c2 = clock.clone();
    observe(&meter, &read, async move {
        c2.store(1_100, Ordering::SeqCst);
        (vec![run_pod_facts(600)], true)
    })
    .await;
    // The next look sees nothing: the pod is gone. Long after, so every minute is over.
    clock.store(5_000, Ordering::SeqCst);
    observe(&meter, &read, async { (vec![], true) }).await;
    let minutes: Vec<u64> = sink.taken().iter().map(|e| e.minute).collect();
    assert_eq!(
        minutes.last(),
        Some(&17),
        "billed through the minute that holds the time before the list, not the time after it: {minutes:?}"
    );
    assert!(!minutes.contains(&18));
}

/// A meter over a counting account source and a memory sink, for the next tests.
fn counting(
    config: MeterConfig,
    delay: Duration,
) -> (
    Meter,
    Arc<std::sync::atomic::AtomicUsize>,
    Arc<MemoryUsageSink>,
) {
    struct S(Arc<MemoryUsageSink>);
    impl UsageSink for S {
        async fn send(&self, e: PodMinuteEvent) -> Result<(), UsageError> {
            self.0.send(e).await
        }
    }
    struct A(Arc<std::sync::atomic::AtomicUsize>, Duration);
    impl AccountSource for A {
        async fn account(&self, _: &PodRef) -> Result<Option<String>, AccountUnavailable> {
            self.0.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(self.1).await;
            Ok(Some("acct".into()))
        }
    }
    let sink = Arc::new(MemoryUsageSink::new());
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let meter = Meter::new(
        erase_sink(S(sink.clone())),
        erase_accounts(A(asked.clone(), delay)),
        MeterConfig {
            node_type_label_key: Some("node-type".into()),
            skew_secs: 0,
            ..config
        },
        Arc::new(MemoryCounters::new()),
    );
    (meter, asked, sink)
}

#[tokio::test]
async fn a_bound_runs_account_is_asked_once_for_the_life_of_the_meter() {
    let (meter, asked, sink) = counting(MeterConfig::default(), Duration::ZERO);
    meter.pass(&[run_pod_facts(600)], 1_000).await;
    meter.pass(&[run_pod_facts(600)], 1_200).await;
    meter.pass(&[run_pod_facts(600)], 1_500).await;
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert!(sink.taken().len() > 1);
}

#[tokio::test(start_paused = true)]
async fn a_hung_account_source_is_cut_at_the_pass_deadline_and_the_minutes_are_held() {
    let (meter, _asked, sink) = counting(
        MeterConfig {
            pass_deadline: Duration::from_secs(2),
            ..MeterConfig::default()
        },
        Duration::from_secs(3_600),
    );
    // Returns at the deadline (the paused clock advances), with nothing sent and the minutes still due.
    assert_eq!(meter.pass(&[run_pod_facts(600)], 1_000).await, 0);
    assert!(sink.taken().is_empty());
}

#[tokio::test]
async fn a_pass_stops_between_pods_once_leadership_is_lost() {
    let (meter, asked, _sink) = counting(MeterConfig::default(), Duration::ZERO);
    let meter = meter.with_continue(|| false);
    assert_eq!(meter.pass(&[run_pod_facts(600)], 1_000).await, 0);
    assert_eq!(asked.load(Ordering::SeqCst), 0);
}

fn agent_pod_facts(namespace: &str, start: i64) -> PodFacts {
    let mut facts = run_pod_facts(start);
    facts.namespace = namespace.into();
    facts.uid = "uid-agent".into();
    facts.labels = [
        ("app.kubernetes.io/managed-by", "aap-operator"),
        ("app.kubernetes.io/component", "agent"),
        ("app.kubernetes.io/instance", "coder"),
    ]
    .iter()
    .map(|(k, v)| ((*k).into(), (*v).into()))
    .collect();
    facts.annotations = [("agents.vymalo.com/size-weight".to_owned(), "1".to_owned())].into();
    // The chain ends at the AgentService at its first hop, so no owner object is read (ANR-1327).
    facts.owner_references = vec![metering::OwnerRef {
        api_version: "agents.vymalo.com/v1alpha1".into(),
        kind: "AgentService".into(),
        name: "coder".into(),
        uid: "svc-coder".into(),
        controller: true,
    }];
    facts
}

struct SinkOf(Arc<MemoryUsageSink>);
impl UsageSink for SinkOf {
    async fn send(&self, e: PodMinuteEvent) -> Result<(), UsageError> {
        self.0.send(e).await
    }
}

fn agent_meter(accounts: AccountFn) -> (Meter, Arc<MemoryUsageSink>, Arc<MemoryCounters>) {
    let sink = Arc::new(MemoryUsageSink::new());
    let metrics = Arc::new(MemoryCounters::new());
    let meter = Meter::new(
        erase_sink(SinkOf(sink.clone())),
        accounts,
        MeterConfig {
            node_type_label_key: Some("node-type".into()),
            skew_secs: 0,
            ..MeterConfig::default()
        },
        metrics.clone(),
    )
    // The fixtures' agent pods name their AgentService as their own owner; the lookup confirms it exists with
    // that uid (the `owners` function stands for `kube_owners`, which checks the uid before answering `Found`).
    .with_owners(Arc::new(|_, _| {
        Box::pin(async { OwnerObject::Found(Vec::new()) })
    }));
    (meter, sink, metrics)
}

#[tokio::test]
async fn an_agent_pods_missing_account_is_final_and_an_account_it_gets_later_is_not_for_earlier_minutes()
 {
    struct Late(Arc<std::sync::atomic::AtomicUsize>);
    impl AccountSource for Late {
        async fn account(&self, _: &PodRef) -> Result<Option<String>, AccountUnavailable> {
            if self.0.fetch_add(1, Ordering::SeqCst) < 2 {
                Ok(None)
            } else {
                Ok(Some("acct".into()))
            }
        }
    }
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (meter, sink, metrics) = agent_meter(erase_accounts(Late(asked.clone())));
    let pod = agent_pod_facts("ns-a", 600); // first minute 10
    // Minutes 10..16 are over: no account, so they are given up (6 of them).
    assert_eq!(meter.pass(std::slice::from_ref(&pod), 1_000).await, 0);
    // Minute 16 is given up too (the source says none again), and the cursor does not stay behind.
    assert_eq!(meter.pass(std::slice::from_ref(&pod), 1_060).await, 0);
    // The service now has an account: only the minutes after the ones given up are for it.
    meter.pass(&[pod], 1_200).await;
    let minutes: Vec<u64> = sink.taken().iter().map(|e| e.minute).collect();
    assert_eq!(
        minutes,
        vec![17, 18, 19],
        "no earlier minute is billed to a later account"
    );
    assert_eq!(
        metrics.get(name::METER_UNATTRIBUTED, &[("reason", "unknown-account")]),
        7,
        "the minutes given up are counted once each"
    );
    assert_eq!(asked.load(Ordering::SeqCst), 3);
}

/// An account source that records what it is asked and answers `account`.
struct Recording(Arc<Mutex<Vec<PodRef>>>, Option<&'static str>);
impl AccountSource for Recording {
    async fn account(&self, pod: &PodRef) -> Result<Option<String>, AccountUnavailable> {
        self.0.lock().await.push(pod.clone());
        Ok(self.1.map(str::to_owned))
    }
}

#[tokio::test]
async fn the_meter_asks_for_an_agent_pod_in_the_pods_own_namespace() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let (meter, sink, _) = agent_meter(erase_accounts(Recording(asked.clone(), Some("acct"))));
    meter.pass(&[agent_pod_facts("ns-b", 600)], 1_000).await;
    let asked = asked.lock().await.clone();
    let expected = PodRef::Agent {
        namespace: "ns-b".into(),
        service: "coder".into(),
    };
    assert!(!asked.is_empty());
    assert!(asked.iter().all(|r| *r == expected), "{asked:?}");
    assert!(!sink.taken().is_empty());
}

#[tokio::test]
async fn a_tombstone_of_an_agent_pod_is_replayed_asking_in_its_own_namespace() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let (meter, sink, _) = agent_meter(erase_accounts(Recording(asked.clone(), Some("acct"))));
    let t = Tombstone {
        namespace: "ns-b".into(),
        uid: "uid-agent".into(),
        service: "coder".into(),
        run: None,
        pod_kind: PodKind::Agent,
        subject: None,
        weight_quarters: 4,
        node_type: "big".into(),
        started_at: 600,
        ended_at: 1_000,
        first_minute: 10,
        written_at: 1_000,
    };
    let mut sent = 0;
    meter.replay_one(&t, 2_000, 100, &mut sent).await;
    let asked = asked.lock().await.clone();
    assert_eq!(
        asked,
        vec![PodRef::Agent {
            namespace: "ns-b".into(),
            service: "coder".into(),
        }]
    );
    assert_eq!(sent, sink.taken().len());
    assert!(sent > 0);
}

fn closed_agent_pod() -> PodFacts {
    let mut closed = agent_pod_facts("ns-b", 600);
    closed.phase = "Succeeded".into();
    closed.finished_at = Some(2_000);
    closed
}

#[tokio::test]
async fn the_tombstone_of_an_agent_pod_carries_the_last_account_the_source_named() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let (meter, _, _) = agent_meter(erase_accounts(Recording(asked, Some("acct-agent"))));
    meter.pass(&[agent_pod_facts("ns-b", 600)], 1_000).await;
    let t = meter
        .tombstone_of(&closed_agent_pod(), 2_000)
        .await
        .expect("the pod has minutes left and can be attributed");
    assert_eq!(t.pod_kind, PodKind::Agent);
    assert_eq!(t.namespace, "ns-b");
    assert_eq!(t.subject.as_deref(), Some("acct-agent"));
}

#[tokio::test]
async fn a_tombstone_keeps_the_pods_own_account_not_the_services_latest() {
    struct Switch(Arc<Mutex<&'static str>>);
    impl AccountSource for Switch {
        async fn account(&self, _: &PodRef) -> Result<Option<String>, AccountUnavailable> {
            let answer = *self.0.lock().await;
            Ok(Some(answer.to_owned()))
        }
    }
    let answer = Arc::new(Mutex::new("acct-a"));
    let (meter, _, _) = agent_meter(erase_accounts(Switch(answer.clone())));
    let mut first = agent_pod_facts("ns-b", 600);
    first.uid = "uid-a".into();
    meter.pass(&[first.clone()], 1_000).await;
    // The service is re-created with another account and a new pod of the same name is seen first in the next
    // pass: the old pod's minutes must still be the old account's.
    *answer.lock().await = "acct-b";
    let mut second = agent_pod_facts("ns-b", 600);
    second.uid = "uid-b".into();
    meter.pass(&[second], 1_000).await;
    let mut closed = first;
    closed.phase = "Succeeded".into();
    closed.finished_at = Some(2_000);
    let t = meter
        .tombstone_of(&closed, 2_000)
        .await
        .expect("the pod has minutes left and can be attributed");
    assert_eq!(
        t.subject.as_deref(),
        Some("acct-a"),
        "the pod's own account, not the service's latest"
    );
}

/// The positive test above is the one that fails on the code before the remediation (the subject was always
/// `None`); this one guards the clear, which the old code could not tell from "never known".
#[tokio::test]
async fn the_tombstone_of_an_agent_pod_whose_account_was_cleared_has_none() {
    struct Switch(Arc<Mutex<Option<&'static str>>>);
    impl AccountSource for Switch {
        async fn account(&self, _: &PodRef) -> Result<Option<String>, AccountUnavailable> {
            Ok(self.0.lock().await.map(str::to_owned))
        }
    }
    let answer = Arc::new(Mutex::new(Some("acct-agent")));
    let (meter, _, _) = agent_meter(erase_accounts(Switch(answer.clone())));
    meter.pass(&[agent_pod_facts("ns-b", 600)], 1_000).await;
    *answer.lock().await = None;
    meter.pass(&[agent_pod_facts("ns-b", 600)], 1_200).await;
    let t = meter
        .tombstone_of(&closed_agent_pod(), 2_000)
        .await
        .expect("the pod has minutes left and can be attributed");
    assert_eq!(t.subject, None);
}
