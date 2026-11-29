//! ANR-1551: `aap_leader_lease_transitions`, the API server's `leaseTransitions` sampled by the leader only
//! (AD-080). A forced holder change is the transition; a follower publishes nothing.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use aap_controller::{Metrics, metric};
use aap_ports::LeaderElection;
use aap_ports::memory::MemoryElection;
use aap_ports::testkit::{LeaderElectionUnderTest, unique};
use tokio::sync::{oneshot, watch};

fn value(metrics: &Metrics) -> Option<u64> {
    metrics.gauge(metric::LEADER_LEASE_TRANSITIONS, &[])
}

async fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    for _ in 0..1000 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for: {what}");
}

#[tokio::test(start_paused = true)]
async fn the_value_moves_once_per_transition_and_a_follower_publishes_nothing() {
    let election = MemoryElection::new(&unique("gauge"), "a");
    let follower = LeaderElectionUnderTest::candidate(&election, "b");
    let a_metrics = Arc::new(Metrics::new());
    let b_metrics = Arc::new(Metrics::new());
    let (stop_a, stopped_a) = watch::channel(false);
    let (stop_b, stopped_b) = watch::channel(false);
    let (stop_campaign_a, campaign_a_stop) = oneshot::channel::<()>();
    let (stop_campaign_b, campaign_b_stop) = oneshot::channel::<()>();

    let campaign_a = tokio::spawn(election.clone().run(Box::pin(async move {
        let _ = campaign_a_stop.await;
    })));
    let campaign_b = tokio::spawn(follower.clone().run(Box::pin(async move {
        let _ = campaign_b_stop.await;
    })));
    let gauge_a = tokio::spawn(aap_controller::watch_leader_transitions(
        Arc::new(election.clone()),
        a_metrics.clone(),
        stopped_a,
    ));
    let gauge_b = tokio::spawn(aap_controller::watch_leader_transitions(
        Arc::new(follower.clone()),
        b_metrics.clone(),
        stopped_b,
    ));

    eventually("the first candidate to hold the election", || {
        election.is_leader()
    })
    .await;
    eventually("the holder's gauge", || value(&a_metrics) == Some(0)).await;
    assert_eq!(
        value(&b_metrics),
        None,
        "a follower published a value it read"
    );

    // The holder is killed: the lease is free, the second candidate takes it, and the count moves **once**.
    election.kill().await;
    eventually("the second candidate to hold the election", || {
        follower.is_leader()
    })
    .await;
    eventually("the new holder's gauge", || value(&b_metrics) == Some(1)).await;
    assert_eq!(
        value(&a_metrics),
        None,
        "the old holder kept publishing its stale value"
    );

    // A renewal is not a transition: several of the new holder's renewals, and the value stays.
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(value(&b_metrics), Some(1));

    let _ = stop_a.send(true);
    let _ = stop_b.send(true);
    let _ = stop_campaign_a.send(());
    let _ = stop_campaign_b.send(());
    let _ = tokio::time::timeout(Duration::from_secs(10), gauge_a).await;
    let _ = tokio::time::timeout(Duration::from_secs(10), gauge_b).await;
    let _ = tokio::time::timeout(Duration::from_secs(10), campaign_a).await;
    let _ = tokio::time::timeout(Duration::from_secs(10), campaign_b).await;
    assert_eq!(value(&b_metrics), None, "a stopped loop leaves no gauge");
}
