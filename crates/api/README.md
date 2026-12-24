# aap-api

The CRD types of the v0 operator, and nothing else: `AgentService` and `AgentConfig`, group
`agents.vymalo.com`, version `v1alpha1`, namespaced. The specification is
[§59a](../../docs/architecture/README.md)
("The v0 CRDs", "Validation"); this crate follows it field for field, in camelCase.

For the admin dashboard it also has the two kinds of
[§60a](../../docs/architecture/README.md), slice D1: `ModelEndpoint`
and `ToolProvider` (a v0 subset: one remote MCP server), the fields that reference them, `access.audience`, and an
optional `environment.image`. All additive to `v1alpha1`: an object written before D1 is valid and means what it meant,
with one exception: `tools.mcpServers` now holds at most 32 servers (see *Bounds*; **confirmed by the owner on 2026-10-15**, existing
configs included), so an `AgentConfig` stored with more would be refused on its next change.

No client, no controller, no I/O: the crate derives the types with `kube` (`CustomResource`,
`KubeSchema`), `schemars` and `serde`, and returns the definitions.

```rust
let crds: Vec<CustomResourceDefinition> = aap_api::crds(); // AgentConfig, AgentService, ModelEndpoint, ToolProvider, AgentRoute, ToolUniverse, AccessPolicy, SecurityProfile, AgentEnvironment
```

`operator crdgen` ([`bin/operator`](../../bin/operator/README.md)) prints them as YAML into
[`deploy/crds/agents.vymalo.com.yaml`](../../deploy/crds/agents.vymalo.com.yaml).

## Public API

