//! `validate`: the rules §59a leaves to the reconciler, because they need a second object or more
//! than a CRD schema can say. Each is reported with the field it is about; none stops at the first.

mod adam;
mod coder;
mod config;
mod deployment;
mod environment;
mod model;
mod security;
mod service;
pub(crate) use self::service::release_name_message;
mod standalone;
mod tools;

use std::fmt;

use aap_api::{AgentConfig, AgentService, SecretKeyRef};

use crate::externals::Externals;
use crate::refs::{Materialized, Origins, materialize};
use crate::syntax::is_dns_subdomain;

use self::deployment::{check_deployment_limits, check_run_pods_offered};
use self::security::check_security_images;
pub use self::standalone::{
    validate_access_policy, validate_config, validate_endpoint, validate_environment,
    validate_provider, validate_security_profile, validate_tool_universe,
};
use self::{config::check_config, model::check_reasoning, service::check_service};

/// One reason an `AgentService` and its `AgentConfig` cannot be resolved. The controller reports
/// them as `ConfigResolved: False` with the reason `ConfigInvalid`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigIssue {
    /// The field, as a path from the object: `AgentConfig spec.tools.mcpServers[search].url`.
    pub field: String,
    /// What is wrong, and what to do about it.
    pub message: String,
}

impl fmt::Display for ConfigIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}

/// The longest service name: the StatefulSet's pod label `controller-revision-hash` is the name plus
/// eleven characters and a label value is at most 63 (*unverified* here: Kubernetes issue 64023).
const MAX_NAME: usize = 52;

/// The longest `-r<n>` a release revision adds to the service's name: `n` is a `u32`, so up to ten digits.
pub(crate) const REVISION_SUFFIX_MAX: usize = "-r4294967295".len();

/// The longest name of a service with release channels (AD-059): each revision is resolved as the service
/// `<name>-r<n>`, which must itself fit [`MAX_NAME`], and `n` only goes up.
pub(crate) const MAX_RELEASE_NAME: usize = MAX_NAME - REVISION_SUFFIX_MAX;

pub(crate) struct Issues(pub(crate) Vec<ConfigIssue>);

impl Issues {
    fn add(&mut self, field: impl Into<String>, message: impl Into<String>) {
        self.0.push(ConfigIssue {
            field: field.into(),
            message: message.into(),
        });
    }
}

/// Check the rules the reconciler owns: the cross-object ones and the ones of the adam-rs chart's
/// `_validate.tpl`, so the same mistakes fail the same way (§59a, "Validation").
///
/// The objects the config references are read out of `externals` first (§60a, AD-029), and **checked
/// as the inline form is**: a `ToolProvider`'s URL, header names, prefixes and Secret references by the
/// rules of an inline server, a `ModelEndpoint`'s address and key by the rules of an inline model,
/// each issue naming the referent (`ToolProvider websearch spec.mcp.url`). A referent that is not in
/// `externals`, and a config with no image when there is no default, are issues too.
///
/// It also re-checks the shape rules the CRD's CEL states (one of two, a block that goes with a
/// binary): `resolve` relies on them, and an object that reached the controller without an API
/// server's CEL (a test, a CRD installed without the rules) must not be resolved into something
/// half-made.
///
/// # Errors
///
/// Every issue found, in a fixed order: the service, then the references and the image, then the
/// config.
pub fn validate(
    service: &AgentService,
    config: &AgentConfig,
    externals: &Externals,
) -> Result<(), Vec<ConfigIssue>> {
    check_all(service, &materialize(config, externals), externals)
}

/// The issues of a service and a config whose references have been read.
pub(crate) fn check_all(
    service: &AgentService,
    read: &Materialized,
    externals: &Externals,
) -> Result<(), Vec<ConfigIssue>> {
    let mut v = Issues(Vec::new());
    check_service(&mut v, service, &read.config, externals);
    v.0.extend(read.issues.iter().cloned());
    let profiles_owned =
        crate::resolve::model_profiles(&read.config, &read.origins, externals).is_some();
    check_config(&mut v, &read.config, &read.origins, profiles_owned);
    check_reasoning(&mut v, &read.config, &read.origins, externals);
    check_run_pods_offered(&mut v, &read.config, externals);
    check_security_images(&mut v, &read.config, &read.origins, externals);
    check_deployment_limits(&mut v, service, &read.config, externals);
    name_tool_universe(&mut v, &read.origins);
    name_shared_origins(&mut v, &read.origins);
    if v.0.is_empty() { Ok(()) } else { Err(v.0) }
}

/// An issue about a field the config took from a tool universe names that universe and the field in it, as its own
/// check does (`ToolUniverse shared spec.mcpServers[search].url`), and not the config.
fn name_tool_universe(v: &mut Issues, origins: &Origins) {
    let Some(root) = &origins.tool_universe else {
        return;
    };
    for issue in &mut v.0 {
        let Some(rest) = issue.field.strip_prefix("AgentConfig spec.tools") else {
            continue;
        };
        // The universe that wrote the server (or `githubMcp`) the field is about; any other field is the named universe's.
        let owner = if let Some(after) = rest.strip_prefix(".mcpServers[") {
            after
                .split_once(']')
                .and_then(|(id, _)| origins.tool_servers.get(id))
        } else if rest.starts_with(".githubMcp") {
            origins.tool_github.as_ref()
        } else {
            None
        }
        .unwrap_or(root);
        issue.field = format!("ToolUniverse {owner} spec{rest}");
    }
}

/// An issue about a field the config took from a shared object names that object and the field in it, as
/// the check of the object on its own does (`AgentEnvironment shared spec.image.ref`), and not the config.
fn name_shared_origins(v: &mut Issues, origins: &Origins) {
    if let Some(name) = &origins.environment {
        for issue in &mut v.0 {
            if let Some(rest) = issue.field.strip_prefix("AgentConfig spec.environment") {
                issue.field = format!("AgentEnvironment {name} spec{rest}");
            }
        }
    }
}

/// The issue for `name`, written in `field`, when it cannot be the name of an object: not a DNS-1123
/// subdomain. A reference's name goes into the path of a request to the API server (`.../modelendpoints/<name>`),
/// so a name with a space makes the request fail for good and one with a `?` adds a query to it: such a
/// name is refused before anything is read. The CRD only requires a name to be non-empty, and says nothing
/// more on purpose (a pattern would tighten `configRef` too, which is a schema change), so this is where
/// it is held. An empty name is the caller's own issue.
///
/// `field` is the path the issue is about (`AgentConfig spec.model.endpointRef.name`).
#[must_use]
pub fn name_issue(field: impl Into<String>, name: &str) -> Option<ConfigIssue> {
    if name.trim().is_empty() || is_dns_subdomain(name) {
        return None;
    }
    let shown: String = name.chars().take(64).collect();
    let cut = if name.chars().count() > 64 { "…" } else { "" };
    Some(ConfigIssue {
        field: field.into(),
        message: format!(
            "{shown:?}{cut} is not the name of an object: a name is lower case letters, digits, `-` and `.`, starts and ends with a letter or a digit, and has at most 253 characters (a DNS-1123 subdomain)"
        ),
    })
}

pub(crate) fn secret_ref(v: &mut Issues, field: &str, r: &SecretKeyRef) {
    if r.name.trim().is_empty() || r.key.trim().is_empty() {
        v.add(field, "a Secret reference needs a name and a key");
    }
}
