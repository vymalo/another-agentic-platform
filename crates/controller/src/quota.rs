//! The run pods' quota as the operator's own gauge (AD-080, ANR-1551).
//!
//! The operator makes one `ResourceQuota` per agent with run pods, all scoped to the same priority class, so the agents
//! of one namespace share the tighter of them. This loop reads the quotas it made back from the API server and
//! publishes `aap_run_pods_quota` by `state` (`used` or `hard`), **summed over the namespaces this replica watches**
//! and with no `namespace` label: a namespace name is not a closed set (K4), and the panel shows the deployment's
//! total. It runs only while this replica leads, and clears the series when it stops, so a follower publishes nothing
//! and the panel's `max` is the holder's total rather than a stale copy.
//!
//! The chart grants the operator `list` on `resourcequotas` only with `runPods` on, so the loop is composed only then.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use aap_ports::{LeaderElection, Leadership};
use futures::StreamExt;
use k8s_openapi::api::core::v1::ResourceQuota;
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use kube::Client;
use kube::api::{Api, ListParams};
use tokio::sync::watch;

use crate::metrics::{Metrics, name};
use aap_meter::metering::{AGENT_MANAGED_BY, MANAGED_BY_LABEL};

/// How often the quota is read back. Only the pods a coder makes move it, and a scrape is every minute at most.
pub const QUOTA_PERIOD: Duration = Duration::from_secs(30);

/// The `state` values of [`name::RUN_PODS_QUOTA`], a closed set.
pub const USED: &str = "used";
/// The hard count: what the quota allows in all.
pub const HARD: &str = "hard";

/// The run pods' quota, summed over the namespaces read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QuotaUsage {
    /// Pods the quotas count as in use.
    pub used: u64,
    /// Pods the quotas allow in all.
    pub hard: u64,
}

/// The label selector of the quotas the operator made: the run pods' ones carry its `managed-by` label.
fn selector() -> String {
    format!("{MANAGED_BY_LABEL}={AGENT_MANAGED_BY}")
}

/// The `pods` count of a quota's map: 0 when it is absent or not a whole number.
fn pods(map: Option<&BTreeMap<String, Quantity>>) -> u64 {
    map.and_then(|m| m.get("pods"))
        .and_then(|q| q.0.parse().ok())
        .unwrap_or(0)
}

/// Read the run pods' quotas in `scopes` (a namespace each; an empty string is every namespace) and sum their `pods`
/// counts. A quota the API server has not accepted yet has no `status.hard`, so its `spec.hard` is read instead.
///
/// # Errors
///
/// The first listing that fails. The last value is kept by [`watch_run_pods_quota`] and the next period tries again.
pub async fn read_run_pods_quota(
    client: &Client,
    scopes: &[String],
) -> Result<QuotaUsage, kube::Error> {
    let mut usage = QuotaUsage::default();
    let selector = selector();
    for scope in scopes {
        let api = if scope.is_empty() {
            Api::<ResourceQuota>::all(client.clone())
        } else {
            Api::<ResourceQuota>::namespaced(client.clone(), scope)
        };
        for quota in api.list(&ListParams::default().labels(&selector)).await? {
            let hard = quota
                .status
                .as_ref()
                .and_then(|s| s.hard.as_ref())
                .or_else(|| quota.spec.as_ref().and_then(|s| s.hard.as_ref()));
            usage.used = usage
                .used
                .saturating_add(pods(quota.status.as_ref().and_then(|s| s.used.as_ref())));
            usage.hard = usage.hard.saturating_add(pods(hard));
        }
    }
    Ok(usage)
}

/// Drop both lines of [`name::RUN_PODS_QUOTA`]: a replica that does not lead publishes nothing.
fn clear(metrics: &Metrics) {
    metrics.clear(name::RUN_PODS_QUOTA, &[("state", USED)]);
    metrics.clear(name::RUN_PODS_QUOTA, &[("state", HARD)]);
}

/// Publish the run pods' quota every `period` while this replica leads, and clear it when it does not, until `stop`
/// is true.
///
/// The leadership is **followed** as well as polled: a replica that loses the election clears at once instead of
/// keeping its last pair until the end of the period, which would race the new holder's value in the panel's `max`
/// (the review of #245). An election that keeps no stream of its own (one replica) is polled, as before.
pub async fn watch_run_pods_quota(
    client: Client,
    scopes: Vec<String>,
    leader: Arc<dyn LeaderElection>,
    metrics: Arc<Metrics>,
    period: Duration,
    mut stop: watch::Receiver<bool>,
) {
    let mut changes = leader.following();
    let mut followed = true;
    loop {
        if leader.is_leader() {
            match read_run_pods_quota(&client, &scopes).await {
                Ok(usage) => {
                    metrics.set(name::RUN_PODS_QUOTA, &[("state", USED)], usage.used);
                    metrics.set(name::RUN_PODS_QUOTA, &[("state", HARD)], usage.hard);
                }
                // The last value stays: the quota is the deployment's object and a failed read is not a zero. The
                // next period tries again.
                Err(error) => tracing::warn!("reading the run pods' quota failed: {error}"),
            }
        } else {
            clear(&metrics);
        }
        tokio::select! {
            () = tokio::time::sleep(period) => {}
            _ = stop.wait_for(|s| *s) => {
                clear(&metrics);
                return;
            }
            change = changes.next(), if followed => match change {
                Some(Leadership::Follower) => clear(&metrics),
                Some(Leadership::Leader) => {}
                // The stream is over: poll `is_leader` from here on, as a single replica does.
                None => followed = false,
            },
        }
    }
}
