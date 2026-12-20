//! `environmentRef`: a shared environment. The kind is not served yet, so a reference is an issue; its pull request fills this file.

use aap_api::AgentConfig;

use super::{exclusive, not_served};
use crate::validate::ConfigIssue;

pub(super) fn read(config: &AgentConfig, issues: &mut Vec<ConfigIssue>) {
    let Some(r) = &config.spec.environment_ref else {
        return;
    };
    if !config.spec.environment.is_default() {
        issues.push(exclusive("spec.environmentRef", "spec.environment"));
    }
    issues.push(not_served(
        "spec.environmentRef",
        "AgentEnvironment",
        &r.name,
        "environment",
    ));
}
