//! The Kubernetes adapters of the activator's four ports (AD-058, AD-087, AD-059): [`KubernetesWaker`], [`KubernetesUpstream`],
//! [`KubernetesCards`] and [`KubernetesReleases`]. The router is `aap-activator`; the `activator` command of the operator's binary composes them.
//!
//! None of them logs an agent's request or answer, and no error holds a header, a body or a URL.

#![warn(missing_docs)]

mod cards;
mod direct;
mod releases;
mod upstream;
mod waker;

pub use cards::{CARD_PATH, DEFAULT_REFRESH, KubernetesCards, MAX_CARD_BYTES};
pub use direct::Direct;
pub use releases::{KubernetesReleases, release_map};
pub use upstream::KubernetesUpstream;
pub use waker::{FIELD_MANAGER, KubernetesWaker, is_ready, is_revision_ready, wake_timeout};
