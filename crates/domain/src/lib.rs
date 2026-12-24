//! The pure core of the v0 operator (§59a): `validate`, `resolve`, and the env contract of
//! `adam-agent` (the coder profile and the folder agent).
//!
//! No async, no I/O, no Kubernetes client, and no `k8s-openapi` type in the public API: the inputs
//! are `aap-api`'s objects and the outputs are `aap-ports`' neutral types. The same input always
//! gives the same output, the same digest included.

#![warn(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod contract;
mod convert;
mod digest;
mod environment_ref;
mod externals;
mod plan;
mod refs;
mod release;
mod resolve;
mod run_pods;
mod security_profile;
mod snapshot;
mod syntax;
mod tool_universe;
mod validate;

pub use digest::{canonical_json, digest_json, spec_digest};
pub use environment_ref::{ResolvedEnvironment, resolve_environment};
pub use externals::{
    ActivityConfigError, ActivityExternals, ActivitySecret, Externals, OperatorPeer, References,
    references,
};
pub use release::{
    LiveRevision, ReleaseIssue, ReleasePlan, resolve_release, resolve_release_pinned,
};
pub use resolve::{ResolvedAgent, resolve};
pub use run_pods::{
    ContainerResources, EgressProxySettings, EgressResources, GitSandboxSettings, NodeTypeSettings,
    RepositoryImageSettings, RunImage, RunPodClass, RunPodNetworkSettings, RunPodQuotaSettings,
    RunPodSettings, SizeWeight,
};
pub use security_profile::{ResolvedSecurity, SecurityIssue, check_images, resolve_security};
pub use snapshot::{Reproduced, reproduces, resolve_revision};
pub use syntax::{approval_list_issues, is_dns_subdomain};
pub use tool_universe::{
    Flattened, Narrowed, UniverseIssue, check_chain, flatten, narrow, unknown_includes,
};
pub use validate::{
    ConfigIssue, name_issue, validate, validate_access_policy, validate_config, validate_endpoint,
    validate_environment, validate_provider, validate_security_profile, validate_tool_universe,
};
