//! The names of the series the meter counts (ANR-673, AD-069, ANR-1151, ANR-1198). `aap-controller` re-exports them in its
//! `metric` module, where the scrape's `# HELP` text for each is kept.

/// Pod-minute events the meter handed to its sink (ANR-673, AD-069).
pub const METER_EVENTS: &str = "aap_meter_events_total";
/// Pod-minutes the meter made no line for, by `reason` (`no-weight`, `unknown-node-type`, `unknown-account`,
/// `no-identity`, `no-end`, `no-start`): a closed set, `Unattributed::as_str`.
pub const METER_UNATTRIBUTED: &str = "aap_meter_unattributed_total";
/// Pod-minutes older than the 24 h backfill bound, skipped.
pub const METER_BACKFILL_SKIPPED: &str = "aap_meter_backfill_skipped_total";
/// Events the sink refused; the minute is held and sent again (unless the event itself was invalid).
pub const METER_SEND_FAILURES: &str = "aap_meter_send_failures_total";
/// Events the meter made that its sink called invalid (a bug: dropped, never retried).
pub const METER_INVALID: &str = "aap_meter_invalid_total";
/// Times the account source could not answer; the pod's minutes are held for the next pass.
pub const METER_ACCOUNT_FAILURES: &str = "aap_meter_account_failures_total";
/// Times an agent pod's owner chain could not be read (ANR-1327); the pod's minutes are held for the next pass.
pub const METER_OWNER_FAILURES: &str = "aap_meter_owner_failures_total";
/// Events the sink said the collector acknowledged (ANR-1151).
pub const METER_DELIVERED: &str = "aap_meter_delivered_total";
/// Events the sink said the collector refused for good (ANR-1151): never sent again.
pub const METER_REFUSED: &str = "aap_meter_refused_total";
/// Events handed to the sink whose acknowledgement never came within the backfill bound (ANR-1151): forgotten.
pub const METER_UNACKNOWLEDGED: &str = "aap_meter_unacknowledged_total";
/// Tombstones written for pods found gone with minutes not known delivered (ANR-1198).
pub const METER_TOMBSTONES_WRITTEN: &str = "aap_meter_tombstones_written_total";
/// Tombstones deleted because their minutes were acknowledged (ANR-1198).
pub const METER_TOMBSTONES_RELEASED: &str = "aap_meter_tombstones_released_total";
/// Tombstones read when this replica began to lead (ANR-1198): minutes a crash or a failover left to send.
pub const METER_TOMBSTONES_RESTORED: &str = "aap_meter_tombstones_restored_total";
/// Tombstones deleted because the 24 h backfill bound passed over them (ANR-1198).
pub const METER_TOMBSTONES_EXPIRED: &str = "aap_meter_tombstones_expired_total";
/// Vanished pods that got **no** tombstone because the namespace's set is full (ANR-1198): they are still
/// metered, from memory only, and a crash before their minutes are acknowledged loses them.
pub const METER_TOMBSTONES_UNBACKED: &str = "aap_meter_tombstones_unbacked_total";
/// Records in the tombstone store this version could not read (a newer replica's): kept as they are (ANR-1198).
pub const METER_TOMBSTONES_UNREADABLE: &str = "aap_meter_tombstones_unreadable_total";
/// Tombstone `ConfigMap`s refused because the operator did not make them (wrong labels, name or an owner) (ANR-1198).
pub const METER_TOMBSTONES_REFUSED: &str = "aap_meter_tombstones_refused_total";
/// Records that parsed but are not valid (a text a line cannot carry, a weight off the grid): dropped (ANR-1198).
pub const METER_TOMBSTONES_INVALID: &str = "aap_meter_tombstones_invalid_total";
/// Vanished pods held in memory for want of a readable store whose minutes passed the 24 h bound (ANR-1198).
pub const METER_HELD_EXPIRED: &str = "aap_meter_vanished_held_expired_total";
/// Reads and writes of the tombstone store that failed, by `op` (`load`, `save`) (ANR-1198).
pub const METER_TOMBSTONE_ERRORS: &str = "aap_meter_tombstone_errors_total";
