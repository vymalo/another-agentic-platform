//! The waker against a fake API server: the conformance suite of `aap-ports`, and what only the adapter shows (the patch it
//! writes, the object states that are and are not `Ready`, the agent's own timeout, cancellation).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::time::Duration;

use aap_activator_kubernetes::{FIELD_MANAGER, KubernetesWaker};
use aap_ports::testkit::WakerUnderTest;
use aap_ports::{RefusedReason, Route, RuntimeId, WakeError, WakeOutcome, Waker};
use serde_json::json;
use support::{Fake, agent, ready, sleeping};

fn id() -> RuntimeId {
    RuntimeId::new("team-a", "coder")
}

fn setup() -> (Fake, KubernetesWaker) {
    let fake = Fake::new();
    let waker = KubernetesWaker::new(fake.client());
    (fake, waker)
}

// ------------------------------------------------------------------------------------------------ the conformance suite

/// The scripts of the suite, written into the fake: a sleeping agent a pretend operator wakes, one nobody wakes (with the
/// shortest timeout, so the suite waits a second and not a minute), one the API cannot be read for, a suspended one, none.
struct Harness {
    fake: Fake,
    waker: KubernetesWaker,
}

impl Waker for Harness {
    async fn wake(&self, agent: &RuntimeId) -> Result<WakeOutcome, WakeError> {
        self.waker.wake(agent).await
    }
}

impl WakerUnderTest for Harness {
    async fn script_ready(&self, agent: &RuntimeId) {
        self.fake.put(sleeping(agent.scope(), agent.name()));
        self.fake
            .wakes_after(agent.scope(), agent.name(), Duration::from_millis(5));
    }

    async fn script_timed_out(&self, agent: &RuntimeId) {
        let mut object = sleeping(agent.scope(), agent.name());
        object["spec"]["scaling"]["wakeTimeout"] = json!("1s");
        self.fake.put(object);
    }

    async fn script_failure(&self, agent: &RuntimeId) {
        self.fake.put(sleeping(agent.scope(), agent.name()));
        self.fake.fail_get(agent.scope(), agent.name(), 500);
    }

    async fn script_refuse(&self, agent: &RuntimeId, why: RefusedReason) {
        // `Unknown` is no object at all; `Suspended` is a suspended one.
        if why == RefusedReason::Suspended {
            let mut object = sleeping(agent.scope(), agent.name());
            object["spec"]["suspend"] = json!(true);
            self.fake.put(object);
        }
    }
}

async fn make() -> Option<Harness> {
    let (fake, waker) = setup();
    Some(Harness { fake, waker })
}
aap_ports::waker_conformance!(make);

// ------------------------------------------------------------------------------------------------ what the adapter writes

#[tokio::test]
async fn a_sleeping_agent_is_asked_to_wake_with_one_merge_patch_of_the_annotation() {
    let (fake, waker) = setup();
    fake.put(sleeping("team-a", "coder"));
    fake.wakes_after("team-a", "coder", Duration::from_millis(5));
    assert_eq!(waker.wake(&id()).await.unwrap(), WakeOutcome::Ready);

    let patches = fake.patches();
    assert_eq!(patches.len(), 1, "one patch");
    let patch = &patches[0];
    assert_eq!(
        patch.path,
        "/apis/agents.vymalo.com/v1alpha1/namespaces/team-a/agentservices/coder"
    );
    assert_eq!(
        patch.content_type.as_deref(),
        Some("application/merge-patch+json")
    );
    assert!(
        patch
            .query
            .contains(&format!("fieldManager={FIELD_MANAGER}")),
        "{}",
        patch.query
    );
    let body = patch.body.as_ref().unwrap();
    assert_eq!(body.as_object().unwrap().len(), 1, "only metadata: {body}");
    let annotations = body["metadata"].as_object().unwrap();
    assert_eq!(annotations.len(), 1, "only annotations: {body}");
    let at = body["metadata"]["annotations"]["agents.vymalo.com/wake-at"]
        .as_str()
        .unwrap();
    assert_eq!(
        body["metadata"]["annotations"].as_object().unwrap().len(),
        1
    );
    assert!(
        at.len() <= 64 && at.ends_with('Z') && at.parse::<k8s_openapi::jiff::Timestamp>().is_ok(),
        "an RFC 3339 instant that fits the 64 bytes the status keeps: {at}"
    );
}

#[tokio::test]
async fn an_awake_agent_is_ready_at_once_with_no_patch() {
    let (fake, waker) = setup();
    fake.put(ready("team-a", "coder"));
    assert_eq!(waker.wake(&id()).await.unwrap(), WakeOutcome::Ready);
    assert!(fake.patches().is_empty(), "nothing was written");
    assert_eq!(fake.calls().len(), 1, "one read and nothing else");
}

