//! `securityRef`: a shared `SecurityProfile` read into the inline `spec.security` (AD-023, AD-089).

use aap_api::AgentConfig;

use super::{Origins, exclusive, find};
use crate::externals::Externals;
use crate::security_profile::resolve_security;
use crate::validate::{ConfigIssue, name_issue};

/// Copy the four numbers of the profile the config names into `out`, and keep the profile as the origin (its
/// `requireDigest` is read by `validate`). A profile of another namespace is refused as every shared object is, and
/// one that restates an invariant at an unsafe value is never read. A reference that cannot be read stays in
/// `out`, with the issue that says why.
pub(super) fn read(
    config: &AgentConfig,
    externals: &Externals,
    out: &mut AgentConfig,
    origins: &mut Origins,
    issues: &mut Vec<ConfigIssue>,
) {
    let Some(r) = &config.spec.security_ref else {
        return;
    };
    let field = "spec.securityRef";
    if !config.spec.security.is_default() {
        issues.push(exclusive(field, "spec.security"));
        return;
    }
    // A name that is not an object's name is never looked for (it goes into a request's path): say so, as the model's read does.
    if let Some(issue) = name_issue(format!("AgentConfig {field}.name"), &r.name) {
        issues.push(issue);
        return;
    }
    let found = find(
        &externals.security_profiles,
        "SecurityProfile",
        &externals.kinds_not_installed,
        &r.name,
        config.metadata.namespace.as_deref(),
        |p| &p.metadata,
        "set spec.security inline",
    );
    let profile = match found {
        Ok(profile) => profile,
        Err(message) => {
            issues.push(ConfigIssue {
                field: format!("AgentConfig {field}"),
                message,
            });
            return;
        }
    };
    match resolve_security(None, Some(&r.name), Some(profile)) {
        Ok(read) => {
            out.spec.security = read.security.clone();
            out.spec.security_ref = None;
            origins.security = Some(read);
        }
        Err(issue) => issues.push(ConfigIssue {
            field: format!("AgentConfig {field}"),
            message: issue.to_string(),
        }),
    }
}
