//! Reading the references of an `AgentConfig` into the inline form (§60a, AD-029).
//!
//! `materialize` turns a config that names a `ModelEndpoint`, `ToolProvider`s or no image into the
//! config whose fields say it: the endpoint's address and key where `model` had `endpointRef`, the
//! provider's URL and headers where a server had `providerRef`, the operator's default where there was
//! no image. Validation and resolution then run on **that** config, by the same code that reads an
//! inline one, which is what makes the two forms equal: an endpoint with the address and key of an
//! inline model gives the same variables, the same digest and the same pods. Nothing here knows an
//! environment variable.
//!
//! Two things have no inline field and travel beside the config: where a field came from ([`Origins`]),
//! so an issue about a provider's URL names the provider and not the server of the config, and a
//! provider's allow-list of tools.

use std::collections::{BTreeMap, BTreeSet};

mod environment;
mod security;
mod tool_universe;

use aap_api::{AgentConfig, Image};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;

use crate::externals::Externals;
use crate::syntax::{approval_covers, approval_list_issues, is_dns_subdomain};
use crate::tool_universe::narrow;
use crate::validate::ConfigIssue;

/// Where the fields of the materialized config came from, when not from the config itself.
#[derive(Clone, Debug, Default)]
pub(crate) struct Origins {
    /// The `ModelEndpoint` `model.baseUrl` and `model.apiKeySecretRef` were read from.
    pub endpoint: Option<String>,
    /// The `AgentEnvironment` `spec.environment` was read from.
    pub environment: Option<String>,
    /// The `ToolUniverse` `spec.tools` was read from (the one the config names; its parents are folded into it).
    pub tool_universe: Option<String>,
    /// The universe whose entry won, by server name (`tools.mcpServers`), and the one that gave `githubMcp`: an issue about a
    /// field of the folded tools names the universe that wrote it, which may be one the config's own extends.
    pub tool_servers: BTreeMap<String, String>,
    pub tool_github: Option<String>,
    /// What the `SecurityProfile` `spec.security` was read from gave: its name, and whether it asks for a digest.
    pub security: Option<crate::security_profile::ResolvedSecurity>,
    /// The `ToolProvider` each server of `tools.mcpServers` was read from, by server name.
    pub servers: BTreeMap<String, ProviderOrigin>,
    /// The text of the model's profile file as an `AgentRevision` recorded it (AD-088): used as it is, in place of reading
    /// it from the endpoint, which a recorded config no longer names.
    pub recorded_profiles: Option<String>,
}

/// A server that came from a `ToolProvider`.
#[derive(Clone, Debug)]
pub(crate) struct ProviderOrigin {
    /// The provider's name.
    pub provider: String,
    /// Its `mcp.tools`, as written. Empty: every tool.
    pub tools: Vec<String>,
    /// The server's `when` is the provider's own (the agent's entry set none): an issue about its keywords is the
    /// provider's to fix.
    pub when_is_providers: bool,
}

/// A config with its references read, and what could not be.
#[derive(Clone, Debug)]
pub(crate) struct Materialized {
    /// The config with every reference that was found replaced by what it names. A reference that was
    /// not found stays (and `issues` says so); `resolve` never reads such a config, because it
    /// refuses first.
    pub config: AgentConfig,
    pub origins: Origins,
    /// The references that could not be read, and the image that is neither named nor defaulted.
    pub issues: Vec<ConfigIssue>,
}

/// The object `name` of `map`, or the sentence that says why there is none. When the cluster does not
/// serve the kind (`not_installed`) nobody can create the object: the sentence says what to install.
pub(crate) fn find<'a, T>(
    map: &'a BTreeMap<String, T>,
    kind: &str,
    not_installed: &BTreeSet<String>,
    name: &str,
    namespace: Option<&str>,
    meta: impl Fn(&T) -> &ObjectMeta,
    instead: &str,
) -> Result<&'a T, String> {
    let at = namespace.unwrap_or("(none)");
    if not_installed.contains(kind) {
        return Err(format!(
            "{kind} {name:?} cannot be read: this cluster does not serve the kind {kind}, because its CustomResourceDefinition is not installed (install the CRDs chart, deploy/operator-crds, which holds every kind of agents.vymalo.com), or {instead}"
        ));
    }
    let Some(found) = map.get(name) else {
        return Err(format!(
            "{kind} {name:?} was not found in namespace {at:?}: create it, or {instead}"
        ));
    };
    match (meta(found).namespace.as_deref(), namespace) {
        (Some(there), Some(here)) if there != here => Err(format!(
            "{kind} {name:?} is in namespace {there:?} and the config in {here:?}: a reference is to the same namespace"
        )),
        _ => Ok(found),
    }
}

