//! `spec.tools`: the MCP servers and the headers they use.

use aap_api::{AgentConfig, Tools};

use super::standalone::{check_header, check_mcp_url, check_when};
use super::{Issues, name_issue};
use crate::contract::env;
use crate::plan;
use crate::refs::Origins;
use crate::syntax::{
    is_adam_group_name, is_adam_server_name, is_adam_tool_name, is_approval_entry, is_env_name,
    is_plain_http_remote,
};

pub(super) fn check_tools(v: &mut Issues, cfg: &AgentConfig, origins: &Origins) {
    check_tools_at(v, "AgentConfig spec.tools", &cfg.spec.tools, origins);
}

/// The rules of a set of tools, wherever it is written: inline in an `AgentConfig` or in a `ToolUniverse`. Each issue's
/// field starts with `base` (`AgentConfig spec.tools`, or `ToolUniverse shared spec`).
pub(super) fn check_tools_at(v: &mut Issues, base: &str, tools: &Tools, origins: &Origins) {
    if let Some(g) = &tools.github_mcp {
        if !(1..=65535).contains(&g.port) {
            v.add(
                format!("{base}.githubMcp.port"),
                format!("{}: a port number, 1 to 65535", g.port),
            );
        }
        if g.host
            .as_deref()
            .is_some_and(|h| h.contains(char::is_whitespace))
        {
            v.add(
                format!("{base}.githubMcp.host"),
                "a host name, with no space",
            );
        }
    }

    for (id, server) in &tools.mcp_servers {
        let at = format!("{base}.mcpServers[{id}]");
        // The URL and the headers of a server that came from a ToolProvider are the provider's: an issue
        // about them is about `ToolProvider websearch spec.mcp.url`, which is what a person has to edit.
        let origin = origins.servers.get(id);
        let content = origin.map_or_else(
            || at.clone(),
            |o| format!("ToolProvider {} spec.mcp", o.provider),
        );
        // The model sees the tools of a server as `<id>__<tool>`: adam-rs refuses a file with a server
        // that has another kind of name (`is_adam_server_name`), at every start.
        if !is_adam_server_name(id) {
            v.add(
                &at,
                "the server's name is letters, digits, `-` and `_`, at most 64 characters, with no `__` and not ending in `_`: the model sees its tools as <name>__<tool>, and adam-rs refuses the file of a server named otherwise (the pod would restart for ever)",
            );
        }
        // `when` (adam-rs ADR 0066): the server's name becomes its group's name, and adam refuses a `when` server whose
        // name is not one (it never renames, because a rename would change the names of its tools).
        if let Some(when) = &server.when {
            let when_at = match origin {
                Some(o) if o.when_is_providers => format!("{content}.when"),
                _ => format!("{at}.when"),
            };
            check_when(v, &when_at, when);
            if !is_adam_group_name(id) {
                v.add(
                    &when_at,
                    format!("the server's name becomes its group's name, so a server with a `when` is named with lower-case letters and digits, single `_` between them, and at most 40 characters; {id:?} is not: rename the server in spec.tools.mcpServers (its tools are then named <name>__<tool>)"),
                );
            }
        }
        match (&server.provider_ref, &server.url) {
            // A reference `materialize` could not read: it said so. Here it only has to name something.
            (Some(r), None) => {
                if !server.headers.is_empty() {
                    v.add(
                        format!("{at}.headers"),
                        "providerRef is exclusive with url and headers",
                    );
                }
                let name_at = format!("{at}.providerRef.name");
                if r.name.trim().is_empty() {
                    v.add(&name_at, "the name is empty");
                } else if let Some(issue) = name_issue(&name_at, &r.name) {
                    v.0.push(issue);
                }
            }
            (Some(_), Some(_)) => v.add(&at, "providerRef is exclusive with url and headers"),
            (None, None) => v.add(&at, "needs a url, or a providerRef"),
            (None, Some(url)) => {
                let url_at = if origin.is_some() {
                    format!("{content}.url")
                } else {
                    format!("{at}.url")
                };
                if check_mcp_url(v, &url_at, url)
                    && is_plain_http_remote(url)
                    && !tools.allow_insecure_http
                {
                    v.add(
                        &url_at,
                        "a plain http:// URL to another machine: adam refuses such a server at startup unless tools.allowInsecureHttp of the AgentConfig is true (knowing that it covers every MCP server of the agent and the endpoints a sender announces, and that the bearer crosses the network in the clear); or use https",
                    );
                }
            }
        }
        for (name, header) in &server.headers {
            check_header(v, &format!("{content}.headers[{name}]"), name, header);
        }
        for entry in &server.require_approval {
            if !is_approval_entry(id, entry) {
                v.add(
                    format!("{at}.requireApproval"),
                    format!("{entry:?} is neither a tool's name nor its start and a final `*`: adam-rs would refuse {id}__{entry} at every start"),
                );
            }
        }
        // The allow-list of a provider (`mcp.tools`) becomes the server's `tools` in the file, and adam
        // refuses a file with an entry it cannot name for the model (exit 78): so is the entry.
        if let Some(o) = origin {
            for (i, tool) in o.tools.iter().enumerate() {
                if !is_adam_tool_name(id, tool) {
                    v.add(
                        format!("ToolProvider {} spec.mcp.tools[{i}]", o.provider),
                        format!("{tool:?} cannot be named {id}__{tool} for the model: adam-rs takes letters, digits, `-` and `_`, not starting with `_`, and at most 64 characters with the server's name ({id:?} here, the name the config gives the server) and `__`"),
                    );
                }
            }
        }
    }

    // A header variable is named by its Secret key, so the key must be a variable name, must not be
    // one the operator sets, and must not want two different Secrets. This is the rule for the
    // headers of every server of the agent, a provider's and an inline one's alike: the variable is
    // one per agent.
    for (var, wanted) in plan::header_vars(tools) {
        let at = format!("{base}.mcpServers (header Secret key {var:?})");
        if !is_env_name(var) {
            v.add(
                &at,
                "the variable that carries a header's secret is named by the Secret key, so the key must be a variable name ([A-Za-z_][A-Za-z0-9_]*)",
            );
        } else if env::OPERATOR_SET.contains(&var) {
            v.add(&at, "this is a variable the operator sets for the agent itself: use another key in the Secret");
        }
        if wanted.len() > 1 {
            v.add(
                &at,
                format!(
                    "two headers want the variable {var} from different Secrets ({}): one variable carries one value. They are {}",
                    wanted.iter().map(|r| r.name.as_str()).collect::<Vec<_>>().join(", "),
                    header_users(tools, origins, var).join(", ")
                ),
            );
        }
    }
}

/// Who wants the variable `var`: `ToolProvider websearch header Authorization (Secret s)`, or the same
/// for a server of the config.
fn header_users(tools: &Tools, origins: &Origins, var: &str) -> Vec<String> {
    let mut users = Vec::new();
    for (id, server) in &tools.mcp_servers {
        for (header, h) in &server.headers {
            if h.secret_ref.key == var {
                let owner = origins.servers.get(id).map_or_else(
                    || format!("mcpServers[{id}]"),
                    |o| format!("ToolProvider {}", o.provider),
                );
                users.push(format!(
                    "{owner} header {header} (Secret {})",
                    h.secret_ref.name
                ));
            }
        }
    }
    users
}
