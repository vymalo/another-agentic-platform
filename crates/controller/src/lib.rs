//! The reconcilers of the v0 operator (§59a, "Reconciliation"): kube-rs controllers for
//! `AgentService` and `AgentConfig`, generic over [`aap_ports::RuntimeProvider`] and
//! [`aap_ports::StoreProvisioner`] (AD-020).
//!
//! * [`Operator`] wires the two controllers to their triggers and runs them.
//! * [`Operator::with_leader`] gates every pass on a [`LeaderElection`](aap_ports::LeaderElection) (K7a): a
//!   replica that does not hold the election writes nothing, and looks again in [`FOLLOWER_RECHECK`].
//! * [`services_of_endpoint`], [`services_of_provider`], [`services_of_tool_universe`], [`services_of_security_profile`],
//!   [`services_of_access_policy`] and [`services_of_environment`] say which services a changed `ModelEndpoint`,
//!   `ToolProvider`, `ToolUniverse`, `SecurityProfile`, `AccessPolicy` or `AgentEnvironment` concerns, for the watches the
//!   operator runs.
//! * [`reconcile_endpoint`] and [`reconcile_provider`] write the status of the shared kinds (K2): who uses them, whether they
//!   are valid, whether their agents are `Ready`.
//! * [`reconcile_service`] and [`reconcile_config`] are one pass each, public so that a test can drive
//!   them against the `Memory` providers and a fake API server.
//! * [`derive`](mod@derive) is the pure part: what a pass saw, as conditions and a state.
//! * [`ReflectorDirectory`] is the [`aap_ports::AgentDirectory`] the registry (S7) will read.
//!
//! No Kubernetes type is in a port's signature: `kube` appears here, in the controller, which is
//! its job. The provider-specific owner reference travels as an opaque handle the composition root
//! knows how to make ([`OwnerOf`]).

#![warn(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod audience;
mod cell;
mod config;
mod context;
pub mod derive;
mod directory;
mod error;
mod leader_gauge;
pub use aap_meter::metering;
mod tombstones;
pub use tombstones::{
    CONFIGMAP as TOMBSTONE_CONFIGMAP, KubeTombstones, MAX_BYTES as TOMBSTONE_MAX_BYTES,
    name_for as tombstone_configmap_name,
};
mod idle;
mod metrics;
mod operator;
mod options;
mod pass;
mod quota;
mod retention;
mod revision_snapshot;
mod revisions;
mod route;
mod service;
mod shared;
use idle::sleeper;
pub use idle::{sleep, wake};
mod watches;

pub use aap_meter::{
    AccountFn, DEFAULT_PERIOD as METER_PERIOD, DEFAULT_SKEW_SECS, MAX_EVENTS_PER_PASS,
    MAX_OWNER_DEPTH, Meter, MeterConfig, OutcomesFn, OwnerFn, OwnerObject, SinkFn, TombstonesFn,
    erase_accounts, erase_sink, erase_sink_with_outcomes, erase_tombstones, facts_of, kube_owners,
};
pub use audience::{ResolvedAudience, resolve_audience};
pub use config::{config_error_policy, reconcile_config};
pub use context::{
    Clock, ConfigContext, Context, FIELD_MANAGER, FINALIZER, OwnerOf, backoff, system_clock,
};
pub use directory::ReflectorDirectory;
pub use error::Error;
pub use leader_gauge::watch_leader_transitions;
pub use metrics::{Metrics, name as metric};
pub use operator::{FOLLOWER_RECHECK, Operator, Readiness};
pub use options::{Activator, Options, Probe, REVISIONS_KEEP, RegistryMode, Resync};
pub use quota::{HARD, QUOTA_PERIOD, QuotaUsage, USED, read_run_pods_quota, watch_run_pods_quota};
pub use retention::{DEFAULT_AFTER_DELETE, Retention, Swept, sweep};
pub use route::{ROUTE_RESYNC, RouteContext, RouteProviders, reconcile_route, route_error_policy};
pub use service::{reconcile_service, service_error_policy};
pub use shared::{
    RESYNC, SharedContext, endpoint_error_policy, provider_error_policy, reconcile_endpoint,
    reconcile_provider,
};
pub use sleeper::{
    ActivityFn, DEFAULT_POLL, Outcome as SleepOutcome, Sleepers, erase as erase_activity,
    step as sleep_step,
};
pub use watches::{
    services_of_access_policy, services_of_endpoint, services_of_environment, services_of_provider,
    services_of_security_profile, services_of_tool_universe,
};
