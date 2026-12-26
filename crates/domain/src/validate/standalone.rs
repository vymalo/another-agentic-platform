//! Checks of a `ModelEndpoint`, a `ToolProvider` and a bare `AgentConfig`, and the helpers they share with the inline forms.

use aap_api::AgentConfig;

use super::config::check_config;
use super::environment::check_environment_at;
use super::{ConfigIssue, Issues, name_issue, secret_ref};
use crate::contract::env;
use crate::refs::Origins;
use crate::syntax::{
    MAX_WHEN_KEYWORDS, approval_covers, approval_list_issues, is_adam_tool_name, is_config_key,
    is_env_name, is_http_token, parse_http_url, shown_url, when_keyword_issue,
};

/// Check an `AgentConfig` by itself: the rules of [`validate`] that need no `AgentService` and no
/// other object. The `AgentConfig` controller reports them as its `Valid` condition (§59a,
/// "Reconciliation"). A config that passes can still fail [`validate`]: the rules that read both objects
/// (a placement that fits the number of workers, a reference that names this config) are the
/// service's, and the objects the config references, and the operator's default image, are
/// `validate`'s `externals`. Here a reference is only checked to name something.
///
/// # Errors
///
/// Every issue found, in the order [`validate`] reports the config's.
pub fn validate_config(config: &AgentConfig) -> Result<(), Vec<ConfigIssue>> {
    let mut v = Issues(Vec::new());
    check_config(&mut v, config, &Origins::default(), false);
    if v.0.is_empty() { Ok(()) } else { Err(v.0) }
}

/// Judge an `AccessPolicy` on its own, by the grammar of `access.audience`: at most 32 values, each 1 to 64 visible ASCII
/// characters, and `*` only alone. The CRD says the same; an object that reached the cluster without it is told here. The
/// controller writes the result as the `Accepted` condition.
///
/// # Errors
///
/// Every value that breaks the grammar, each naming its place (`AccessPolicy staff spec.audience[1]`).
pub fn validate_access_policy(policy: &aap_api::AccessPolicy) -> Result<(), Vec<ConfigIssue>> {
    let name = policy.metadata.name.as_deref().unwrap_or("(unnamed)");
    let audience = &policy.spec.audience;
    let mut v = Issues(Vec::new());
    if audience.len() > 32 {
        v.add(
            format!("AccessPolicy {name} spec.audience"),
            "at most 32 values",
        );
    }
    if audience.len() > 1 && audience.iter().any(|a| a == "*") {
        v.add(
            format!("AccessPolicy {name} spec.audience"),
            "the value * is only allowed alone",
        );
    }
    for (i, value) in audience.iter().enumerate() {
        if value.is_empty()
            || value.len() > 64
            || !value.bytes().all(|b| (b'!'..=b'~').contains(&b))
        {
            v.add(
                format!("AccessPolicy {name} spec.audience[{i}]"),
                "1 to 64 visible ASCII characters, with no space or control character",
            );
        }
    }
    if v.0.is_empty() { Ok(()) } else { Err(v.0) }
}

/// Judge a `ToolUniverse` on its own, by the rules the inline `tools` of an `AgentConfig` meet: the servers' names, URLs and
/// headers, the GitHub MCP server, and the header variables. The universes it extends are not read here, so a chain's
/// own faults (a loop, a missing parent) are a config's to report. The controller writes the result as `Accepted`.
///
/// # Errors
///
/// Every issue found, each naming its field (`ToolUniverse shared spec.mcpServers[search].url`).
pub fn validate_tool_universe(universe: &aap_api::ToolUniverse) -> Result<(), Vec<ConfigIssue>> {
    let name = universe.metadata.name.as_deref().unwrap_or("(unnamed)");
    let spec = &universe.spec;
    let tools = aap_api::Tools {
        github_mcp: spec.github_mcp.clone(),
        mcp_servers: spec
            .mcp_servers
            .iter()
            .map(|(id, server)| (id.clone(), server.to_server()))
            .collect(),
        allow_insecure_http: spec.allow_insecure_http,
    };
    let mut v = Issues(Vec::new());
    super::tools::check_tools_at(
        &mut v,
        &format!("ToolUniverse {name} spec"),
        &tools,
        &Origins::default(),
    );
    if v.0.is_empty() { Ok(()) } else { Err(v.0) }
}

