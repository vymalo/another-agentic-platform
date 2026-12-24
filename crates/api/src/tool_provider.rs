//! `ToolProvider`, the v0 subset of §32: one remote MCP server set once and named by the agents
//! that use it (AD-029, §60a "What the custom resources gain").

use std::collections::BTreeMap;

use kube::{CustomResource, KubeSchema};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::config::{McpHeader, McpWhen};
use crate::status::SharedStatus;

/// Where some tools come from: one remote MCP server. An `AgentConfig` names it with
/// `spec.tools.mcpServers.<name>.providerRef`; the operator resolves the reference into the same
/// extra-MCP entry the inline form gives (§60a). A secret is never a value here (AD-024): a header
/// names a Secret key.
// kube-derive's repeated `printcolumn(type_ = …)` trips this lint (a false positive).
#[allow(clippy::duplicated_attributes)]
#[derive(CustomResource, KubeSchema, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[kube(
    group = "agents.vymalo.com",
    version = "v1alpha1",
    kind = "ToolProvider",
    plural = "toolproviders",
    namespaced,
    status = "SharedStatus",
    derive = "PartialEq",
    doc = "Where tools come from, set once and named by the AgentConfigs that use it (spec.tools.mcpServers.<name>.providerRef). v0: one remote MCP server.",
    printcolumn(name = "Title", type_ = "string", json_path = ".spec.title"),
    printcolumn(
        name = "Age",
        type_ = "date",
        json_path = ".metadata.creationTimestamp"
    )
)]
#[serde(rename_all = "camelCase")]
pub struct ToolProviderSpec {
    /// What the dashboard shows. 1 to 128 characters.
    #[schemars(length(min = 1, max = 128))]
    pub title: String,

    /// What kind of provider this is. Absent means `mcp`, the only kind served today: a provider of
    /// another kind is refused, not ignored.
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub provider_type: Option<ProviderType>,

    /// The remote MCP server. The only kind of provider in v0 (§32 lists more).
    pub mcp: ProviderMcp,

    /// Who may see the provider's tools. Absent means visible to the agent and not to an external
    /// MCP client. Kept for the day the MCP interface is served: it has no effect now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<ProviderVisibility>,
}

/// The kinds of provider the platform serves. A closed enum: another kind is a schema error until
/// the platform serves it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum ProviderType {
    /// One remote MCP server.
    #[serde(rename = "mcp")]
    Mcp,
}

/// The transports a provider's MCP server is reached over. A closed enum: a stdio server is a
/// process the agent starts, not a provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum ProviderTransport {
    /// Streamable HTTP, over the `url`.
    #[serde(rename = "streamable-http")]
    StreamableHttp,
}

/// Who may see a provider's tools.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("!has(self.externalMcp) || !self.externalMcp").message("visibility.externalMcp is false while the MCP interface is refused (interfaces.mcp.enabled must be false)"))]
pub struct ProviderVisibility {
    /// The agent that names the provider sees its tools. Default `true`.
    #[serde(default = "yes")]
    pub agent: bool,

    /// An external MCP client sees its tools. Only `false` is accepted now.
    #[serde(default)]
    pub external_mcp: bool,
}

fn yes() -> bool {
    true
}

/// One remote MCP server, in the shape of an inline `AgentConfig` `mcpServers` entry, plus the
/// allow-list of its tools.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProviderMcp {
    /// Its `http` or `https` URL, 1 to 2048 characters. The operator checks it as an inline
    /// server's: no user name, password or `${…}` in it, which would put a secret in a log.
    #[schemars(length(min = 1, max = 2048))]
    pub url: String,

    /// How the server is reached. Absent means `streamable-http`, the only transport served.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<ProviderTransport>,

    /// Request headers, by header name, at most 32. Each value is a Secret key.
    #[serde(default)]
    #[schemars(extend("maxProperties" = 32))]
    pub headers: BTreeMap<String, McpHeader>,

    /// The tools of the server the agent may call, at most 32. Empty: every tool of the server.
    /// The operator writes it as the server's `tools` in the MCP file, which adam-rs reads as an
    /// allow-list; an entry adam cannot name for the model (letters, digits, `-` and `_`, not
    /// starting with `_`, `<server>__<tool>` at most 64 characters) makes the agent `ConfigInvalid`.
    #[serde(default)]
    #[schemars(length(max = 32))]
    pub tools: Vec<String>,

    /// The agent starts without it when it is unreachable.
    #[serde(default)]
    pub optional: bool,

    /// Load the server on demand (`when` of adam-rs `mcp.json`, ADR 0066): its tools are offered only to a
    /// run whose task mentions a keyword, and the model loads them otherwise. The server's name in the
    /// agent's `mcpServers` becomes the group's name (lowercase letters, digits and single `_`, at most 40
    /// characters). An agent's own `when` beside the `providerRef` wins. Absent: loaded for every run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<McpWhen>,

    /// Share the files its tools return with the person (`files: true` of adam-rs `mcp.json`) instead of
    /// describing them to the model. Shared when this or the agent's own `files` says so.
    #[serde(default)]
    pub files: bool,

    /// The tools that wait for the person's yes before each call, in every agent that uses the provider, at most
    /// 32: a tool's own name (`send`), or its start and a `*` (`send_*`, or `*` for every tool). An agent's
    /// `requireApproval` adds to it and cannot take from it. The coder never asks, so it refuses a provider that
    /// has one. The agent's image must read `APPROVAL_TOOLS`: an older one asks about nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(length(max = 32), inner(length(min = 1, max = 64)))]
    pub require_approval: Vec<String>,
}