/// The issue of a reference and its inline form both set: the CRD's rule, held again for an object that reached the
/// controller without an API server's CEL.
fn exclusive(field: &str, inline: &str) -> ConfigIssue {
    ConfigIssue {
        field: format!("AgentConfig {field}"),
        message: format!("{field} is exclusive with {inline}"),
    }
}

/// Read the references of `config` out of `externals`.
pub(crate) fn materialize(config: &AgentConfig, externals: &Externals) -> Materialized {
    let me = "AgentConfig";
    let namespace = config.metadata.namespace.as_deref();
    let mut out = config.clone();
    let mut origins = Origins::default();
    let mut issues = Vec::new();

    // The model. Only the valid shape is read: with an endpoint *and* an address, the exclusivity is
    // what `validate` reports, and nothing is guessed. An A2A image has no model (AD-054).
    if let Some(model) = &config.spec.model
        && let (Some(r), None, None) = (
            &model.endpoint_ref,
            &model.base_url,
            &model.api_key_secret_ref,
        )
        && is_dns_subdomain(&r.name)
    {
        match find(
            &externals.model_endpoints,
            "ModelEndpoint",
            &externals.kinds_not_installed,
            &r.name,
            namespace,
            |e| &e.metadata,
            "set spec.model.baseUrl and spec.model.apiKeySecretRef inline",
        ) {
            Ok(endpoint) => {
                if let Some(model) = &mut out.spec.model {
                    model.endpoint_ref = None;
                    model.base_url = Some(endpoint.spec.base_url.clone());
                    model.api_key_secret_ref = endpoint.spec.api_key_secret_ref.clone();
                }
                origins.endpoint = Some(r.name.clone());
            }
            Err(message) => issues.push(ConfigIssue {
                field: format!("{me} spec.model.endpointRef"),
                message,
            }),
        }
    }

    // A universe first: its flattened tools are what the servers below are read from, so a `providerRef` inside a universe
    // is read as one of the config itself. Then the servers: a server is read when it is a reference and nothing else.
    let includes = tool_universe::read(config, externals, &mut out, &mut origins, &mut issues);
    let servers = out.spec.tools.mcp_servers.clone();
    for (id, server) in &servers {
        let Some(r) = &server.provider_ref else {
            continue;
        };
        if server.url.is_some() || !server.headers.is_empty() || !is_dns_subdomain(&r.name) {
            continue;
        }
        match find(
            &externals.tool_providers,
            "ToolProvider",
            &externals.kinds_not_installed,
            &r.name,
            namespace,
            |p| &p.metadata,
            "give the server a url (and headers) inline",
        ) {
            Ok(provider) => {
                let mcp = &provider.spec.mcp;
                if let Some(s) = out.spec.tools.mcp_servers.get_mut(id) {
                    s.provider_ref = None;
                    s.url = Some(mcp.url.clone());
                    s.headers.clone_from(&mcp.headers);
                    // The server is optional when either the agent's entry or the provider says so:
                    // the agent's field has a default (false), so "absent" cannot be told from
                    // "false", and a rule that lets the agent's entry override the provider's would
                    // make the provider's `optional: true` unreachable from a plain `providerRef`.
                    s.optional = server.optional || mcp.optional;
                    // `files` is read as `optional` is (a bool the agent cannot unset beside a provider that
                    // sets it). `when` is an `Option`: the agent's own wins when it is set, else the provider's,
                    // because the words that load a server belong to what the agent does.
                    s.files = server.files || mcp.files;
                    s.when = server.when.clone().or_else(|| mcp.when.clone());
                }
                // The universe's `include` narrows the provider's own list (an empty result is refused: adam reads it as "every tool").
                // Checked against the provider's own list, before `include` narrows it: a name it does not have holds nothing
                // back, and must not look as if it did.
                for (field, entries) in [
                    (
                        format!("ToolProvider {} spec.mcp.requireApproval", r.name),
                        &mcp.require_approval,
                    ),
                    (
                        format!("{me} spec.tools.mcpServers[{id}].requireApproval"),
                        &server.require_approval,
                    ),
                ] {
                    issues.extend(
                        approval_list_issues(id, entries)
                            .into_iter()
                            .map(|message| ConfigIssue {
                                field: field.clone(),
                                message,
                            }),
                    );
                    issues.extend(unheld(&mcp.tools, entries).map(|entry| ConfigIssue {
                        message: format!("{entry:?} is no tool ToolProvider {} offers (spec.mcp.tools), so nothing would wait for a yes", r.name),
                        field: field.clone(),
                    }));
                }
                let tools = match includes.get(id) {
                    None => mcp.tools.clone(),
                    Some(include) => match narrow(id, &mcp.tools, include) {
                        Ok(narrowed) => narrowed.tools,
                        Err(why) => {
                            issues.push(ConfigIssue {
                                field: format!("{me} spec.toolUniverseRef"),
                                message: why.to_string(),
                            });
                            mcp.tools.clone()
                        }
                    },
                };
                if let Some(s) = out.spec.tools.mcp_servers.get_mut(id) {
                    // Both lists hold, so an agent can only add. An entry for a tool the agent does not get is left
                    // out: adam refuses to start on a name that is none of its tools.
                    s.require_approval = mcp
                        .require_approval
                        .iter()
                        .chain(&server.require_approval)
                        .filter(|entry| {
                            tools.is_empty() || tools.iter().any(|t| approval_covers(entry, t))
                        })
                        .cloned()
                        .collect::<std::collections::BTreeSet<_>>()
                        .into_iter()
                        .collect();
                }
                origins.servers.insert(
                    id.clone(),
                    ProviderOrigin {
                        provider: r.name.clone(),
                        tools,
                        when_is_providers: server.when.is_none() && mcp.when.is_some(),
                    },
                );
            }
            Err(message) => issues.push(ConfigIssue {
                field: format!("{me} spec.tools.mcpServers[{id}].providerRef"),
                message,
            }),
        }
    }

    // The shared environment: read into `spec.environment`, or an issue that names it.
    environment::read(config, externals, &mut out, &mut origins, &mut issues);
    // The shared security profile: read into `spec.security`, or an issue that names it.
    security::read(config, externals, &mut out, &mut origins, &mut issues);

    // The GitHub identity (ADR 0131, decision 8): the App the operator found for the service's person, read as if the config
    // had named it. The marker stays when none was found, and the issue says so.
    if let Some(coder) = config
        .spec
        .harness
        .adam
        .as_ref()
        .and_then(|a| a.coder.as_ref())
        && coder.github.identity.is_some()
        && coder.github.app.is_none()
        && coder.github.token.is_none()
    {
        match &externals.github_app {
            Some(app) => {
                if let Some(c) = out
                    .spec
                    .harness
                    .adam
                    .as_mut()
                    .and_then(|a| a.coder.as_mut())
                {
                    c.github.identity = None;
                    c.github.app = Some(app.clone());
                }
            }
            None => issues.push(ConfigIssue {
                field: format!("{me} spec.harness.adam.coder.github.identity"),
                message: "no GitHub App was found for this agent: its AgentService needs `spec.account` (the person it belongs to), that person needs to have made an App for it or for all their agents (the platform's /github-app flow), and this operator needs the platform's address (the file's `githubApps`); or name `github.app` or `github.token`".to_owned(),
            }),
        }
    }

    // The image: the config's own, else the operator's default, else nothing to start. An A2A image
    // names its own in the harness and never takes the operator's (AD-054).
    // A reference that could not be read is still there, and its issue is the one to fix: no second one about the image.
    if crate::plan::a2a(config).is_none()
        && out.spec.environment.image.is_none()
        && out.spec.environment_ref.is_none()
    {
        let default = externals
            .default_image
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty());
        match default {
            Some(d) if d.contains(char::is_whitespace) => issues.push(ConfigIssue {
                field: "operator defaults.agentImage".to_owned(),
                message: format!(
                    "{d:?} has white space in it: the operator's default image is a reference such as repository:tag@sha256:…, and this config names no image of its own"
                ),
            }),
            Some(d) => {
                out.spec.environment.image = Some(Image {
                    reference: d.to_owned(),
                });
            }
            None => issues.push(ConfigIssue {
                field: format!("{me} spec.environment.image"),
                message: "no image, and this operator has no default agent image (the operator configuration file's defaults.agentImage): name an image in the config, or give the operator a default".to_owned(),
            }),
        }
    }

    Materialized {
        config: out,
        origins,
        issues,
    }
}

/// The entries of a `requireApproval` that hold back none of the tools a provider lists. An empty list means every tool of
/// the server, which only the running agent knows.
fn unheld<'a>(tools: &'a [String], entries: &'a [String]) -> impl Iterator<Item = &'a String> {
    entries
        .iter()
        .filter(move |e| !tools.is_empty() && !tools.iter().any(|t| approval_covers(e, t)))
}
