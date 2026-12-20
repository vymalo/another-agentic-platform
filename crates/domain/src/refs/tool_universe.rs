//! `toolUniverseRef`: a shared `ToolUniverse`, with the universes it extends, read into the inline `spec.tools` (AD-089).

use std::collections::BTreeMap;

use aap_api::AgentConfig;

use super::{Origins, exclusive, find};
use crate::externals::Externals;
use crate::tool_universe::flatten;
use crate::validate::{ConfigIssue, name_issue};

/// Fold the universe the config names into `out.spec.tools`, and give back the `include` of each server whose entry has one:
/// only the step that reads the providers knows the provider's own list, so it narrows (`narrow`). Every universe of the
/// chain is looked for in the config's namespace and no other. A reference that cannot be read stays in `out`, with the
/// issue that says why, and nothing is narrowed.
pub(super) fn read(
    config: &AgentConfig,
    externals: &Externals,
    out: &mut AgentConfig,
    origins: &mut Origins,
    issues: &mut Vec<ConfigIssue>,
) -> BTreeMap<String, Vec<String>> {
    let none = BTreeMap::new();
    let Some(r) = &config.spec.tool_universe_ref else {
        return none;
    };
    let field = "spec.toolUniverseRef";
    if !config.spec.tools.is_default() {
        issues.push(exclusive(field, "spec.tools"));
        return none;
    }
    // A name that is not an object's name is never looked for (it goes into a request's path): say so, as the model's read does.
    if let Some(issue) = name_issue(format!("AgentConfig {field}.name"), &r.name) {
        issues.push(issue);
        return none;
    }
    let namespace = config.metadata.namespace.as_deref();
    let flat = match flatten(&r.name, &externals.tool_universes) {
        Ok(flat) => flat,
        Err(why) => {
            // The root missing, or the kind not served, says what to do about it; the rest of the chain's faults say their own.
            let message = match find(
                &externals.tool_universes,
                "ToolUniverse",
                &externals.kinds_not_installed,
                &r.name,
                namespace,
                |u| &u.metadata,
                "set spec.tools inline",
            ) {
                Err(message) => message,
                Ok(_) => format!("{why}: fix it, or set spec.tools inline"),
            };
            issues.push(ConfigIssue {
                field: format!("AgentConfig {field}"),
                message,
            });
            return none;
        }
    };
    for name in &flat.read {
        if let Err(message) = find(
            &externals.tool_universes,
            "ToolUniverse",
            &externals.kinds_not_installed,
            name,
            namespace,
            |u| &u.metadata,
            "set spec.tools inline",
        ) {
            issues.push(ConfigIssue {
                field: format!("AgentConfig {field}"),
                message,
            });
            return none;
        }
    }
    out.spec.tools = flat.tools;
    out.spec.tool_universe_ref = None;
    origins.tool_universe = Some(r.name.clone());
    let mut owners = Owners::default();
    owners.fold(&r.name, &externals.tool_universes);
    origins.tool_servers = owners.servers;
    origins.tool_github = owners.github;
    flat.includes
}

/// Which universe of a chain wrote each server and `githubMcp`, by the rule `flatten` folds with: parents first, in order, then the
/// universe itself, and a later entry replaces an earlier one. `flatten` has already refused a loop, so this ends.
#[derive(Default)]
struct Owners {
    servers: BTreeMap<String, String>,
    github: Option<String>,
}

impl Owners {
    fn fold(&mut self, name: &str, universes: &BTreeMap<String, aap_api::ToolUniverse>) {
        let Some(universe) = universes.get(name) else {
            return;
        };
        for parent in &universe.spec.extends {
            self.fold(&parent.name, universes);
        }
        if universe.spec.github_mcp.is_some() {
            self.github = Some(name.to_owned());
        }
        for server in universe.spec.mcp_servers.keys() {
            self.servers.insert(server.clone(), name.to_owned());
        }
    }
}