| Item | What |
|---|---|
| `AgentService`, `AgentServiceSpec`, `AgentServiceStatus` | The service: `configRef`, `interfaces`, `scaling`, `suspend`, `store`, `access`, `registry`, `deletionPolicy`, `release` (R1), and the status the controller writes |
| `AgentConfig`, `AgentConfigSpec`, `AgentConfigStatus` | The config: `harness` (`adam-rs`, or `a2a` since K11a), `model` (optional; required of `adam-rs`), `tools`, `environment`, `security`, `extraEnv`, `secretEnv` (variables whose value is a Secret key, rendered as `secretKeyRef`) |
| `ModelEndpoint`, `ModelEndpointSpec` | An OpenAI-compatible endpoint set once (`title`, `baseUrl`, `apiKeySecretRef`, `models`), named by `AgentConfig.spec.model.endpointRef`. Its status is a `SharedStatus` (K2) |
| `ToolProvider`, `ToolProviderSpec`, `ProviderMcp` | One remote MCP server set once (`title`, `type`, `visibility`, `mcp: { url, transport, headers, tools, optional, when, files, requireApproval }`; closed enums `ProviderType`, `ProviderTransport`, `ProviderVisibility`: `mcp`, `streamable-http` and `externalMcp: false` only), named by `AgentConfig.spec.tools.mcpServers.<n>.providerRef`. Its status is a `SharedStatus` (K2) |
| `AgentRoute`, `AgentRouteSpec` | AD-090: hostnames for one agent (`agentRef`, `providerRef`, `visibility.public`). Status: `Accepted`, `Programmed` |
| `ToolUniverse`, `ToolUniverseSpec`, `UniverseMcpServer` | AD-089: a named tool set with `extends` and a per-server `include`. No `AgentConfig` field names it yet |
| `AccessPolicy`, `AccessPolicySpec` | An audience set once (AD-091): `title` and `audience`, with the bounds of `access.audience`. It grants nothing. [`examples/access-policy.yaml`](../../examples/access-policy.yaml) |
| `SecurityProfile`, `SecurityProfileSpec` | Pod security set once (AD-089): the four numbers, fixed hardening at its safe value only, `images.requireDigest`. [Example](../../examples/security-profile.yaml) |
| `SharedStatus`, `MAX_USED_BY` | K2: the status of the shared kinds, written by the operator and never by a person: `observedGeneration`; `usedBy` (the namespace's `AgentService`s that run a config naming it, sorted, **at most `MAX_USED_BY` = 64**, an operator bound, not the schema's; it counts a service being deleted and not one whose config is missing, so it may differ for a moment from the Platform API's own `usedBy`); `usedByMore` (how many are not listed; absent at zero); and the conditions `Accepted` (`Valid` / `Invalid`), `InUse` (`Referenced` / `Unreferenced`) and `AgentsReady` (`AllReady` / `SomeNotReady` / `NoAgents`, status `Unknown`). **It never holds a secret, a header value, a URL's credentials or a token** (§60a). **K3b:** a probed `ToolProvider` also has `probe` (the tool names listed, sorted, each once, at most `MAX_PROBED_TOOLS` = 64, `probe.toolsMore` for the rest, `probe.incomplete` when the server still named a cursor after five pages) and the `Reachable` condition (`Probed`, `NeedsHeader`, `Invalid`, `Unreachable`, `NotMcp` or `Timeout`; `Unknown` when the server names a header, `False` when it does not answer or is not MCP). Both are absent when probing is off, and hold no tool description, schema or URL |
| `McpWhen { keywords }` | `when` of an `mcpServers` entry or a provider's `mcp` (adam-rs ADR 0066): its tools load on demand, offered to a run whose task holds a keyword (1 to 16, each 1 to 64 characters). With a `providerRef` the agent's own `when` wins. `files: true` on either shares the files its tools return. `requireApproval` names the tools that wait for the person's yes; the two lists add up, and `aap-domain` writes them to `APPROVAL_TOOLS`. `aap-domain` holds the group-name rule of the server's name and the keywords' characters |
| `ReferencesFile { configMapKeyRef, secretKeyRef }`, `ConfigMapKeyRef` | `coder.references` (#76): the key of a ConfigMap or a Secret that holds the repositories the coder reads, never writes (`ADAM_REFERENCES_FILE` of adam-rs). Exactly one of the two (CEL). The operator mounts the key read-only at `/etc/adam/references/<key>` in worker pods and reads neither object, so editing it is a restart, not a rollout. `aap-domain` holds the key to a file name |
| `SecretKeyRef { name, key }` | **A secret is never a value (AD-024)**: a field that needs one names a Secret and a key. A test fails if a string field is named like a secret |
| `condition_type`, `reason` | The condition types and reasons of §59a, "Status" (and K2's, §60a), as constants, so the controller and its tests share one spelling |
| `crds()` | The nine `CustomResourceDefinition`s, in a fixed order: `AgentConfig`, `AgentService`, `ModelEndpoint`, `ToolProvider`, `AgentRoute`, `ToolUniverse`, `AccessPolicy`, `SecurityProfile`, `AgentEnvironment` |
| `GROUP`, `VERSION` | `agents.vymalo.com`, `v1alpha1` |
| `permission::{AGENTS_READ, AGENTS_WRITE, MODELS_WRITE, TOOLPROVIDERS_WRITE, SECRETS_PICK, ALL, PREFIX}` | The permissions of the Platform API as compile-time constants (slice D4, AD-032): what a route asks of the roles claim of a token. See *Permissions* below |

Optional settings of the coder profile are `Option`s. A field left out is not set, so the binary's own
default applies (the operator does not copy adam's defaults). The defaults the schema does apply
are the platform's own: `scaling` (`combined`, 1 worker), `suspend: false`, `deletionPolicy:
Retain`, `interfaces` (nothing exposed), `githubMcp` (`sidecar: true`, `port: 8082`).

## Run pods (D15a)

| Field | Shape |
|---|---|
| `AgentConfig.spec.harness.adam.coder.runPods` | Optional `{ sizeClass }` (`RunPods`). **Absent: no run pods**, and the object serialises as before. `sizeClass` is a non-empty text, `standard` (`aap_api::STANDARD_CLASS`) when `runPods: {}` is written: a class of the chart's `runPodClasses`. `aap-domain` checks that it exists and holds the rest (work volume, variables) |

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

`model`, `environment.image`, `environment.cache`, `environment.volumes`, `environment.audienceTokens`, `tools`, `extraEnv` and
`scaling.topology: split` are refused for an `a2a` harness by `aap-domain`. An image that serves A2A itself brings its own model, cache,
volumes, tools and variables, gets no audience token, and is one server. [`examples/a2a.yaml`](../../examples/a2a.yaml). The dashboard's forms are the adam-rs harness's: an `a2a` config is YAML only
(`aap-forms` says why).

## Release channels (R1, AD-059)

| Field | Shape |
|---|---|
| `AgentService.spec.release` | Optional `{ defaultChannel, channels }` (`aap_api::Release`). **Absent: one revision, replaced in place**, the workload keeps the name `<service>`, and the object serialises as it did. It is in no form: YAML only. |
| `release.channels` | Channel name to `{ configRef }` or `{ revisionRef }` (`ChannelTarget`), at most 8, exactly one. A channel is a **pointer**: `configRef` names an `AgentConfig`, `revisionRef` an `AgentRevision` (AD-088). |
| `release.defaultChannel` | The channel a request that names none gets. One of `channels`, at most 32 characters. |
| `status.revisions[]` | `name` (`<service>-r<n>`, `n` counting the service's digests), `digest` (`sha256:<hex>`, as `status.config.digest`), `phase` (`Current`, `Draining`, `Retired`), `readyReplicas`, and `epochs` and `openRuns`, **deprecated and no longer written** (R4b: per-revision activity is a record, AD-016). They stay for one release |
| `status.channels` | Channel name to revision name (`<service>-r<n>`), written by the controller with `status.revisions` (R5b). Every value names a `status.revisions` entry. Absent: no `spec.release`, or not resolved yet |

**The operator applies one workload per live revision (R3b).** The drain controller alone deletes one (R4b). R4a and R5b write `status.revisions` and `status.channels` on a pass whose release resolved; a blocked pass **carries them over**. A service without `spec.release` is unchanged; the parity goldens do not move ([`examples/release.yaml`](../../examples/release.yaml), §10a).

## K1: the CRDs read what adam-rs's former operator (removed, its ADR 0046) accepted

Slice K1 (2026-11-14) added what adam-rs's former operator (removed, its ADR 0046) accepted and this one did not, with its serde names and bounds:
`model.extraBody` (a free-form object), `model.echoReasoning` (`reasoning_content` | `reasoning`, `EchoReasoning`), `model.contextWindow`
(1 to `MAX_CONTEXT_WINDOW`, 2^53 - 1), `coder.maxAccessTier` (`plan` | `edits` | `auto` | `bypass`, `AccessTierCap`),
`environment.cache.existingClaim` (`Cache`), and on `A2aInterface` the default `enabled: true` of a written `a2a` and the rule above.
They are optional, so an object that does not set them is what it was. **Nothing here validates them**: `aap-domain` refuses an `extraBody`
that sets a member the runtime owns and a bad claim name. `tests/superset.rs` (`crd_reads_everything_adam_rs_accepts_except_the_listed_differences`) holds every property path of adam-rs's two kinds in ours and, for each, our schema never stricter (type, minimum, maximum, minLength, maxLength, minItems, maxItems, maxProperties, required, enum, default), with the differences listed in the test and §59a *K1*, against its CRD file vendored in `tests/vendored/` (`UPSTREAM` names the revision, `4bc6742`, the last one that carried the file, which a test holds); to move it, re-vendor the file
and read the failures.

`model.wire` is `responses` or `chat` (`ModelWire`, AD-083). It is a closed enum, so the schema refuses `anthropic`. The operator writes it into adam's `adam.yaml` and never into a variable.

`model.auth` is `key` (the default) or `injector` (`ModelAuth`, AD-084). An injector agent holds no key: the CRD refuses an `apiKeySecretRef` beside it, and `ModelEndpoint.apiKeySecretRef` is optional so a keyless endpoint can serve it. `device` (#72) is the third mode: no key, and the agent signs in to an OAuth 2.0 issuer with the device grant. It needs `model.oauth` `{ issuer, clientId, scope? }` and refuses it with any other mode (CEL). **There is no secret in it**: the client is public, and the code a person types is a `WARN` log line. The operator writes `model.auth` and `model.oauth` into `adam.yaml`, never variables, and `extraEnv` may not name `MODEL_OAUTH_*`.

Other worker settings have typed fields too (#72). The bounds are adam's: a value outside them is exit 78 there. *Verified 2026-12-05* against adam-rs `main`, `docs/reference/environment/01-…` and `02-…`.

| Field | Variable | Bounds |
|---|---|---|
| `harness.adam.maxParallelToolCalls` | `MAX_PARALLEL_TOOL_CALLS` | 1 to 32 |
| `harness.adam.sessions.maxOpen` | `SESSION_MAX_OPEN` | 1 to 100 |
| `harness.adam.sessions.maxWorking` | `SESSION_MAX_WORKING` | 1 to 32, at most `maxOpen` (16 when unset) |
| `harness.adam.sessions.maxRounds` | `SESSION_MAX_ROUNDS` | 2 to 200 |
| `harness.adam.sessions.idleDays` | `SESSION_IDLE_DAYS` | 1 to 365 |
| `model.promptCacheKey` | `MODEL_PROMPT_CACHE_KEY` | `off` or `conversation` |
| `model.inputModalities` | `MODEL_INPUT_MODALITIES` | `text`, or `text` and `image`; written as `text` or `text,image` |
| `harness.adam.coder.languageServers` | `LANGUAGE_SERVERS` | a boolean, written `on` or `off`; the coder only |

`MAX_PARALLEL_TOOL_CALLS` and `SESSION_*` go to every role of an agent; the others go to the workers. Each is a variable the operator sets, so `extraEnv` may not name it.

## Access tier of a folder agent, the uploads limit and model profiles (adam-rs#274, ADR 0063)

| Field | Variable | Bounds |
|---|---|---|
| `harness.adam.maxAccessTier` | `MAX_ACCESS_TIER` | `plan`, `edits`, `auto`, `bypass`; agent folders only (the coder has `coder.maxAccessTier`); every role; never above the operator's ceiling |
| `harness.adam.uploadsInlineMaxBytes` | `UPLOADS_INLINE_MAX_BYTES` | 1 to 268435456; both binaries, every role |

*Verified 2026-12-05.* At the pin `b5d1c7e`, `adam-agent` reads the uploads variable and ignores `MAX_ACCESS_TIER`. Adam-rs#274 (pull request 819) adds it. Until the image has it, the tier of a folder agent is not enforced.

`ModelEndpoint.spec.reasoning.<alias>` is the model's profile: `efforts`, `wire` (`reasoning_effort`, `reasoning_object`, `thinking_budget`) and, for `thinking_budget`, `budgets` (at least 1 token per level but `none`). With a `wire`, the operator writes adam's `{"profiles": {"<model>": {...}}}` file with the agent's `model.reasoningEffort`. It mounts the file at `/etc/adam/model-profiles.json` in worker pods and sets `MODEL_ALIASES_FILE`. Adam's rules apply, and the agent's level needs a wire on the endpoint.

## Push notifications and the signed card (#75, adam-rs ADR 0030)

`AgentService.spec.interfaces.a2a` has two optional blocks. Both need `enabled: true` (CEL), and neither goes to an image that serves A2A itself.

| Field | Variable | Bounds |
|---|---|---|
| `push.allowedUrls` | `A2A_PUSH_ALLOWED_URLS` | 1 to 32 URL prefixes or hosts, no comma or space, no plain http. **Present is on** |
| `push.giveUpAfterSecs` | `A2A_PUSH_GIVE_UP_AFTER_SECS` | 1 to 604800 |
| `push.requestTimeoutSecs` | `A2A_PUSH_REQUEST_TIMEOUT_SECS` | 1 to 120 |
| `cardSigning.privateKeySecretRef` | `A2A_CARD_SIGNING_KEY_FILE` | a Secret key (PKCS#8 PEM, ECDSA P-256 or Ed25519), mounted read-only at `/var/run/secrets/card-signing/private-key.pem` |
| `cardSigning.keyId` | `A2A_CARD_SIGNING_KEY_ID` | 1 to 512 characters, no space |
| `cardSigning.jku` | `A2A_CARD_SIGNING_JKU` | an `https` URL, at most 512 characters |

The key is a Secret key, mounted as a file. It is never a value or a variable. adam reads it at startup, so a rotated key needs a rollout. The operator sets these on the processes that serve A2A (the combined one, or the front of `split`), never on a `split` worker.

There is no field for `A2A_PUSH_ALLOW_PRIVATE` (webhooks on loopback and private addresses). adam says "development only; never on a cluster", and `extraEnv` may not set it either.

## Versions

`kube` 4.0.0 (`derive`; the lock pins it, `cargo update` would take 4.2.0), `k8s-openapi` 0.28.0
(`v1_32`, `schemars`), `schemars` 1.2.2. Resource requirements, the label selectors of `allowFrom`
and `Quantity` are `k8s-openapi` types, so the schema embeds their upstream descriptions.

## Kept in the context repository

These sections of this page moved on 2026-12-03 to the private context repository, with the long form of the
architecture:

- The dashboard's fields (D1)
- CEL rules (`x-kubernetes-validations`)
- Permissions (slice D4)
- Tests
