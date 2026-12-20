//! The CRD types of the another-agentic-platform operator: `AgentService` and `AgentConfig` (§59a)
//! and, for the admin dashboard (§60a), `ModelEndpoint` and `ToolProvider`; group
//! `agents.vymalo.com`, version `v1alpha1`, namespaced.
//!
//! This crate is types only. The CEL rules (`x-kubernetes-validations`) are part of the generated
//! schema; [`crds()`] returns every definition, and `operator crdgen` prints them.

mod access_policy;
mod common;
mod config;
mod environment;
mod model_endpoint;
pub mod permission;
mod revision;
mod route;
mod security_profile;
mod service;
mod status;
mod tool_provider;
mod tool_universe;

use k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition;
use kube::core::CustomResourceExt;

pub use access_policy::*;
pub use common::{ConfigMapKeyRef, Empty, NameRef, SecretKeyRef};
pub use config::*;
pub use environment::*;
pub use model_endpoint::*;
pub use revision::*;
pub use route::*;
pub use security_profile::*;
pub use service::*;
pub use status::*;
pub use tool_provider::*;
pub use tool_universe::*;

/// The API group of every kind.
pub const GROUP: &str = "agents.vymalo.com";

/// The version of every kind.
pub const VERSION: &str = "v1alpha1";

/// The CustomResourceDefinitions of every kind, in a fixed order: `AgentConfig`, `AgentService`,
/// `ModelEndpoint`, `ToolProvider`, `AgentRoute`, `ToolUniverse`, `AccessPolicy`, `SecurityProfile`,
/// `AgentEnvironment`, `AgentRevision`.
pub fn crds() -> Vec<CustomResourceDefinition> {
    vec![
        AgentConfig::crd(),
        AgentService::crd(),
        ModelEndpoint::crd(),
        ToolProvider::crd(),
        AgentRoute::crd(),
        ToolUniverse::crd(),
        AccessPolicy::crd(),
        SecurityProfile::crd(),
        AgentEnvironment::crd(),
        revision_crd(),
    ]
}
