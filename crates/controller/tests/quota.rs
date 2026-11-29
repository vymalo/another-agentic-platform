//! ANR-1551: `aap_run_pods_quota`, the run pods' quota as the operator's own gauge (AD-080).
//!
//! The fake API server is the one the controller's tests use: the loop lists `/api/v1/namespaces/<ns>/resourcequotas`
//! by the operator's `managed-by` label, so a quota another object made is not counted.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::sync::Arc;
use std::time::Duration;

use aap_controller::{Metrics, metric};
use aap_ports::AlwaysLeader;
use aap_ports::LeaderElection;
use aap_ports::memory::MemoryElection;
use aap_ports::testkit::{LeaderElectionUnderTest, unique};
use serde_json::{Value, json};
use support::Fake;
use tokio::sync::watch;

/// A `ResourceQuota` the operator made for a service with run pods.
fn quota(ns: &str, name: &str, used: u64, hard: u64) -> Value {
    json!({
        "apiVersion": "v1",
        "kind": "ResourceQuota",
        "metadata": {
            "name": name,
            "namespace": ns,
            "labels": {"app.kubernetes.io/managed-by": "aap-operator"},
        },
        "spec": {"hard": {"pods": hard.to_string(), "limits.memory": "8Gi"}},
        "status": {
            "used": {"pods": used.to_string()},
            "hard": {"pods": hard.to_string(), "limits.memory": "8Gi"},
        },
    })
}

fn value(metrics: &Metrics, state: &str) -> Option<u64> {
    metrics.gauge(metric::RUN_PODS_QUOTA, &[("state", state)])
}

async fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    for _ in 0..500 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for: {what}");
}

#[tokio::test]
async fn the_quota_moves_once_per_observation() {
    let fake = Fake::new();
    fake.put_quota(quota("team", "chat-run-pods", 1, 4));
    let metrics = Arc::new(Metrics::new());
    let (stop, stopped) = watch::channel(false);
    let loop_done = tokio::spawn(aap_controller::watch_run_pods_quota(
        fake.client(),
        vec!["team".to_owned(), "other".to_owned()],
        Arc::new(AlwaysLeader::default()),
        metrics.clone(),
        Duration::from_millis(20),
        stopped,
    ));

    eventually("the quota to be read", || {
        value(&metrics, "used") == Some(1)
    })
    .await;
    assert_eq!(value(&metrics, "hard"), Some(4));

    // The coder made another pod: the next observation moves the gauge, and only the observation does.
    fake.put_quota(quota("team", "chat-run-pods", 2, 4));
    eventually("the quota to move", || value(&metrics, "used") == Some(2)).await;

    // A second namespace's quota is added to the same total: no label names it.
    fake.put_quota(quota("other", "coder-run-pods", 3, 6));
    eventually("the total across namespaces", || {
        value(&metrics, "used") == Some(5) && value(&metrics, "hard") == Some(10)
    })
    .await;

    let _ = stop.send(true);
    let _ = tokio::time::timeout(Duration::from_secs(10), loop_done).await;
    assert_eq!(
        value(&metrics, "used"),
        None,
        "a stopped loop leaves no gauge"
    );
}

/// A replica that loses the election clears **at once**, not at the end of its period: the panel's `max` must not
/// see a stale copy beside the new holder's value (the review of #245). The period is an hour, so the poll cannot be
/// what clears the line.
#[tokio::test(start_paused = true)]
async fn a_demoted_leader_stops_publishing_at_once() {
    let fake = Fake::new();
    fake.put_quota(quota("team", "chat-run-pods", 1, 4));
    let metrics = Arc::new(Metrics::new());
    let a = MemoryElection::new(&unique("demote"), "a");
    let b = LeaderElectionUnderTest::candidate(&a, "b");
    let campaign_a = tokio::spawn(a.clone().run(Box::pin(std::future::pending::<()>())));
    let campaign_b = tokio::spawn(b.clone().run(Box::pin(std::future::pending::<()>())));
    eventually("a to lead", || a.is_leader()).await;

    let (stop, stopped) = watch::channel(false);
    let loop_done = tokio::spawn(aap_controller::watch_run_pods_quota(
        fake.client(),
        vec!["team".to_owned()],
        Arc::new(a.clone()),
        metrics.clone(),
        Duration::from_secs(3600),
        stopped,
    ));
    eventually("the gauge to be published", || {
        value(&metrics, "used") == Some(1)
    })
    .await;

    a.kill().await;
    eventually("the demoted replica to clear its lines", || {
        value(&metrics, "used").is_none() && value(&metrics, "hard").is_none()
    })
    .await;

    let _ = stop.send(true);
    let _ = tokio::time::timeout(Duration::from_secs(10), loop_done).await;
    campaign_a.abort();
    campaign_b.abort();
}

#[tokio::test]
async fn a_follower_publishes_nothing_and_reads_nothing() {
    let fake = Fake::new();
    fake.put_quota(quota("team", "chat-run-pods", 1, 4));
    let metrics = Arc::new(Metrics::new());
    // A candidate whose campaign nobody runs: it never leads.
    let election = MemoryElection::new(&unique("quota"), "follower");
    let (stop, stopped) = watch::channel(false);
    let loop_done = tokio::spawn(aap_controller::watch_run_pods_quota(
        fake.client(),
        vec!["team".to_owned()],
        Arc::new(election),
        metrics.clone(),
        Duration::from_millis(20),
        stopped,
    ));

    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(value(&metrics, "used"), None);
    assert_eq!(value(&metrics, "hard"), None);
    assert!(
        fake.calls()
            .iter()
            .all(|call| !call.path.contains("resourcequotas")),
        "a follower asked for the quota: {:?}",
        fake.calls()
    );

    let _ = stop.send(true);
    let _ = tokio::time::timeout(Duration::from_secs(10), loop_done).await;
}
