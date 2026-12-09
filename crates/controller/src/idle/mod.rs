//! The idle loop's modules (AD-058): [`sleep`] decides, [`sleeper`] polls and acts, [`wake`] is the way back.
//! `lib.rs` re-exports them at the crate root, so `aap_controller::sleep` and `aap_controller::wake` stay where they were.

pub mod sleep;
pub(crate) mod sleeper;
pub mod wake;
