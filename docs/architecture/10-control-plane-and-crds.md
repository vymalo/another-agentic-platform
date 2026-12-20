# Permissions of the Platform API

**The permission of each route** (AD-032; names proposed):

| Permission | Routes |
|---|---|
| none beyond a valid token | `GET /v1/me` |
| `platform:agents.read` | every `GET` of `/v1/info`, `/v1/agents`, `/v1/models`, `/v1/tool-servers`, `/v1/environments`, `/v1/security-profiles`, `/v1/tool-universes`, `/v1/policies` and `/v1/routes`, `GET /v1/agents/{name}/yaml`, `GET /v1/agents/{name}/events`, `GET /v1/agents/{name}/revisions` and its `/{revision}` (read only: the operator writes a revision) and `GET /v1/openapi.json` (K8) |
| `platform:agents.write` | `PUT` and `DELETE` of `/v1/agents/{name}`, which includes `spec.suspend` and `spec.access.audience` |
| `platform:agents.own` | **ANR-661.** `PUT` and `DELETE` under `/v1/owners/{owner}/agents/{name}`: create, replace (suspend and resume included) and delete the agents whose `spec.owner` is the owner in the path. It is **scoped by data**, not by route, so it is the orchestrator's and never a person's role **Only this permission may name or change an agent's `spec.account`** (ANR-1100, [AD-073](09-architecture-decisions.md)): any other caller's save carries the stored account over (a save that changes `owner` clears it), and a different one is `403` |
| `platform:agents.read.owner` | **AD-072.** The two `GET`s under `/v1/owners/{owner}/agents`: read, and nothing else. It is the staff service's; the orchestrator holds it beside `platform:agents.own`, because the two reads moved to it, and a person's role holds neither |
| `platform:models.write` | `PUT` and `DELETE` of `/v1/models/{name}` |
| `platform:toolproviders.write` | `PUT` and `DELETE` of `/v1/tool-servers/{name}` |
| `platform:environments.write` | `PUT` and `DELETE` of `/v1/environments/{name}` |
| `platform:securityprofiles.write` | `PUT` and `DELETE` of `/v1/security-profiles/{name}` |
| `platform:tooluniverses.write` | `PUT` and `DELETE` of `/v1/tool-universes/{name}` |
| `platform:policies.write` | `PUT` and `DELETE` of `/v1/policies/{name}` |
| `platform:routes.write` | `PUT` and `DELETE` of `/v1/routes/{name}`. A `PUT` also needs `platform:agents.read`, so the caller can see the agent the route exposes |
| `platform:secrets.pick` | `GET /v1/secret-keys`, **and any write whose body names a secret key** (a model's API key, a tool server's header, a coder's GitHub App key), in addition to the write's own permission |

### Permissions and roles (AD-032)

The owner, 2026-10-05, asked *"can we break down into permissions and let roles provide mappings?"* and chose **Keycloak composite roles**. The names below are **proposed, not final** (§93); a name is in tokens and in every `audience`, so they are confirmed before anything is built.

- **Permissions are client roles** of the client `another-agentic`: fine-grained, one thing each, named `<area>:<noun>.<verb>`, like the orchestrator's `noun.verb` names (`agent.read`, `thread.delete`; another-agentic-system `docs/api/config.md`, "Roles and permissions") with a prefix so that a dashboard permission never collides with an orchestrator role (`user`, `admin`).

| Permission (proposed) | Grants |
|---|---|
| `platform:agents.read` | Read the dashboard: agents, models, tool servers, deployment defaults, View YAML. Draws `/admin` |
| `platform:agents.write` | Create, edit, suspend, resume and delete agents, including their audience |
| `platform:agents.own` | Make, replace, suspend and delete the agents whose `spec.owner` is the owner named in the path of `/v1/owners/{owner}/agents/{name}`, and no other (ANR-661). The orchestrator's and the only one that may name or change an agent's `spec.account` ([AD-073](09-architecture-decisions.md)) |
| `platform:agents.read.owner` | Read the agents whose `spec.owner` is the owner named in the path, and nothing else (AD-072). The staff service's; the orchestrator holds it beside `platform:agents.own` |
| `platform:models.write` | Create, edit and delete `ModelEndpoint`s |
| `platform:toolproviders.write` | Create, edit and delete `ToolProvider`s |
| `platform:environments.write` | Create, edit and delete `AgentEnvironment`s |
| `platform:securityprofiles.write` | Create, edit and delete `SecurityProfile`s. In no default composite role |
| `platform:tooluniverses.write` | Create, edit and delete `ToolUniverse`s |
| `platform:policies.write` | Create, edit and delete `AccessPolicy`s. In no default composite role |
| `platform:routes.write` | Create, edit and delete `AgentRoute`s: it puts an agent on a hostname. In no default composite role |
| `platform:secrets.pick` | See the offered Secret keys and name one in a write (AD-030) |
| `agent.use:<agent-name>` | Use one agent in chat. **Not a dashboard permission:** it is what that agent's `audience` lists (AD-028), and the orchestrator reads it. One per agent, made in Keycloak |

`agent.use:<agent-name>` keeps the orchestrator's `agent.*` family and the colon separates the instance. It is a **role name in the token**; the orchestrator's `agent.read` and `agent.invoke` permissions over the agent's id stay what `auth.roles` gives, and the audience narrows them.

- **Roles are composites** that bundle permissions, made in Keycloak by an administrator of the realm. Proposed: `platform-viewer` (`platform:agents.read`) and `agent-editor` (`platform-viewer` plus `platform:agents.write` and `platform:secrets.pick`). The third is **`admin`, a composite that includes every dashboard permission but `platform:securityprofiles.write`, `platform:policies.write` and `platform:routes.write`**. A person gets those three on purpose. `admin` also keeps what it grants the orchestrator today. The use permissions are bundled the same way. `user` or a group's role is a composite that includes `agent.use:chat`, `agent.use:researcher`. A coder's group role includes `agent.use:coder-me`. The composites are the deployment's to define, and the platform names none of them in code.
- **Keycloak expands composites into the token**: the roles claim (`agentic_roles` on netcup) holds the permissions a person has through any composite. *Unverified:* that the *User Client Role* mapper of the client's configuration (system `deploy/keycloak/README.md`) includes composite-expanded client roles on the realm's Keycloak version. The Keycloak administration guide's section on composite roles does not say it (checked 2026-10-05, <https://www.keycloak.org/docs/latest/server_admin/index.html>); the owner's decision rests on it, so it is tried on the realm before the API is built (D6, D14). *Amended 2026-10-16 (D6):* D6 is built without that try (its tests use an issuer of their own, which puts the roles where they are told to), so the fact is still *unverified*; it is tried on the realm in D14, before the API is switched on in netcup, and the decision on composites rests on it until then.
- **Consequence for the system's repository**: its `deploy/keycloak/` exports (`roles-and-groups.json`, the client) gain these client roles and composites when the dashboard is built (D14). They are not edited by this decision.
- **No role name in code**: `aap-api` knows the permission strings; it never compares a role name, and its configuration lists no role. A deployment that wants another bundle changes a composite in Keycloak and nothing else.

```mermaid
sequenceDiagram
    actor A as Administrator
    participant K as Keycloak
    participant C as Client, web SPA, desktop or mobile
    participant E as Edge, JWT bearer checked
    participant P as Platform API
    participant X as Orchestrator

    A->>K: a composite role includes platform:agents.write and agent.use:coder-me
    A->>K: a person joins the group of that composite
    Note over K: composites are expanded when a token is issued
    C->>K: sign-in with PKCE (AD-044), refresh with the refresh token
    K-->>C: tokens, agentic_roles holds the person's permissions, composites expanded
    C->>E: GET /v1/me, Authorization Bearer
    E->>P: the same request, the token verified
    P->>P: verify issuer, audience, expiry, signature
    P-->>C: the values of agentic_roles that start with platform:
    Note over C: /admin is drawn when platform:agents.read is among them
    C->>P: PUT /v1/agents/coder-me, the same bearer, through the edge
    P->>P: the route needs platform:agents.write, never a role name
    alt the permission is in the token
        P-->>C: 201
    else it is not
        P-->>C: 403, naming platform:agents.write
    end
    C->>X: later, the person's own chat request, the same bearer
    X->>X: the audience of coder-me intersects agentic_roles, agent.use:coder-me
```

A change in Keycloak (a person added to a group, a permission added to a composite) reaches the API and the orchestrator at the person's next token, within the 15 minutes of the access token's lifetime (system `deploy/keycloak/README.md`). The lifecycle of a permission is Keycloak's, not the platform's, so no state diagram is drawn.