/// Judge a `SecurityProfile` on its own: the invariants of the operator's fixed hardening at their safe value, as
/// [`crate::resolve_security`] reads them. The controller writes the result as the `Accepted` condition.
///
/// # Errors
///
/// The first invariant restated at an unsafe value, naming the profile (`SecurityProfile shared spec`).
pub fn validate_security_profile(
    profile: &aap_api::SecurityProfile,
) -> Result<(), Vec<ConfigIssue>> {
    let name = profile.metadata.name.as_deref().unwrap_or("(unnamed)");
    crate::security_profile::resolve_security(None, Some(name), Some(profile))
        .map(|_| ())
        .map_err(|issue| {
            vec![ConfigIssue {
                field: format!("SecurityProfile {name} spec"),
                message: issue.to_string(),
            }]
        })
}

/// Judge an `AgentEnvironment` on its own, by the rules an inline `environment` meets inside an `AgentConfig`: image, resources, cache
/// claim, volumes (names, mounts, sizes) and audience tokens. The operator's default image and the claims the deployment allows as
/// a cache are `validate`'s `externals`, not this check's. The controller writes the result as the `Accepted` condition.
///
/// # Errors
///
/// Every issue found, each naming its field (`AgentEnvironment shared spec.volumes[data].mountPath`).
pub fn validate_environment(
    environment: &aap_api::AgentEnvironment,
) -> Result<(), Vec<ConfigIssue>> {
    let name = environment.metadata.name.as_deref().unwrap_or("(unnamed)");
    let mut v = Issues(Vec::new());
    check_environment_at(
        &mut v,
        &format!("AgentEnvironment {name} spec"),
        &environment.spec.to_environment(),
    );
    if v.0.is_empty() { Ok(()) } else { Err(v.0) }
}

/// The address of a model: a URL, or the Secret key that holds one. Shared by an inline model and a `ModelEndpoint`.
pub(super) fn check_base_url(v: &mut Issues, base_at: &str, base: &aap_api::BaseUrl) {
    match (&base.value, &base.secret_ref) {
        (Some(url), None) => {
            if let Err(why) = parse_http_url(url, false) {
                v.add(
                    format!("{base_at}.value"),
                    format!("{:?}: {why}", shown_url(url)),
                );
            }
        }
        (None, Some(r)) => secret_ref(v, &format!("{base_at}.secretRef"), r),
        _ => v.add(base_at, "exactly one of value and secretRef"),
    }
}

/// The URL of an MCP server: http or https, no credentials in it. Whether it parsed. Shared by an inline server
/// and a `ToolProvider`; the plain-http rule is the config's (`tools.allowInsecureHttp`) and stays there.
pub(super) fn check_mcp_url(v: &mut Issues, url_at: &str, url: &str) -> bool {
    match parse_http_url(url, true) {
        Err(why) => {
            v.add(
                url_at,
                format!("{:?}: {why}. A URL is http or https with no user name, password or ${{VAR}} in it (a secret in a URL reaches the logs)", shown_url(url)),
            );
            false
        }
        Ok(_) => true,
    }
}

/// One header of an MCP server: its name, its prefix and the Secret key of its value.
pub(super) fn check_header(
    v: &mut Issues,
    header_at: &str,
    name: &str,
    header: &aap_api::McpHeader,
) {
    if !is_http_token(name) {
        v.add(header_at, "not an HTTP header name");
    }
    if header.prefix.as_deref().is_some_and(|p| p.contains("${")) {
        v.add(
            format!("{header_at}.prefix"),
            "plain text such as \"Bearer \": the secret is added from the Secret, never written",
        );
    }
    secret_ref(v, &format!("{header_at}.secretRef"), &header.secret_ref);
}