/// A released service: `production` (the default) is `coder-r1` and `staging` is `coder-r2`. Both are listed in the status.
fn released(r1_ready: i32, r2_ready: i32) -> serde_json::Value {
    let mut o = ready("team-a", "coder");
    o["spec"]["release"] = json!({
        "defaultChannel": "production",
        "channels": {
            "production": {"configRef": {"name": "a"}},
            "staging": {"configRef": {"name": "b"}},
        },
    });
    o["status"]["channels"] = json!({"production": "coder-r1", "staging": "coder-r2"});
    o["status"]["revisions"] = json!([
        {"name": "coder-r2", "digest": "sha256:b", "phase": "Current", "readyReplicas": r2_ready},
        {"name": "coder-r1", "digest": "sha256:a", "phase": "Current", "readyReplicas": r1_ready},
    ]);
    o
}

fn revision(name: &str) -> Route {
    Route::Revision(name.to_owned())
}

#[tokio::test]
async fn a_revision_that_has_a_ready_pod_is_ready_at_once_with_no_patch() {
    let (fake, waker) = setup();
    fake.put(released(1, 1));
    for name in ["coder-r1", "coder-r2"] {
        assert_eq!(
            waker.wake_route(&id(), &revision(name)).await.unwrap(),
            WakeOutcome::Ready,
            "{name}"
        );
    }
    assert!(fake.patches().is_empty(), "nothing was written");
}

