//! A few counters in the Prometheus text format. No client library: a counter is a number, and the
//! exposition format is lines of text.

use std::collections::BTreeMap;

use crate::cell::Cell;

/// The counters the controllers keep. Cheap to clone: share it in an `Arc`.
#[derive(Debug, Default)]
pub struct Metrics {
    series: Cell<BTreeMap<(&'static str, String), u64>>,
    gauges: Cell<BTreeMap<(&'static str, String), u64>>,
}

/// Names of the series, and what they count.
pub mod name {
    /// Passes of a reconciler, by `controller` and `result` (`ok` or `error`).
    pub const RECONCILES: &str = "aap_reconcile_total";
    /// Failed passes, by `controller` and the `class` of the error.
    pub const ERRORS: &str = "aap_reconcile_errors_total";
    /// Passes cut short for taking longer than `Options::pass_timeout`, by `controller`.
    pub const PASS_TIMEOUTS: &str = "aap_reconcile_timeouts_total";
    /// Status patches written, by `controller`.
    pub const STATUS_PATCHES: &str = "aap_status_patches_total";
    /// Services whose state changed, by the new `state`.
    pub const STATE_CHANGES: &str = "aap_service_state_changes_total";
    /// Ids heard from `RuntimeProvider::watch()`.
    pub const RUNTIME_SIGNALS: &str = "aap_runtime_signals_total";
    /// Services deleted: the finalizer ran `RuntimeProvider::delete` and the store's release.
    pub const SERVICES_DELETED: &str = "aap_services_deleted_total";
    /// Retained databases and volumes the retention sweep deleted.
    pub const RETENTION_PURGED: &str = "aap_retention_purged_total";
    /// Agents the idle loop scaled to zero (AD-058).
    pub const SLEEPS: &str = "aap_agent_sleeps_total";
    /// MCP probes of a `ToolProvider`, by `result` (ANR-1520): `Probed`, `NeedsHeader`, `Invalid`, `Unreachable`,
    /// `NotMcp` or `Timeout` — the words of `ProbeReason::as_str`, a closed set. `Reachable` is a status, and a
    /// dashboard cannot query a status.
    pub const TOOL_PROBE: &str = "aap_tool_probe_total";
    pub use aap_meter::metric::*;
    /// The API server's `leaseTransitions` on the `Lease` the election holds, sampled by the **leader only** and
    /// with no labels (AD-080, ANR-1551): a follower publishes nothing, so a gap means no leader.
    pub const LEADER_LEASE_TRANSITIONS: &str = "aap_leader_lease_transitions";
    /// Run pods in use against the quota's hard count, summed over the namespaces this operator watches, by
    /// `state` (`used` or `hard`) (AD-080, ANR-1551). No `namespace` label: a namespace name is not a closed set.
    pub const RUN_PODS_QUOTA: &str = "aap_run_pods_quota";
}

fn help(series: &str) -> &'static str {
    match series {
        name::RECONCILES => "Reconcile passes.",
        name::ERRORS => "Reconcile passes that failed, by error class.",
        name::PASS_TIMEOUTS => "Reconcile passes cut short for taking too long.",
        name::STATUS_PATCHES => "Status patches written.",
        name::STATE_CHANGES => "AgentService state changes, by the new state.",
        name::RUNTIME_SIGNALS => "Runtime ids reported by the provider's watch.",
        name::SERVICES_DELETED => "AgentServices whose runtime and store were released.",
        name::RETENTION_PURGED => {
            "Retained databases and volumes deleted after the retention period."
        }
        name::SLEEPS => "Agents scaled to zero after reporting no work.",
        name::TOOL_PROBE => "MCP probes of a ToolProvider, by result.",
        name::METER_EVENTS => "Pod-minute events handed to the usage sink.",
        name::METER_UNATTRIBUTED => "Pod-minutes with no line, by reason.",
        name::METER_BACKFILL_SKIPPED => "Pod-minutes older than the backfill bound, skipped.",
        name::METER_SEND_FAILURES => "Pod-minute events the usage sink refused.",
        name::METER_INVALID => "Pod-minute events the sink called invalid, dropped.",
        name::METER_ACCOUNT_FAILURES => "Account lookups that failed, the minutes held.",
        name::METER_OWNER_FAILURES => "Owner-chain lookups that failed, the minutes held.",
        name::METER_DELIVERED => "Pod-minute events the collector acknowledged.",
        name::METER_REFUSED => "Pod-minute events the collector refused for good.",
        name::METER_UNACKNOWLEDGED => {
            "Pod-minute events with no acknowledgement within the backfill bound, forgotten."
        }
        name::METER_TOMBSTONES_WRITTEN => "Tombstones written for vanished pods.",
        name::METER_TOMBSTONES_RELEASED => {
            "Tombstones deleted after their minutes were acknowledged."
        }
        name::METER_TOMBSTONES_RESTORED => "Tombstones read when this replica began to lead.",
        name::METER_TOMBSTONES_EXPIRED => "Tombstones deleted past the backfill bound.",
        name::METER_TOMBSTONES_UNBACKED => {
            "Vanished pods with no tombstone because the set is full."
        }
        name::METER_TOMBSTONES_UNREADABLE => "Tombstone records this version could not read, kept.",
        name::METER_TOMBSTONES_REFUSED => "Tombstone ConfigMaps refused as not the operator's.",
        name::METER_TOMBSTONES_INVALID => "Tombstone records that were not valid, dropped.",
        name::METER_HELD_EXPIRED => "Vanished pods held for want of a store, past the 24 h bound.",
        name::METER_TOMBSTONE_ERRORS => "Tombstone store calls that failed, by op.",
        name::LEADER_LEASE_TRANSITIONS => {
            "The lease's leaseTransitions, sampled by the leader only; a gap means no leader."
        }
        name::RUN_PODS_QUOTA => {
            "Run pods in use against the quota's hard count, by state (used or hard)."
        }
        _ => "",
    }
}

fn labels(pairs: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (i, (k, v)) in pairs.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(k);
        out.push_str("=\"");
        for c in v.chars() {
            match c {
                '\\' => out.push_str("\\\\"),
                '"' => out.push_str("\\\""),
                '\n' => out.push_str("\\n"),
                c => out.push(c),
            }
        }
        out.push('"');
    }
    out
}

