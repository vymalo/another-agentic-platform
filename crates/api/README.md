# aap-api

The CRD types of the v0 operator, and nothing else: `AgentService` and `AgentConfig`, group
`agents.vymalo.com`, version `v1alpha1`, namespaced. The specification is
[§59a](../../docs/architecture/10-control-plane-and-crds.md#59a-operator-v0-adam-rs-agents)
("The v0 CRDs", "Validation"); this crate follows it field for field, in camelCase.

For the admin dashboard it also has the two kinds of
[§60a](../../docs/architecture/10-control-plane-and-crds.md#what-the-custom-resources-gain), slice D1: `ModelEndpoint`
and `ToolProvider` (a v0 subset: one remote MCP server), the fields that reference them, `access.audience`, and an
optional `environment.image`. All additive to `v1alpha1`: an object written before D1 is valid and means what it meant,
with one exception: `tools.mcpServers` now holds at most 32 servers (see *Bounds*; **confirmed by the owner on 2026-10-15**, existing
configs included), so an `AgentConfig` stored with more would be refused on its next change.

No client, no controller, no I/O: the crate derives the types with `kube` (`CustomResource`,
`KubeSchema`), `schemars` and `serde`, and returns the definitions.

```rust
let crds: Vec<CustomResourceDefinition> = aap_api::crds(); // AgentConfig, AgentService, ModelEndpoint, ToolProvider
```

`operator crdgen` ([`bin/operator`](../../bin/operator/README.md)) prints them as YAML into
[`deploy/crds/agents.vymalo.com.yaml`](../../deploy/crds/agents.vymalo.com.yaml).

## Public API

| Item | What |
|---|---|
| `AgentService`, `AgentServiceSpec`, `AgentServiceStatus` | The service: `configRef`, `interfaces`, `scaling`, `suspend`, `store`, `access`, `registry`, `deletionPolicy`, `release` (R1), and the status the controller writes |
| `AgentConfig`, `AgentConfigSpec`, `AgentConfigStatus` | The config: `harness` (`adam-rs`, or `a2a` since K11a), `model` (optional; required of `adam-rs`), `tools`, `environment`, `security`, `extraEnv` |
| `ModelEndpoint`, `ModelEndpointSpec` | An OpenAI-compatible endpoint set once (`title`, `baseUrl`, `apiKeySecretRef`, `models`), named by `AgentConfig.spec.model.endpointRef`. Its status is a `SharedStatus` (K2) |
| `ToolProvider`, `ToolProviderSpec`, `ProviderMcp` | One remote MCP server set once (`title`, `mcp: { url, headers, tools, optional }`), named by `AgentConfig.spec.tools.mcpServers.<n>.providerRef`. Its status is a `SharedStatus` (K2) |
| `SharedStatus`, `MAX_USED_BY` | K2: the status of the two shared kinds, written by the operator and never by a person: `observedGeneration`, `usedBy` (the `AgentService`s of the namespace that run a config naming the object, sorted, **at most `MAX_USED_BY` = 64**, the bound being the operator's and not the schema's), counting a service being deleted and not one whose config is missing, so it may differ for a moment from the Platform API's own `usedBy`, which reads the cluster at the request and counts every owner's agents, `usedByMore` (how many are not listed; absent at zero) and the conditions `Accepted` (`Valid` / `Invalid`), `InUse` (`Referenced` / `Unreferenced`) and `AgentsReady` (`AllReady` / `SomeNotReady` / `NoAgents`, status `Unknown`). **It never holds a secret, a header value, a URL's credentials or a token** (§60a). **K3b:** a `ToolProvider` the deployment probes also has `probe` (the tool names the server listed, sorted, each once, at most `MAX_PROBED_TOOLS` = 64, `probe.toolsMore` for the rest, and `probe.incomplete` when the server still named a cursor after five pages) and the `Reachable` condition (`Probed`, `NeedsHeader`, `Invalid`, `Unreachable`, `NotMcp` or `Timeout`; `Unknown` when the server names a header, `False` when it does not answer or is not MCP); both absent when probing is off or the object was not probed, and no tool description, schema or URL is in them |
| `SecretKeyRef { name, key }` | **A secret is never a value (AD-024)**: a field that needs one names a Secret and a key. A test fails if a string field is named like a secret |
| `condition_type`, `reason` | The condition types and reasons of §59a, "Status" (and K2's, §60a), as constants, so the controller and its tests do not spell them twice |
| `crds()` | The four `CustomResourceDefinition`s, in a fixed order: `AgentConfig`, `AgentService`, `ModelEndpoint`, `ToolProvider` |
| `GROUP`, `VERSION` | `agents.vymalo.com`, `v1alpha1` |
| `permission::{AGENTS_READ, AGENTS_WRITE, MODELS_WRITE, TOOLPROVIDERS_WRITE, SECRETS_PICK, ALL, PREFIX}` | The permissions of the Platform API as compile-time constants (slice D4, AD-032): what a route asks of the roles claim of a token. See *Permissions* below |

Optional settings of `adam-coder` are `Option`s: a field left out is not set, and the binary's own
default applies (the operator does not copy adam's defaults). The defaults the schema does apply
are the platform's own: `scaling` (`combined`, 1 worker), `suspend: false`, `deletionPolicy:
Retain`, `interfaces` (nothing exposed), `githubMcp` (`sidecar: true`, `port: 8082`).

## Run pods (D15a)

| Field | Shape |
|---|---|
| `AgentConfig.spec.harness.adam.coder.runPods` | Optional `{ sizeClass }` (`aap_api::RunPods`). **Absent: no run pods**, and the object serialises as it did before the field. `sizeClass` is a non-empty text and defaults to `standard` (`aap_api::STANDARD_CLASS`) when `runPods: {}` is written; the name of a class of the operator chart's `runPodClasses`. Whether the class exists, and the rest (the work volume, the variables), is `aap-domain`'s, because it depends on what the deployment gives |

A coder that sets it runs the commands of a run in pods of their own (adam-rs #131); `adam-agent` has no `coder` block, so
there it is nothing. Nothing else about run pods is a field of the config: the image, the quota, the network policy and the placement are the
deployment's (the operator chart's `runPods`), so that a person who may edit an agent cannot widen them. [`examples/coder-run-pods.yaml`](../../examples/coder-run-pods.yaml).

## The A2A harness (K11a, AD-054)

`harness.type` is `adam-rs` (the default, AD-022) or `a2a`: an image that serves A2A itself. The two blocks are exclusive (CEL), and
`harness.adam` is optional, so the schema no longer requires it; `model` is optional too and required only of `adam-rs` (CEL:
`self.harness.type != 'adam-rs' || has(self.model)`).

| Field | Shape |
|---|---|
| `AgentConfig.spec.harness.a2a` | `{ image, port?, cardPath?, healthPath?, env? }`, only with `type: a2a` |
| `…a2a.image` | An `Image` (`ref`): the harness's own. `environment.image` is refused with it (`aap-domain`), and the operator's `defaults.agentImage` never applies |
| `…a2a.port` | 1 to 65535, `8080` by default: the container's port, the Service's and the `NetworkPolicy`'s |
| `…a2a.cardPath` | A path, `/.well-known/agent-card.json` by default: where the image serves its card, and what the registry's `href` names |
| `…a2a.healthPath` | A path, `/healthz` by default: the startup and readiness probes' path |
| `…a2a.env` | At most 64 entries (`MAX_A2A_ENV`), each `{ name, value }` or `{ name, secretKeyRef }`, exactly one (CEL) |

`model`, `environment.image`, `environment.cache`, `environment.volumes`, `tools`, `extraEnv` and `scaling.topology: split` are refused
for an `a2a` harness by `aap-domain` (an image that serves A2A itself brings its own model, cache, volumes, tools and variables, and is one
server). [`examples/a2a.yaml`](../../examples/a2a.yaml). The dashboard's forms are the adam-rs harness's: an `a2a` config is YAML only
(`aap-forms` says why).

## Release channels (R1, AD-059)

| Field | Shape |
|---|---|
| `AgentService.spec.release` | Optional `{ defaultChannel, channels }` (`aap_api::Release`). **Absent: one revision, replaced in place**, the workload keeps the name `<service>`, and the object serialises as it did. `spec.release` is in no form: an object that carries it is YAML only, and says so with the field. |
| `release.channels` | Channel name to `{ configRef: { name } }` (`ChannelTarget`), at most 8. A channel is a **pointer** to an `AgentConfig`, so promoting one is editing one line and a rollback is moving it back; it is not a copy of the config. |
| `release.defaultChannel` | The channel a request that names none gets. One of `channels`, at most 32 characters. |
| `status.revisions[]` | `name` (`<service>-r<n>`, `n` counting the service's digests), `digest` (`sha256:<hex>`, as `status.config.digest`), `epochs` (`min`, `max`: the range adam's ADR 0076 says the image replays), `phase` (`Current`, `Draining`, `Retired`), `readyReplicas`, and `openRuns` (epoch, as text, to a count — **absent is not zero**: no answer from the agent, and a revision is never retired on a missing answer) |

**Nothing reads `spec.release` yet.** R3 names a workload per live revision (`<service>-r<n>`) and R4's drain controller
computes `status.revisions`; until then the controller **carries `status.revisions` over as it was**, so a pass cannot
lose it. A service without `spec.release` is byte for byte what it was, and the parity goldens do not move
([`examples/release.yaml`](../../examples/release.yaml), §10a of the architecture).

## The dashboard's fields (D1)

| Field | Shape |
|---|---|
| `AgentService.spec.account` | Optional (ANR-1100, AD-073): the account the agent's own pods' minutes are for, the person's **opaque id** from the identity provider (the `sub`, trimmed and lower-cased), 1 to 128 bytes of `[A-Za-z0-9._:/-]` (schema `minLength`, `maxLength` and `pattern`); an `@` is never in it, so an e-mail is not an account. It is **not** `spec.owner` (the orchestrator's pseudonym of the person). The Platform API writes it only for a caller that holds `platform:agents.own`; write access to the `AgentService` itself is the trust boundary. Absent: nobody's, a shared agent. **Not in the digest**: changing it restarts nothing. Never quoted in a log, an error or a metric label |
| `AgentService.spec.access.audience` | Optional list of at most 32 strings of 1 to 64 visible ASCII characters (`^[!-~]+$`, **decided by the owner on 2026-10-15**); `*` only alone. By convention a value is `agent.use:<agent-name>`: 10 characters and the name, so a name of at most 54 fits a value (the dashboard makes names of at most 40). Absent or `[]`: administrators only, a meaning that is the consumer's (AD-028): the CRD checks the shape and nothing else. **It reaches no pod**: a test holds the resolved agent and its digest equal with and without it. It goes to the registry item as `audience` (slice D3, [`aap-registry`](../registry/README.md): each value once, in byte order, and nothing for none or `[]`) and nowhere else; nothing enforces it before slice D8 |
| `AgentConfig.spec.model.endpointRef` | `{ name }`, exclusive with `baseUrl` and `apiKeySecretRef` |
| `AgentConfig.spec.tools.mcpServers.<n>.providerRef` | `{ name }`, exclusive with `url` and `headers` |
| `AgentConfig.spec.environment.image` | Now optional: absent is the operator's default coder image (AD-029) |
| `ModelEndpoint.spec` | `title`, `baseUrl` (`value` or `secretRef`, the type of `model.baseUrl`), `apiKeySecretRef`, `models` (informative) |
| `ToolProvider.spec` | `title`, `mcp: { url, headers, tools, optional }`: the shape of an inline `mcpServers` entry (`headers` is the same `{ prefix?, secretRef }` map), plus the allow-list `tools` (empty: every tool) |

### Bounds

Only the new kinds and the new fields carry a bound; the inline fields keep the schema they had (a test holds that), so an
object stored before D1 stays as valid as it was. The one exception is the map of servers.

| Where | Bound | Why this value |
|---|---|---|
| `access.audience` | at most 32 values, each 1 to 64 characters | §60a (AD-028); an API server prices the rules that walk the list by these |
| `tools.mcpServers` | at most 32 servers | an existing field: **D1 bounded it**, because the CEL rules of one server run once per entry and kube-apiserver v1.35.8 refused the CRD with the map unbounded (*verified 2026-10-15*). **Confirmed by the owner on 2026-10-15:** an agent has at most 32 extra MCP servers, on existing configs too |
| `ModelEndpoint.spec.title`, `ToolProvider.spec.title` | 1 to 128 characters | none inline to match (`registry.title` has no bound); a title is a line of a list |
| `ModelEndpoint.spec.models` | at most 32 aliases | §60a: the aliases (at most 32) |
| `ToolProvider.spec.mcp.url` | 1 to 2048 characters | none inline to match; the usual practical limit of a URL |
| `ToolProvider.spec.mcp.headers` | at most 32 headers | the size of the map of servers; none inline |
| `ToolProvider.spec.mcp.tools` | at most 32 names | the same count as the aliases |
| the names and keys of a `SecretKeyRef` and of a `NameRef` | at least 1 character | as everywhere else |

Not bounded, on purpose: the strings inside `models` and `tools`, the header names, and `ModelEndpoint.spec.baseUrl.value`
(the type is the inline `model.baseUrl`'s, which has no bound and may not get one). Nothing walks them with a rule, and a
whole object is limited by the API server's own size limit. Every bound in this table has an invalid example (below).

**This crate only says what is valid.** Resolving a reference into the entry the inline form gives, and the default
image, are `aap-domain`'s (slice D2, built: [its README](../domain/README.md#references-and-the-default-image-slice-d2-ad-029)).

**What the operator does with the referents.** An API server checks nothing of what `ModelEndpoint` and `ToolProvider` hold beyond
the bounds above. The inline form's checks are the reconciler's (`aap-domain::validate`), and D2 applies the same ones to the
referent it resolves, with the field named after the referent. For a provider that is `parse_http_url` on `mcp.url` (an `http`
or `https` URL with no user name, password or `${…}`: a secret in a URL reaches the logs), `is_http_token` on each header name, and
the clash of two headers that want one variable from different Secrets. For an endpoint, `parse_http_url` on `baseUrl.value` and
the checks of the two `SecretKeyRef`s. This is why `ToolProvider` has no printer column for its URL: a URL with a password in it would
be printed by `kubectl get` before any check had looked at it.

## K1: the CRDs read what adam-rs's former operator (removed, its ADR 0046) accepted

Slice K1 (2026-11-14) added what adam-rs's former operator (removed, its ADR 0046) accepted and this one did not, with its serde names and bounds:
`model.extraBody` (a free-form object), `model.echoReasoning` (`reasoning_content` | `reasoning`, `EchoReasoning`), `model.contextWindow`
(1 to `MAX_CONTEXT_WINDOW`, 2^53 - 1), `coder.maxAccessTier` (`plan` | `edits` | `auto` | `bypass`, `AccessTierCap`),
`environment.cache.existingClaim` (`Cache`), and on `A2aInterface` the default `enabled: true` of a written `a2a` and the rule above.
They are optional, so an object that does not set them is what it was. **Nothing here validates them**: `aap-domain` refuses an `extraBody`
that sets a member the runtime owns and a bad claim name. `tests/superset.rs` (`crd_reads_everything_adam_rs_accepts_except_the_listed_differences`) holds every property path of adam-rs's two kinds in ours and, for each, our schema never stricter (type, minimum, maximum, minLength, maxLength, minItems, maxItems, maxProperties, required, enum, default), with the differences listed in the test and §59a *K1*, against its CRD file vendored in `tests/vendored/` (`UPSTREAM` names the revision, `4bc6742`, the last one that carried the file, which a test holds); to move it, re-vendor the file
and read the failures.

`model.wire` is `responses` or `chat` (`ModelWire`, AD-083). It is a closed enum, so the schema refuses `anthropic`. The operator writes it into adam's `adam.yaml` and never into a variable.

`model.auth` is `key` (the default) or `injector` (`ModelAuth`, AD-084). An injector agent holds no key: the CRD refuses an `apiKeySecretRef` beside it, and `ModelEndpoint.apiKeySecretRef` is optional so a keyless endpoint can serve it.

## CEL rules (`x-kubernetes-validations`)

Every rule §59a lists for the CRD is a CEL rule on the schema, so an API server refuses the
object. Each has an invalid example in [`examples/invalid`](../../examples/invalid), whose
`# expect:` line is the message the API server must answer with.

| Rule | Where |
|---|---|
| `interfaces.responses.enabled` and `interfaces.mcp.enabled` are `false` | on the field |
| exactly one of `store.postgres.secretRef` and `store.postgres.cnpg` | `PostgresStore` |
| exactly one of `github.app` and `github.token` | `Github` |
| exactly one of `app.installationId` and `app.owners` | `GithubApp` |
| exactly one of `agent.folder.files` and `agent.folder.configMapRef` | `Folder` |
| exactly one of `agent.folder` and `agent.embedded` | `AgentSource` |
| `binary: adam-coder` needs `embedded` and the `coder` block | `Adam` |
| `binary: adam-agent` needs `folder` and no `coder` block | `Adam` |
| `scaling.front` only with `topology: split` | `Scaling` |
| exactly one of `baseUrl.value` and `baseUrl.secretRef` | `BaseUrl`, used by `model.baseUrl` and `ModelEndpoint.spec.baseUrl` (**added**: same shape, not in the list of §59a; its message lost the `model.` so it is true in both places) |
| `endpointRef` is exclusive with `baseUrl` and `apiKeySecretRef` | `Model` (D1) |
| `endpointRef`, or both `baseUrl` and `apiKeySecretRef` | `Model` (D1; **replaces** the schema's `required` on the two fields, which an `endpointRef` makes optional) |
| `providerRef` is exclusive with `url` and `headers` | `McpServer` (D1) |
| `url`, or `providerRef` | `McpServer` (D1; **replaces** the schema's `required` on `url`) |
| an enabled `interfaces.a2a` (`enabled` absent is false, as before K1: adam-rs reads it as true) names `bearerTokensSecretRef` | `A2aInterface` (K1: adam-rs's rule; the example `a2a-no-token`) |
| `*` only alone in `access.audience` | `Access.audience` (D1) |
| an `access.audience` value is visible ASCII (`^[!-~]+$`; **decided by the owner on 2026-10-15**) | `Access.audience` (D1) |
| a `release.channels` name is at most 32 of `[a-z0-9-]`, starting and ending with a letter or a digit | `Release` (R1, AD-059) |
| `release.defaultChannel` is one of `release.channels` | `Release` (R1, AD-059) |

The audience's other bounds, 32 values and 1 to 64 characters each, are **schema bounds**, not CEL rules, and an API
server needs them: it prices a rule that walks a list by `maxItems` and `maxLength`. For the same reason `tools.mcpServers`
has `maxProperties: 32`, a bound D1 added (an unbounded map of servers made the CRD too costly for kube-apiserver
v1.35.8, *verified 2026-10-15*). Every bound of the fields D1 added has an invalid example too, 21 in all (the table above,
and the empty names and keys of the references): `tests/examples.rs` lists them (`BOUND_EXAMPLES`), fails when a bound has
none, and proves each example states the message of its bound by taking the keyword out of the schema.

**A `null` for an optional field is pruned before any rule runs** (*verified 2026-11-28* on kind, Kubernetes v1.37.0:
`spec.release: null`, `access.audience: null` and `scaling.idleTimeout: null` are accepted, and the stored spec has none
of the three, while a present invalid value — `idleTimeout: bogus`, `release.defaultChannel: nope` — is still refused with
its rule's message). So **a rule needs no null guard, and must not get one**: `self == null || …` compiles on an object
type but the API server refuses the CRD for a string or a list (`found no matching overload for '_==_' applied to
'(string, null)'`). The `kube-cel` validator `tests/examples.rs` uses evaluates a *raw* document and does not model the
pruning, so it answers `No such overload` for a null a real server never shows a rule: a raw-document test is not how to
judge a rule's null safety. The `kind` job's *An explicit null for an optional field is pruned, not refused* step is the
measurement, kept so the next reader does not "fix" a defect that does not exist.

The release channels have the same pair of bounds: `release.channels` is `maxProperties: 8` (a map of pointers, walked
by the rule above) and `release.defaultChannel` is `maxLength: 32`. Both are rows of `BOUND_EXAMPLES`, with their own
`examples/invalid` files.

Nothing §59a lists as a CRD rule was left out, so this crate has no `validate()` function.
What §59a assigns to the reconciler (`aap-domain::validate`, slice S2) is **not** here: the
placement values and their volume rules, the MCP server URL and header rules, `extraEnv` names,
the `githubMcp` port beyond its 1 to 65535 range (the range is also in the schema), a folder over
1 MiB.

### Where D1 reads §60a differently

* "Visible characters" is read as visible ASCII, `!` to `~`: no space, control character or non-ASCII letter. A role name is
  ASCII today (`agent.use:<name>`, `*`). **The owner confirmed this reading on 2026-10-15**, and with it the bound of 32
  extra MCP servers per agent, which also holds for configs stored before D1.
* `ToolProvider.spec.mcp.optional` defaults to `false`, as the inline field does; the dashboard form's "default on" is the
  form's. `tools` has no inline counterpart; **D2 maps it** to the `tools` allow-list that adam-rs reads in the MCP file
  (*verified 2026-10-15* at adam-rs `0391809`, in [`aap-domain`'s README](../domain/README.md#references-and-the-default-image-slice-d2-ad-029)),
  and refuses an entry adam cannot name.
* Beside a `providerRef`, the server's own `optional` is not forbidden (it has a default, so a rule could not tell it from
  absent); **D2 decides that the server is optional when either the agent's entry or the provider says so**
  (`agent.optional || provider.optional`). *A decision for the owner to confirm.*

## Permissions (slice D4)

[§60a](../../docs/architecture/10-control-plane-and-crds.md#the-platform-api-ad-025-ad-027) says that the permission of each route is
"a compile-time constant of `aap-api`, so no configuration lists roles". `aap_api::permission` holds them. A permission is a
Keycloak client role of the client `another-agentic`; the roles claim of a token holds the permissions a person has, composites
expanded (AD-032). **The Platform API checks one of these strings and never a role name.**

| Constant | Value | Guards |
|---|---|---|
| `AGENTS_READ` | `platform:agents.read` | every `GET` of `/v1/info`, `/v1/agents`, `/v1/models`, `/v1/tool-servers`, and `GET /v1/agents/{name}/yaml`; draws `/admin` |
| `AGENTS_WRITE` | `platform:agents.write` | `PUT` and `DELETE` of `/v1/agents/{name}` (suspend and the audience included) |
| `AGENTS_OWN` | `platform:agents.own` | `PUT` and `DELETE` under `/v1/owners/{owner}/agents`: only agents whose `spec.owner` is the owner in the path (the orchestrator's; never a person's role) |
| `AGENTS_READ_OWNER` | `platform:agents.read.owner` | the two `GET`s under `/v1/owners/{owner}/agents`, and no write (AD-072: the staff service's; the orchestrator holds it beside `AGENTS_OWN`; never a person's role) |
| `MODELS_WRITE` | `platform:models.write` | `PUT` and `DELETE` of `/v1/models/{name}` |
| `TOOLPROVIDERS_WRITE` | `platform:toolproviders.write` | `PUT` and `DELETE` of `/v1/tool-servers/{name}` |
| `SECRETS_PICK` | `platform:secrets.pick` | `GET /v1/secret-keys`, and any write whose body names a secret key, beside the write's own permission |

`agent.use:<agent-name>` is **not** one of them: it is what an agent's `audience` lists (AD-028), the orchestrator reads it,
and the dashboard only writes it (`permission::use_permission`). `GET /v1/me` is the values of the claim that start with
`PREFIX`.

The table of routes to permissions is the router's (`ROUTES` in [`aap-platform-api`](../platform-api/src/routes.rs), slice D7a), where `tests/matrix.rs` holds it; this crate holds the names,
and `tests/permission.rs` holds them equal to the sets §60a prints. The names are *proposed, not final* (§93).

## Tests

`cargo test -p aap-api`:

- `tests/permission.rs`: the constants are the permissions of §60a's two tables, each starts with `platform:` and appears once.

- `tests/crds.rs`: the identity of the four CRDs, every rule above is in the generated schema, the
  schema has no rule the tests do not know, the schema bounds the rules need, the optional fields, the shapes the
  dashboard's kinds share with the inline forms, and no string field is named like a secret.
- `tests/superset.rs`: `crd_reads_everything_adam_rs_accepts_except_the_listed_differences`, `the_vendored_crd_is_at_the_revision_of_the_parity_goldens`, `extra_body_schema_is_an_object` (above).
- `tests/examples.rs`: the examples round-trip through the types and **lose nothing** (a misspelt
  field would be dropped silently by serde); the valid ones pass every CEL rule; each invalid one
  is refused with the message it states; every rule has an invalid example; every bound of D1's fields has one,
  and without its keyword the example's message is gone; the dashboard example
  (`examples/coder-me.yaml`) names the objects it references; the audience's accepted and refused shapes.

The CEL rules are evaluated with `kube-cel` (the `cel` feature of `kube`, a dev-dependency), a
client-side implementation. **It is a proxy for an API server, not one**, and it does not check
the OpenAPI schema (types, `required`, `enum`); the examples test adds the four bounds the examples use
(`maxItems`, `maxProperties`, `maxLength`, `minLength`) worded as kube-apiserver words them, with lengths counted in
characters. The `kind` job of
[`.github/workflows/operator.yml`](../../.github/workflows/operator.yml) applies the CRDs, the
examples and the invalid examples to a real API server.

**Run against a real API server by hand on 2026-10-15** (kube-apiserver v1.35.8 and etcd 3.6.4, a bare
control plane, the objects created with the field validation the `kind` job's `kubectl apply` uses; the steps of the
`kind` job themselves, with `kubectl` v1.35.8): the four CRDs are admitted over the previous ones, with `coder` and `chat`
of the previous commit stored under them (the CEL rules compile and fit the cost budget with the bounds above), those four
objects are updated and are valid as new objects, every valid example is accepted and every one of the 48 files of
`examples/invalid` is refused for the reason its `# expect:` line states. The `kind` job itself has not run.

The golden of the generated YAML is [`deploy/crds/agents.vymalo.com.yaml`](../../deploy/crds/agents.vymalo.com.yaml),
tested by `aap-operator`.

## Versions

`kube` 4.0.0 (`derive`; the lock pins it, `cargo update` would take 4.2.0), `k8s-openapi` 0.28.0
(`v1_32`, `schemars`), `schemars` 1.2.2. Resource requirements, the label selectors of `allowFrom`
and `Quantity` are `k8s-openapi` types, so the schema embeds their upstream descriptions.