/// Judge a `ModelEndpoint` on its own, by the rules an inline model's address and key meet inside an `AgentConfig`
/// (K2, §60a): the address is an http(s) URL with no credentials in it, or the Secret key that holds one, and the
/// key names a Secret and a key. The controller writes the result as the `Accepted` condition.
///
/// # Errors
///
/// Every issue found, each naming its field (`ModelEndpoint gateway spec.baseUrl.value`).
pub fn validate_endpoint(endpoint: &aap_api::ModelEndpoint) -> Result<(), Vec<ConfigIssue>> {
    let name = endpoint.metadata.name.as_deref().unwrap_or("(unnamed)");
    let at = format!("ModelEndpoint {name} spec");
    let spec = &endpoint.spec;
    let mut v = Issues(Vec::new());
    if spec.title.trim().is_empty() {
        v.add(format!("{at}.title"), "the title is empty");
    }
    check_base_url(&mut v, &format!("{at}.baseUrl"), &spec.base_url);
    if let Some(key) = &spec.api_key_secret_ref {
        secret_ref(&mut v, &format!("{at}.apiKeySecretRef"), key);
    }
    // ADR 0063: the levels each alias accepts, each once; the map's size is the schema's bound (32).
    for (alias, entry) in &spec.reasoning {
        let levels = entry;
        if alias.trim().is_empty() {
            v.add(format!("{at}.reasoning"), "an alias is empty");
        }
        let mut seen = std::collections::BTreeSet::new();
        for (i, level) in levels.efforts.iter().enumerate() {
            if !seen.insert(*level) {
                v.add(
                    format!("{at}.reasoning[{alias}].efforts[{i}]"),
                    "the level is listed twice: the levels are a set",
                );
            }
        }
        check_wire(&mut v, &format!("{at}.reasoning[{alias}]"), entry);
    }
    if v.0.is_empty() { Ok(()) } else { Err(v.0) }
}

/// The rules of adam's model profile for the wire of one alias (adam-rs `adam-model` `profiles.rs`, `validate`, *verified 2026-12-05*
/// at `b5d1c7e` and `main`): a wire needs a level and a level needs a wire to be written as a profile; the `thinking_budget`
/// wire has no `none` level and needs a budget for every other level and for no other; budgets belong to that wire.
fn check_wire(v: &mut Issues, at: &str, r: &aap_api::ModelReasoning) {
    use aap_api::{ReasoningEffort, ReasoningWire};
    if r.wire.is_some() && r.efforts.is_empty() {
        v.add(
            format!("{at}.wire"),
            "a wire needs at least one level in efforts: an alias with no level takes no reasoning setting",
        );
    }
    for (level, tokens) in &r.budgets {
        if tokens.0 < 1 {
            v.add(
                format!("{at}.budgets"),
                format!("the budget of {} must be at least 1 token", level.as_str()),
            );
        }
    }
    match r.wire {
        Some(ReasoningWire::ThinkingBudget) => {
            if r.efforts.contains(&ReasoningEffort::None) {
                v.add(
                    format!("{at}.efforts"),
                    "none is not available with the thinking_budget wire, which has no disabled form: leave it out or use another wire",
                );
            }
            for level in r.efforts.iter().filter(|l| **l != ReasoningEffort::None) {
                if !r.budgets.contains_key(level) {
                    v.add(
                        format!("{at}.budgets"),
                        format!("{} is a level but has no budget", level.as_str()),
                    );
                }
            }
            for level in r.budgets.keys() {
                if !r.efforts.contains(level) {
                    v.add(
                        format!("{at}.budgets"),
                        format!("{} is not one of the levels", level.as_str()),
                    );
                }
            }
        }
        _ => {
            if !r.budgets.is_empty() {
                v.add(
                    format!("{at}.budgets"),
                    "budgets need the thinking_budget wire",
                );
            }
        }
    }
}

