//! `ToolUniverse`: a named set of tools that other sets build on (AD-089). Its spec has the shape of the inline
//! `AgentConfig.spec.tools`, plus `extends` (composition) and a per-server `include` (a narrower tool list).
//!
//! The kind is read, never written, by the operator. The pure rules that fold a chain of universes into one
//! `Tools` are in `aap-domain` (`flatten`); this file is the schema and the checks the API server can make alone.

use std::collections::BTreeMap;

use kube::{CustomResource, KubeSchema};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::common::NameRef;
use crate::config::{GithubMcp, McpHeader, McpServer, McpWhen};
use crate::status::SharedStatus;

/// The most universes one universe lists in `extends`.
pub const MAX_EXTENDS: usize = 8;

/// The deepest chain of universes: the one a config names counts as 1, so its parent is 2 and a fifth link is refused.
pub const MAX_UNIVERSE_DEPTH: usize = 4;

/// The most universes one resolution reads, parents of parents included.
pub const MAX_UNIVERSES_PER_RESOLUTION: usize = 16;

/// The most servers one universe lists, and the most tools in one `include`.
pub const MAX_UNIVERSE_SERVERS: usize = 32;

/// One entry of `extends`: the name of a `ToolUniverse` of the same namespace. It has the wire shape of a `NameRef`,
/// `{name}`, but its name is bounded at 253 characters (the longest name Kubernetes allows), so the API server can
/// estimate the cost of the rule that checks `extends` for duplicates.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UniverseRef {
    /// Name of the universe.
    #[schemars(length(min = 1, max = 253))]
    pub name: String,
}

/// A reusable set of tools. An `AgentConfig` names it with `spec.toolUniverseRef`, instead of an inline `tools`
/// (a later slice adds that field). Parents come first, in the listed order; the later entry of a server wins
/// whole; `allowInsecureHttp` counts only on the universe the config names.
// kube-derive's repeated `printcolumn(type_ = …)` trips this lint (a false positive).
#[allow(clippy::duplicated_attributes)]
#[derive(CustomResource, KubeSchema, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[kube(
    group = "agents.vymalo.com",
    version = "v1alpha1",
    kind = "ToolUniverse",
    plural = "tooluniverses",
    namespaced,
    status = "SharedStatus",
    derive = "PartialEq",
    doc = "A named set of tools, set once and built from other sets by extends (AD-089). It has the shape of AgentConfig.spec.tools, plus extends and a per-server include.",
    printcolumn(
        name = "Age",
        type_ = "date",
        json_path = ".metadata.creationTimestamp"
    )
)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("!has(self.extends) || self.extends.all(e, self.extends.exists_one(x, x.name == e.name))").message("extends: each universe is listed once"))]
pub struct ToolUniverseSpec {
    /// The universes this one builds on, at most 8, in order. A later one wins over an earlier one, and this
    /// universe's own entries win over all of them. The chain is at most 4 deep and 16 universes in all; a
    /// cycle makes the config that reaches it `ConfigInvalid`.
    #[serde(default)]
    #[schemars(length(max = MAX_EXTENDS))]
    pub extends: Vec<UniverseRef>,

    /// The read-only GitHub MCP server, as a native sidecar. When set, it replaces the one a parent set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_mcp: Option<GithubMcp>,

    /// MCP servers, by name, at most 32. An entry replaces a parent's entry of the same name as a whole.
    #[serde(default)]
    #[schemars(extend("maxProperties" = 32))]
    pub mcp_servers: BTreeMap<String, UniverseMcpServer>,

    /// Allow a plain `http://` MCP server on another machine. Read only from the universe a config names, never
    /// from a parent: a parent must not widen what the agents of its children may reach.
    #[serde(default)]
    pub allow_insecure_http: bool,
}

/// One MCP server of a universe: the shape of an inline `mcpServers` entry, plus `include`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("!has(self.providerRef) || (!has(self.url) && (!has(self.headers) || self.headers.size() == 0))").message("a universe's mcpServers entry: providerRef is exclusive with url and headers"))]
#[x_kube(validation = Rule::new("has(self.providerRef) || has(self.url)").message("a universe's mcpServers entry needs a url, or a providerRef"))]
#[x_kube(validation = Rule::new("!has(self.include) || self.include.size() == 0 || has(self.providerRef)").message("a universe's mcpServers entry: include needs a providerRef"))]
pub struct UniverseMcpServer {
    /// A `ToolProvider` of the same namespace. Exclusive with `url` and `headers`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_ref: Option<NameRef>,

    /// Its `http` or `https` URL, as an inline server's. Required unless `providerRef` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,

    /// Request headers, by header name. Each value is a Secret key. Not with `providerRef`.
    #[serde(default)]
    pub headers: BTreeMap<String, McpHeader>,

    /// The agent starts without it when it is unreachable.
    #[serde(default)]
    pub optional: bool,

    /// Load the server on demand, as an inline server's `when`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<McpWhen>,

    /// Share the files its tools return with the person, as an inline server's `files`.
    #[serde(default)]
    pub files: bool,

    /// The tools that wait for the person's yes, as an inline server's `requireApproval`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(length(max = 32), inner(length(min = 1, max = 64)))]
    pub require_approval: Vec<String>,

    /// The tools of the provider this universe offers, at most 32. The agent may call the provider's own tools
    /// that are also listed here; the provider's empty list means every tool, so then this list is the whole
    /// allow-list. A name the provider does not list is an issue of the universe, not a refusal: the provider
    /// may add it later. Only with `providerRef`. Empty: the provider's list as it is.
    #[serde(default)]
    #[schemars(length(max = MAX_UNIVERSE_SERVERS), inner(length(min = 1, max = 64)))]
    pub include: Vec<String>,
}

impl UniverseMcpServer {
    /// The server as an inline `AgentConfig` entry holds it. `include` has no inline field and is left out: the
    /// reader of a universe applies it beside the provider's own list.
    #[must_use]
    pub fn to_server(&self) -> McpServer {
        McpServer {
            provider_ref: self.provider_ref.clone(),
            url: self.url.clone(),
            headers: self.headers.clone(),
            optional: self.optional,
            when: self.when.clone(),
            files: self.files,
            require_approval: self.require_approval.clone(),
        }
    }
}
