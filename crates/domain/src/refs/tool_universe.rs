//! `toolUniverseRef`: a shared tool set. The kind is not served yet, so a reference is an issue; its pull request fills this file.

use aap_api::AgentConfig;

use super::{exclusive, not_served};
use crate::validate::ConfigIssue;

pub(super) fn read(config: &AgentConfig, issues: &mut Vec<ConfigIssue>) {
    let Some(r) = &config.spec.tool_universe_ref else {
        return;
    };
    if !config.spec.tools.is_default() {
        issues.push(exclusive("spec.toolUniverseRef", "spec.tools"));
    }
    issues.push(not_served(
        "spec.toolUniverseRef",
        "ToolUniverse",
        &r.name,
        "tools",
    ));
}