/// Judge a `ToolProvider` on its own, by the rules an inline MCP server meets inside an `AgentConfig` (K2, §60a): the
/// URL, each header (its name, its prefix, its Secret key, which must be a variable name the operator does not set
/// itself) and each tool of the allow-list.
///
/// **What only a config can say is left to it:** a plain `http://` URL to another machine needs the config's
/// `tools.allowInsecureHttp`. A tool is named `<server>__<tool>` for the model (at most 64 characters), and the server's
/// name is the *config's* own key for it, which the object cannot know: here the **object's own name** stands for it, so a
/// provider whose name leaves no room for its tools is not accepted. An agent that names the provider under a shorter key
/// is still told its own verdict by `validate`.
///
/// # Errors
///
/// Every issue found, each naming its field (`ToolProvider search spec.mcp.tools[1]`).
pub fn validate_provider(provider: &aap_api::ToolProvider) -> Result<(), Vec<ConfigIssue>> {
    let name = provider.metadata.name.as_deref().unwrap_or("(unnamed)");
    let at = format!("ToolProvider {name} spec");
    let (spec, mcp) = (&provider.spec, &provider.spec.mcp);
    let mut v = Issues(Vec::new());
    if spec.title.trim().is_empty() {
        v.add(format!("{at}.title"), "the title is empty");
    }
    check_mcp_url(&mut v, &format!("{at}.mcp.url"), &mcp.url);
    for (header, h) in &mcp.headers {
        let header_at = format!("{at}.mcp.headers[{header}]");
        check_header(&mut v, &header_at, header, h);
        let key = h.secret_ref.key.as_str();
        if !key.trim().is_empty() {
            if !is_env_name(key) {
                v.add(
                    format!("{header_at}.secretRef.key"),
                    "the variable that carries a header's secret is named by the Secret key, so the key must be a variable name ([A-Za-z_][A-Za-z0-9_]*)",
                );
            } else if env::OPERATOR_SET.contains(&key) {
                v.add(
                    format!("{header_at}.secretRef.key"),
                    "this is a variable the operator sets for the agent itself: use another key in the Secret",
                );
            }
        }
    }
    if let Some(when) = &mcp.when {
        check_when(&mut v, &format!("{at}.mcp.when"), when);
    }
    for (i, tool) in mcp.tools.iter().enumerate() {
        if !is_adam_tool_name(name, tool) {
            v.add(
                format!("{at}.mcp.tools[{i}]"),
                format!("{tool:?} cannot be named <server>__{tool} for the model: adam-rs takes letters, digits, `-` and `_`, not starting with `_`, and at most 64 characters with the server's name and `__`"),
            );
        }
    }
    for message in approval_list_issues(name, &mcp.require_approval) {
        v.add(format!("{at}.mcp.requireApproval"), message);
    }
    for (i, entry) in mcp.require_approval.iter().enumerate() {
        if !mcp.tools.is_empty() && !mcp.tools.iter().any(|t| approval_covers(entry, t)) {
            v.add(
                format!("{at}.mcp.requireApproval[{i}]"),
                format!("{entry:?} is none of the provider's tools (spec.mcp.tools), so nothing would wait for a yes"),
            );
        }
    }
    if v.0.is_empty() { Ok(()) } else { Err(v.0) }
}

/// The references file of the coder: exactly one of a ConfigMap key and a Secret key, each named by a DNS subdomain and a key that is a
/// file name. A secret is a reference and never a value (AD-024).
pub(super) fn check_references(v: &mut Issues, at: &str, references: &aap_api::ReferencesFile) {
    let (kind, name, key) = match (&references.config_map_key_ref, &references.secret_key_ref) {
        (Some(c), None) => ("configMapKeyRef", &c.name, &c.key),
        (None, Some(s)) => ("secretKeyRef", &s.name, &s.key),
        _ => {
            v.add(
                at,
                "exactly one of configMapKeyRef and secretKeyRef names the file of references",
            );
            return;
        }
    };
    check_file_key(v, &format!("{at}.{kind}"), name, key);
}

/// A key of an object that is mounted as a file: the object's name, and a key that is a file name.
pub(super) fn check_file_key(v: &mut Issues, at: &str, name: &str, key: &str) {
    let name_at = format!("{at}.name");
    if name.trim().is_empty() {
        v.add(&name_at, "the name is empty");
    } else if let Some(issue) = name_issue(&name_at, name) {
        v.0.push(issue);
    }
    if !is_config_key(key) {
        v.add(
            format!("{at}.key"),
            "the key is the name of the file in the pod: 1 to 253 letters, digits, `-`, `_` and `.`, and not `.`, `..` or a name that starts with `..`",
        );
    }
}

/// The keywords of a `when`, by the rule of adam-rs `when_of`: 1 to 16, each a word adam can match (trimmed, not empty, at
/// most 64 characters, no control or format character). A keyword is never quoted: it may be anything a person typed.
pub(super) fn check_when(v: &mut Issues, at: &str, when: &aap_api::McpWhen) {
    if when.keywords.is_empty() {
        v.add(
            format!("{at}.keywords"),
            "no keyword, so the server would never load: leave `when` out to load it for every run",
        );
    }
    if when.keywords.len() > MAX_WHEN_KEYWORDS {
        v.add(
            format!("{at}.keywords"),
            format!(
                "{} keywords: at most {MAX_WHEN_KEYWORDS}",
                when.keywords.len()
            ),
        );
    }
    for (i, word) in when.keywords.iter().enumerate() {
        if let Some(issue) = when_keyword_issue(word) {
            v.add(format!("{at}.keywords[{i}]"), issue);
        }
    }
}
