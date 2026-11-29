//! `aap_leader_lease_transitions`: the API server's `leaseTransitions` on the `Lease` the election holds, sampled by
//! the **leader only** (AD-080, ANR-1551).
//!
//! The election already sees the value — every pass of its loop reads the `Lease`, and a takeover writes one more —
//! so this is a follower of [`LeaderElection::following`], not a second reader of the API server. It publishes the
//! value while this replica leads and **clears it when it stops**: a follower that kept the last value it read would
//! publish a stale count over the holder's, and a panel cannot tell the two apart. The series therefore has no labels
//! and no line on a follower: a gap means no leader.

use std::sync::Arc;

use aap_ports::{LeaderElection, Leadership};
use futures::StreamExt;
use tokio::sync::watch;

use crate::metrics::{Metrics, name};

/// Follow `leader`'s changes until `stop` is true, publishing [`name::LEADER_LEASE_TRANSITIONS`] while it leads.
///
/// An election that keeps no record of transitions (`lease_transitions` is `None`: one replica, no `Lease`) publishes
/// nothing at all, so a deployment without leader election has no series rather than a made-up zero.
pub async fn watch_leader_transitions(
    leader: Arc<dyn LeaderElection>,
    metrics: Arc<Metrics>,
    mut stop: watch::Receiver<bool>,
) {
    let mut changes = leader.following();
    loop {
        tokio::select! {
            _ = stop.wait_for(|s| *s) => {
                metrics.clear(name::LEADER_LEASE_TRANSITIONS, &[]);
                return;
            }
            change = changes.next() => match change {
                Some(Leadership::Leader) => match leader.lease_transitions() {
                    Some(value) => metrics.set(name::LEADER_LEASE_TRANSITIONS, &[], value),
                    None => metrics.clear(name::LEADER_LEASE_TRANSITIONS, &[]),
                },
                Some(Leadership::Follower) => {
                    metrics.clear(name::LEADER_LEASE_TRANSITIONS, &[]);
                }
                // The election is gone: nothing more will change.
                None => return,
            },
        }
    }
}