#[tokio::test]
async fn a_wake_waits_for_the_revision_it_is_for_and_not_for_the_default() {
    let (fake, waker) = setup();
    // The default revision is up; `coder-r2` has no ready pod.
    fake.put(released(1, 0));
    assert_eq!(
        waker
            .wake_route(&id(), &revision("coder-r1"))
            .await
            .unwrap(),
        WakeOutcome::Ready
    );
    assert!(fake.patches().is_empty());
    let wake = tokio::spawn({
        let waker = waker.clone();
        async move { waker.wake_route(&id(), &revision("coder-r2")).await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!wake.is_finished(), "r2 is not ready: the wake waits");
    let mut up = released(1, 1);
    let status = up["status"].take();
    fake.set_status("team-a", "coder", Some(status));
    assert_eq!(wake.await.unwrap().unwrap(), WakeOutcome::Ready);
    assert_eq!(fake.patches().len(), 1, "the wake was asked for once");
}

#[tokio::test]
async fn a_revision_of_a_sleeping_service_is_not_ready_whatever_its_pods_say() {
    let (fake, waker) = setup();
    let mut object = released(1, 1);
    object["status"]["sleep"] =
        json!({"since": "2026-12-09T08:00:00Z", "wakeAtSeen": "2026-12-09T07:00:00Z"});
    fake.put(object);
    fake.wakes_after("team-a", "coder", Duration::from_millis(5));
    assert_eq!(
        waker
            .wake_route(&id(), &revision("coder-r2"))
            .await
            .unwrap(),
        WakeOutcome::Ready
    );
    assert_eq!(fake.patches().len(), 1, "a sleep record is a wake not over");
}

#[tokio::test]
async fn a_ready_runtime_that_still_holds_a_sleep_record_is_woken_not_ready() {
    let (fake, waker) = setup();
    let mut object = sleeping("team-a", "coder");
    object["status"]["runtime"]["phase"] = json!("Ready");
    fake.put(object);
    fake.wakes_after("team-a", "coder", Duration::from_millis(5));
    assert_eq!(waker.wake(&id()).await.unwrap(), WakeOutcome::Ready);
    assert_eq!(
        fake.patches().len(),
        1,
        "a record with a Ready phase is a wake that has not ended"
    );
    let status = &fake.get("team-a", "coder").unwrap()["status"];
    assert!(
        status.get("sleep").is_none(),
        "the pretend operator removed the record: {status}"
    );
}

#[tokio::test]
async fn an_awake_agent_that_is_not_ready_yet_is_followed_to_ready() {
    let (fake, waker) = setup();
    let mut object = agent("team-a", "coder");
    object["status"] =
        json!({"runtime": {"provider": "kubernetes", "phase": "Provisioning", "replicas": 0}});
    fake.put(object);
    let wake = tokio::spawn({
        let waker = waker.clone();
        async move { waker.wake(&id()).await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    fake.set_status(
        "team-a",
        "coder",
        Some(json!({"runtime": {"provider": "kubernetes", "phase": "Ready", "replicas": 1}})),
    );
    assert_eq!(wake.await.unwrap().unwrap(), WakeOutcome::Ready);
}

// ------------------------------------------------------------------------------------------------ the refusals and failures

#[tokio::test]
async fn no_such_agent_is_unknown_and_a_suspended_one_is_never_woken() {
    let (fake, waker) = setup();
    assert!(matches!(
        waker.wake(&id()).await,
        Err(WakeError::Refused(RefusedReason::Unknown))
    ));
    let mut object = sleeping("team-a", "coder");
    object["spec"]["suspend"] = json!(true);
    fake.put(object);
    assert!(matches!(
        waker.wake(&id()).await,
        Err(WakeError::Refused(RefusedReason::Suspended))
    ));
    assert!(
        fake.patches().is_empty(),
        "a suspended agent is not written to"
    );
}

#[tokio::test]
async fn a_404_that_does_not_name_the_agent_is_not_unknown() {
    // The API server's 404 for a resource it does not serve has no `details`: that is an operator that is not installed.
    let (fake, waker) = setup();
    fake.put(sleeping("team-a", "coder"));
    fake.fail_get("team-a", "coder", 404);
    assert!(matches!(
        waker.wake(&id()).await,
        Err(WakeError::Unavailable(_))
    ));
}

#[tokio::test]
async fn every_other_failure_of_the_api_is_unavailable() {
    for code in [401, 403, 429, 500, 503] {
        let (fake, waker) = setup();
        fake.put(sleeping("team-a", "coder"));
        fake.fail_get("team-a", "coder", code);
        let err = waker.wake(&id()).await.unwrap_err();
        assert!(matches!(err, WakeError::Unavailable(_)), "{code}: {err:?}");
    }
}

#[tokio::test]
async fn an_agent_deleted_while_waiting_is_unknown_and_one_suspended_is_suspended() {
    let (fake, waker) = setup();
    fake.put(sleeping("team-a", "coder"));
    let wake = tokio::spawn({
        let waker = waker.clone();
        async move { waker.wake(&id()).await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    fake.remove("team-a", "coder");
    assert!(matches!(
        wake.await.unwrap(),
        Err(WakeError::Refused(RefusedReason::Unknown))
    ));

    fake.put(sleeping("team-a", "coder"));
    let wake = tokio::spawn({
        let waker = waker.clone();
        async move { waker.wake(&id()).await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut object = fake.get("team-a", "coder").unwrap();
    object["spec"]["suspend"] = json!(true);
    fake.put(object);
    assert!(matches!(
        wake.await.unwrap(),
        Err(WakeError::Refused(RefusedReason::Suspended))
    ));
}

// ------------------------------------------------------------------------------------------------ the deadline

/// The time a wake took, in the paused clock of the test: the fake's own waits are timers too, so the clock moves exactly as far
/// as the wake's deadline asks.
async fn timed(waker: &KubernetesWaker) -> (WakeOutcome, Duration) {
    let started = tokio::time::Instant::now();
    let outcome = waker.wake(&id()).await.unwrap();
    (outcome, started.elapsed())
}

#[tokio::test(start_paused = true)]
async fn the_deadline_is_the_agents_own_wake_timeout_and_60_seconds_when_it_has_none() {
    for (timeout, want) in [
        (Some("90s"), 90),
        (Some("5m"), 300),
        (Some("5s"), 5),
        (None, 60),
        // A value the CRD would have refused is the default too.
        (Some("soon"), 60),
        (Some("0s"), 60),
    ] {
        let (fake, waker) = setup();
        let mut object = sleeping("team-a", "coder");
        if let Some(timeout) = timeout {
            object["spec"]["scaling"]["wakeTimeout"] = json!(timeout);
        }
        fake.put(object);
        let (outcome, took) = timed(&waker).await;
        assert_eq!(outcome, WakeOutcome::TimedOut, "{timeout:?}");
        assert!(
            took >= Duration::from_secs(want) && took < Duration::from_secs(want + 1),
            "{timeout:?}: {took:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_wake_that_comes_before_the_deadline_is_ready() {
    let (fake, waker) = setup();
    let mut object = sleeping("team-a", "coder");
    object["spec"]["scaling"]["wakeTimeout"] = json!("30s");
    fake.put(object);
    fake.wakes_after("team-a", "coder", Duration::from_secs(12));
    let (outcome, took) = timed(&waker).await;
    assert_eq!(outcome, WakeOutcome::Ready);
    assert!(
        took >= Duration::from_secs(12) && took < Duration::from_secs(14),
        "{took:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn dropping_the_wake_leaves_nothing_running() {
    let (fake, waker) = setup();
    fake.put(sleeping("team-a", "coder"));
    // The activator's own deadline drops the future long before the agent's.
    assert!(
        tokio::time::timeout(Duration::from_secs(2), waker.wake(&id()))
            .await
            .is_err()
    );
    let calls = fake.calls().len();
    assert_eq!(fake.patches().len(), 1, "the request was made once");
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(
        fake.calls().len(),
        calls,
        "no watch goes on after the future is gone"
    );
}

#[tokio::test(start_paused = true)]
async fn a_watch_that_keeps_failing_is_unavailable_not_a_wait_for_the_deadline() {
    let (fake, waker) = setup();
    fake.put(sleeping("team-a", "coder"));
    fake.fail_list(500);
    let err = waker.wake(&id()).await.unwrap_err();
    assert!(matches!(err, WakeError::Unavailable(_)), "{err:?}");
}