impl aap_meter::Counters for Metrics {
    fn inc(&self, series: &'static str, labels: &[(&str, &str)]) {
        Metrics::inc(self, series, labels);
    }

    fn add(&self, series: &'static str, labels: &[(&str, &str)], n: u64) {
        Metrics::add(self, series, labels, n);
    }
}

impl Metrics {
    /// An empty set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add one to the series `series{labels}`.
    pub fn inc(&self, series: &'static str, label_pairs: &[(&str, &str)]) {
        self.series
            .with(|map| *map.entry((series, labels(label_pairs))).or_insert(0) += 1);
    }

    /// Add `n` to the series `series{labels}`. Adding 0 makes no series.
    pub fn add(&self, series: &'static str, label_pairs: &[(&str, &str)], n: u64) {
        if n == 0 {
            return;
        }
        self.series
            .with(|map| *map.entry((series, labels(label_pairs))).or_insert(0) += n);
    }

    /// The value of a series, 0 when it was never touched.
    pub fn get(&self, series: &'static str, label_pairs: &[(&str, &str)]) -> u64 {
        self.series.with(|map| {
            map.get(&(series, labels(label_pairs)))
                .copied()
                .unwrap_or(0)
        })
    }

    /// Set the gauge `series{labels}` to `value`, creating it if it is new. A gauge is replaced, never added
    /// to: it says what is true now (ANR-1551).
    pub fn set(&self, series: &'static str, label_pairs: &[(&str, &str)], value: u64) {
        self.gauges
            .with(|map| _ = map.insert((series, labels(label_pairs)), value));
    }

    /// Remove the gauge `series{labels}`: a scrape then has no line for it. A follower that loses the election
    /// clears the leader's gauge rather than publishing the value it last saw (ANR-1551).
    pub fn clear(&self, series: &'static str, label_pairs: &[(&str, &str)]) {
        self.gauges
            .with(|map| _ = map.remove(&(series, labels(label_pairs))));
    }

    /// The value of a gauge, `None` when it is not published.
    pub fn gauge(&self, series: &'static str, label_pairs: &[(&str, &str)]) -> Option<u64> {
        self.gauges
            .with(|map| map.get(&(series, labels(label_pairs))).copied())
    }

    /// The text of a scrape: the counters, then the gauges, each name with its `# HELP` and `# TYPE`.
    pub fn render(&self) -> String {
        let mut out = self
            .series
            .with(|counters| render_series(counters, "counter"));
        out.push_str(&self.gauges.with(|gauges| render_series(gauges, "gauge")));
        out
    }
}

/// The lines of one map, in name order, with one `# HELP`/`# TYPE` per series name.
fn render_series(map: &BTreeMap<(&'static str, String), u64>, kind: &str) -> String {
    let mut out = String::new();
    let mut last = "";
    for ((series, label_text), value) in map.iter() {
        if *series != last {
            out.push_str(&format!(
                "# HELP {series} {}\n# TYPE {series} {kind}\n",
                help(series)
            ));
            last = series;
        }
        if label_text.is_empty() {
            out.push_str(&format!("{series} {value}\n"));
        } else {
            out.push_str(&format!("{series}{{{label_text}}} {value}\n"));
        }
    }
    out
}
