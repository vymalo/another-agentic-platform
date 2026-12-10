//! The pod-minute meter (ANR-673, AD-069), apart from the reconcilers: what each pod ran, in whole minutes, as
//! [`aap_usage::PodMinuteEvent`]s for a [`aap_usage::UsageSink`].
//!
//! * [`metering`] is the pure part: a pod's facts in, the minutes due out. No clock, no client, no I/O.
//! * [`meter`] is the leader-gated loop: it lists the pods, asks an [`aap_usage::AccountSource`] whose minute it is,
//!   sends, tracks the collector's acknowledgements and keeps the facts of vanished pods as tombstones through an
//!   [`aap_usage::TombstoneStore`].
//! * [`Counters`] is where it counts ([`metric`] names the series); `aap-controller` gives it its own registry.
//!
//! This crate does not depend on `aap-controller`: the operator wires the meter in (`Operator::with_meter`).

#![warn(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod cell;
mod counters;
pub mod meter;
pub mod metering;
pub mod metric;

pub use counters::Counters;
#[cfg(any(test, feature = "testkit"))]
pub use counters::MemoryCounters;
pub use meter::{
    AccountFn, DEFAULT_PASS_DEADLINE, DEFAULT_PERIOD, DEFAULT_SKEW_SECS, MAX_EVENTS_PER_PASS,
    MAX_OWNER_DEPTH, Meter, MeterConfig, MeterLoop, OutcomesFn, OwnerFn, OwnerObject, SinkFn,
    TombstonesFn, erase_accounts, erase_sink, erase_sink_with_outcomes, erase_tombstones, facts_of,
    kube_owners, run,
};
