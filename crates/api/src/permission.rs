//! The permissions of the Platform API (§60a, AD-032) as compile-time constants.
//!
//! A permission is a Keycloak client role of the client `another-agentic`; Keycloak expands the
//! composite roles into the roles claim of the token, so the claim holds the permissions a person has
//! however they came by them. **The API checks one of these strings, never a role name**, and its
//! configuration lists no role: a deployment that wants another bundle changes a composite in
//! Keycloak and nothing else. The names are *proposed, not final* (§93): a name is in tokens and in
//! every `audience`, so the owner confirms them before the API is built (D7).
//!
//! `agent.use:<agent-name>` is **not** one of them: it is what an agent's `audience` lists
//! (AD-028), the orchestrator reads it, and the dashboard only writes it ([`use_permission`]).

/// What every dashboard permission starts with, and what `GET /v1/me` filters the roles claim by.
pub const PREFIX: &str = "platform:";

/// Read the dashboard: agents, models, tool servers, the deployment's defaults and View YAML. Draws
/// `/admin`. Guards every `GET` of `/v1/info`, `/v1/agents`, `/v1/models` and `/v1/tool-servers`, and
/// `GET /v1/agents/{name}/yaml`.
pub const AGENTS_READ: &str = "platform:agents.read";

/// Create, edit, suspend, resume and delete agents, audience included. Guards `PUT` and `DELETE` of
/// `/v1/agents/{name}`.
pub const AGENTS_WRITE: &str = "platform:agents.write";

/// Read, make, replace, suspend and delete **the agents whose `spec.owner` is the owner named in the path**, and no other
/// agent. Guards the four routes under `/v1/owners/{owner}/agents`; an agent with another owner, or none, is answered as
/// one that does not exist. It is data-scoped on purpose: unlike [`AGENTS_WRITE`], it is the orchestrator's, which makes
/// one coder per person, and must never be granted to a person's own role. It also opens the one read of an App by its
/// webhook hook, `GET /github-apps/by-hook/{hook}` on the workload listener (ADR 0136): the orchestrator's alone.
pub const AGENTS_OWN: &str = "platform:agents.own";

/// Read, and only read, **the agents whose `spec.owner` is the owner named in the path**. Guards the two `GET`s under
/// `/v1/owners/{owner}/agents` and no other route: never a create, replace or delete. It is the staff service's, mapped to its
/// workload certificate (AD-072); a person's role must hold neither it nor [`AGENTS_OWN`], and the orchestrator holds both.
pub const AGENTS_READ_OWNER: &str = "platform:agents.read.owner";

/// Create, edit and delete `ModelEndpoint`s. Guards `PUT` and `DELETE` of `/v1/models/{name}`.
pub const MODELS_WRITE: &str = "platform:models.write";

/// Create, edit and delete `ToolProvider`s. Guards `PUT` and `DELETE` of `/v1/tool-servers/{name}`.
pub const TOOLPROVIDERS_WRITE: &str = "platform:toolproviders.write";

/// Create, edit and delete `AgentEnvironment`s. Guards `PUT` and `DELETE` of `/v1/environments/{name}`. A shared environment
/// sets the image of many agents: as sensitive as `platform:agents.write`, and held apart from it.
pub const ENVIRONMENTS_WRITE: &str = "platform:environments.write";

/// Create, edit and delete `SecurityProfile`s. Guards `PUT` and `DELETE` of `/v1/security-profiles/{name}`. **Never part of a
/// default composite role**: a weaker profile reaches every agent that names it.
pub const SECURITYPROFILES_WRITE: &str = "platform:securityprofiles.write";

/// Create, edit and delete `ToolUniverse`s. Guards `PUT` and `DELETE` of `/v1/tool-universes/{name}`.
pub const TOOLUNIVERSES_WRITE: &str = "platform:tooluniverses.write";

/// Create, edit and delete `AccessPolicy`s. Guards `PUT` and `DELETE` of `/v1/policies/{name}`. Authorization data: **never part
/// of a default composite role**, and separate from agent write.
pub const POLICIES_WRITE: &str = "platform:policies.write";

/// See the offered Secret keys and name one in a write (AD-030). Guards `GET /v1/secret-keys`, **and
/// any write whose body names a secret key**, in addition to the write's own permission.
pub const SECRETS_PICK: &str = "platform:secrets.pick";

/// Every permission of the dashboard, in the order of the table of AD-032.
pub const ALL: [&str; 11] = [
    AGENTS_READ,
    AGENTS_WRITE,
    AGENTS_OWN,
    AGENTS_READ_OWNER,
    MODELS_WRITE,
    TOOLPROVIDERS_WRITE,
    ENVIRONMENTS_WRITE,
    SECURITYPROFILES_WRITE,
    TOOLUNIVERSES_WRITE,
    POLICIES_WRITE,
    SECRETS_PICK,
];

/// Permissions of kinds whose routes are not built yet, one per kind (the names are *proposed*, as the others were). A kind's pull
/// request moves its constant into [`ALL`], with its routes and its row in the table of AD-032: until then no route checks it,
/// and the table does not list it.
pub mod later {
    /// Create, edit and delete `AgentRoute`s. Guards `/v1/routes`. A route exposes an agent: separate from agent write.
    pub const ROUTES_WRITE: &str = "platform:routes.write";

    /// Every permission of a kind not served yet.
    pub const ALL: [&str; 1] = [ROUTES_WRITE];
}

/// The convention of AD-028: the use permission of an agent, which its `audience` lists. At most 50
/// characters for a name of at most 40.
#[must_use]
pub fn use_permission(agent: &str) -> String {
    format!("agent.use:{agent}")
}
