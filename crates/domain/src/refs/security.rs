//! `securityRef`: a shared security profile. The kind is not served yet, so a reference is an issue; its pull request fills this file.

use aap_api::AgentConfig;

use super::{exclusive, not_served};
use crate::validate::ConfigIssue;

pub(super) fn read(config: &AgentConfig, issues: &mut Vec<ConfigIssue>) {
    let Some(r) = &config.spec.security_ref else {
        return;
    };
    if !config.spec.security.is_default() {
        issues.push(exclusive("spec.securityRef", "spec.security"));
    }
    issues.push(not_served(
        "spec.securityRef",
        "SecurityProfile",
        &r.name,
        "security",
    ));
}
