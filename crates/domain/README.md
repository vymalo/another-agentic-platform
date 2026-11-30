# aap-domain

The pure core of the v0 operator ([§59a](../../docs/architecture/10-control-plane-and-crds.md#59a-operator-v0-adam-rs-agents)):

* **`validate(&AgentService, &AgentConfig, &Externals) -> Result<(), Vec<ConfigIssue>>`** (and `validate_config(&AgentConfig)`, the config's rules alone): the rules §59a leaves to
  the reconciler (the ones `aap-api` could not put in CEL, and the cross-object ones), and the same rules applied to the
  `ModelEndpoint` and the `ToolProvider`s the config names.
* **`resolve(&AgentService, &AgentConfig, &Externals, OwnerHandle) -> Result<ResolvedAgent, Vec<ConfigIssue>>`**: the
  `RuntimeSpec` of the agent, the `StoreSpec` of its ledger and the sha256 **digest** the pods are
  stamped with. The referenced objects and the operator's default image come in `Externals` and are read into the
  config before anything else (slice D2 of the admin dashboard, AD-029, [§60a](../../docs/architecture/10-control-plane-and-crds.md#what-the-custom-resources-gain)).
* **The env contract** of `adam-coder` and `adam-agent`: every variable name, default and rule of
  §59a's table is in this crate and only here ([`src/contract.rs`](src/contract.rs),
  [`src/resolve.rs`](src/resolve.rs)).

It is **pure**: no async, no I/O, no Kubernetes client, no clock, no randomness, no environment
variable, and nothing is fetched: a composition root reads the objects a config names (it finds the names with
`references`) and hands them in. The inputs are `aap-api`'s objects; the outputs are `aap-ports`' neutral types; no
`k8s-openapi` type is in a public signature (the crate names a few internally, in
[`src/convert.rs`](src/convert.rs), to read the selectors and quantities `aap-api` embeds). The same input always gives the
same output, the digest included.

```mermaid
flowchart LR
    S[AgentService] --> M
    C[AgentConfig] --> M[read the references]
    E["Externals: ModelEndpoint,<br/>ToolProvider, default image"] --> M
    M --> V{validate}
    V -->|issues| X[ConfigInvalid]
    V -->|ok| R[resolve]
    O[OwnerHandle] --> R
    R --> RS[RuntimeSpec + digest]
    R --> SS[StoreSpec]
```

Dependency direction, as §59a's table has it: `aap-domain` depends on `aap-api` (inputs) and `aap-ports`
(outputs); `aap-ports` depends on neither.

## Public API

| Item | What |
|---|---|
| `validate(service, config, externals)` | every issue found, in a fixed order (the service's, then the references' and the image's, then the config's), or `Ok(())` |
| `name_issue(field, name)` | the issue for a name that is not an object's (a DNS-1123 subdomain), or `None`; the controller uses it for the service's `configRef.name` before it reads the config |
| `validate_endpoint(&ModelEndpoint)`, `validate_provider(&ToolProvider)` | K2 (§60a): a shared object judged **on its own**, by the same code the inline model and MCP server meet inside a config (the address, the headers, the Secret references, the allow-list of tools; a provider's header key must also be a variable name the operator does not set), each issue naming its field (`ToolProvider websearch spec.mcp.tools[1]`), URLs shown without credentials. What needs the config stays with it: a plain `http://` URL to another machine (`tools.allowInsecureHttp`) and a tool's length with the server's name (**here the object's own name stands for the server's**: a provider whose name leaves no room for its tools, `<name>__<tool>` over 64 characters, is not valid; an agent that names it under another key is judged again by `validate`). `a_provider_header_key_the_operator_sets_is_invalid` and `a_tool_is_judged_with_the_name_of_the_provider_as_its_server` hold both. The controller writes the result as the `Accepted` condition; `tests/shared_objects.rs` |
| `validate_config(config)` | the config's own rules alone (added in S5 for the `AgentConfig` controller's `Valid` condition). A reference is only checked to name something. A config that passes can still fail `validate`: against a service, against the objects it references, and for want of an image when the operator has no default |
| `Externals { model_endpoints, tool_providers, default_image, kinds_not_installed }` | what `validate` and `resolve` read besides the two objects: the `ModelEndpoint`s and `ToolProvider`s of the config's namespace by name, the operator's default agent image, and the shared kinds the cluster does not serve (their CRD is not installed: the composition root found out when its read answered a 404 that names no object). `Externals::default()` is empty, which is all an inline config needs; `with_model_endpoint`, `with_tool_provider`, `with_default_image`, `with_kind_not_installed` build one |
| `references(config)` → `References { model_endpoint, tool_providers }` | the names a config asks for, so a composition root knows what to read, and a controller that watches the kinds knows which configs a changed object concerns |
| `ConfigIssue { field, message }` | one reason an object pair cannot be resolved; `field` is `AgentConfig spec.tools.mcpServers[search].url`. The controller joins them into the `ConfigInvalid` condition. (Named apart from `aap_ports::Issue`, which is a runtime's) |
| `resolve(service, config, externals, owner)` | `validate`, then the specs. The owner is the opaque handle the controller got from the object; it is copied into the specs unread and is not part of the digest |
| `ResolvedAgent { id, store_id, runtime, store, digest, public_url }` | what the controller needs to reconcile. `runtime.digest == digest` |
| `spec_digest(&RuntimeSpec)`, `digest_json`, `canonical_json` | the digest and the canonical serialisation it is of, so a provider or a test can recompute it |
| `contract` | the names, paths, ports, probe periods, sidecar command and defaults of adam, as constants (`contract::env::OPERATOR_SET` lists every variable the operator may set; `contract::run_pods` is the contract of run pods, D15a) |
| `RunPodSettings`, `RunPodClass`, `SizeWeight`, `NodeTypeSettings`, `RunImage`, `RunPodQuotaSettings`, `RunPodNetworkSettings`, `EgressProxySettings`, `GitSandboxSettings`, `ContainerResources` (`EgressResources` is the same type by its D15c name); `Externals::with_run_pods` | **Run pods (D15a)**: what the deployment gives, read by the operator from the `runPods` block of its configuration file (was `RUN_PODS_FILE`): the classes, the image, the quota, the network policy, **the egress proxy (D15c: its allow-list, extra hosts, names that bypass it, replicas, ports and resources)**, **the git sandbox (D15d: its resources, the size of its `/tmp`, the number of commands at once)**, **the `RuntimeClass` (K14a: `runtimeClassName`, none by default)**, the node placement, the names of the `PriorityClass` and the Role. `RunPodSettings::validate()` returns every mistake of the file, each naming its key, and the operator refuses to start with one; `RunPodSettings::offering(names)` is the stand-in a client that only knows the class names validates with (the Platform API) |

## What `resolve` makes

One `Workload` per process kind: a `combined` service has one (role `All`, `<svc>`, `scaling.workers`
replicas); a `split` one has the workers (`<svc>`, role `Worker`) and the front (`<svc>-front`, role
`ControlPlane`, `scaling.front.replicas`). The table of §59a, row by row, is
[`tests/examples.rs`](tests/examples.rs); what it is held to is the chart, below.

* **Roles read what they need.** Workers have the model, GitHub, workspace and MCP settings, the
  volumes, the sidecar and the key file; the front has `ROLE`, `PUBLIC_URL`, `A2A_BEARER_TOKENS`,
  `DATABASE_URL`, `extraEnv` and (for `adam-agent`) the folder, and nothing else; a worker does not get
  `PUBLIC_URL` or the tokens (§59a, the chart's `statefulset.yaml` and `front-deployment.yaml`).
* **`adam-coder`** runs the image's entrypoint and has `MCP_ALLOW_STDIO=true`, the coder's variables and
  `GITHUB_MCP_URL`; **`adam-agent`** runs `tini -- adam-agent`, has `ADAM_AGENT_DIR=/etc/adam/agent`, none
  of the coder's variables and no `MCP_ALLOW_STDIO` (the image does not set it, and `adam-agent` must refuse
  local processes unless its deployment opts in).
* **A secret is a reference.** `…secretRef` fields become `EnvValue::Secret`, the GitHub App key a
  `VolumeSource::SecretFile` mounted at `/var/run/secrets/github-app/private-key.pem` (mode `0440`): a key
  is a file and never a variable. An extra MCP server's header is `Authorization: Bearer ${SEARCH_MCP_TOKEN}`
  in a file set, and the variable `SEARCH_MCP_TOKEN` is a reference to the Secret key of that name
  (§59a: "named by the Secret key"). `tests/secrets.rs` puts sentinels in every Secret name and key of both
  examples, walks the specs, and fails if either is anywhere but a reference, a header variable's name or a
  `${…}` of the MCP file.
* **An issue never carries a URL whole.** A URL that is refused is the one most likely to hold a secret (a user
  name and password, a token in the query or the path), and an issue reaches the `ConfigResolved` condition and the
  Events of every service that uses the object. The four fields that take a URL (a model's address, an MCP server's
  URL, `interfaces.a2a.publicUrl`, the coder's `githubApiUrl`, inline or in a referent) show it through `shown_url`:
  the scheme and the host, `***` for a user name and password, `/…` for what follows the host
  (`https://***@gw.example.com/…`). `tests/validate.rs` refuses a URL with a password, a token in the query and in
  the path, in every one of those fields, and fails if the secret is anywhere in an issue. A password with a `/` in
  it is not a valid URL, `parse_http_url` does not see a user name in it and accepts it as a host (not echoed, since
  not refused).
* **Files.** An inline folder is an immutable file set `<svc>-agent-<hash8>` (the first eight hex digits of
  the sha256 of its content) mounted read-only at `/etc/adam/agent`; a `configMapRef` is mounted as it is
  (`ExternalFiles`). The extra MCP servers are the file set `<svc>-mcp` (`mcp.json`, `${VAR}` references
  only) mounted at `/etc/adam/extra-mcp`, with `ADAM_EXTRA_MCP_FILE`.
* **The sidecar** `github-mcp`: `tini -- github-mcp-server http --read-only --toolsets
  context,repos,issues,pull_requests --listen-host 127.0.0.1 --port <port>`, an `exec` startup probe on
  loopback, its own small resources, `GITHUB_HOST` only when `host` is set; on workers only.

### A bring-your-own A2A image (K11a, AD-054)

`harness.type: a2a` is the second harness: an image that serves A2A itself, with an `image`, a `port`, a
`cardPath`, a `healthPath` and a list of `env` entries that are each a plain `value` or a `secretKeyRef`.
`resolve` makes **one workload** (role `All`, `<svc>`, `scaling.workers` replicas) with:

* **no command and no args**: the image's own entrypoint;
* **the variables the config lists and no other** (`EnvValue::Literal` / `EnvValue::Secret`). The operator
  invents none: no `LISTEN_ADDR`, `PUBLIC_URL`, `DATABASE_URL`, model variable or `ADAM_*`;
* **the port** from `port`, which is also the Service's and the `NetworkPolicy`'s;
* **startup and readiness probes** on `port` and `healthPath` (no liveness probe: the image promised only
  that path), with the chart's periods;
* **resources and security** from `environment.resources` and `security`, as an adam agent has them, and
  `environment.terminationGracePeriodSeconds` when set;
* **no volume, no mount, no sidecar, no folder, no cache, no run pods, and no service account**.

The store is provisioned exactly as for any agent (`ResolvedAgent.store`), and the container knows nothing of
it unless its own `env` names a secret. `Network::card_path` is the harness's `cardPath` (absent for adam, so
no adam digest moves); a provider answers the agent card at it, and the registry's `href` is
`http://<svc>.<ns>.svc:<port><cardPath>`. `validate` refuses, naming the field, the adam-only fields an A2A
image cannot use: `environment.image` (the harness names the image), `environment.cache`,
`environment.volumes`, `tools`, `extraEnv`, `model`, and a `split` topology.

## The digest

`sha256:<hex>` over a **canonical serialisation** (object keys sorted, no whitespace; written in this crate,
[`src/digest.rs`](src/digest.rs), so another crate turning on `serde_json`'s `preserve_order` cannot move
it) of the `RuntimeSpec` with what is only *applied* set aside: the owner, the deletion policy, `suspend`,
each workload's `replicas` and `min_available`, and who may reach the port. A bigger `scaling.workers`, a
suspend, a different `allowFrom` or a new owner must not roll running pods; a changed image, variable, file,
volume, probe or sidecar must, because adam reads its files and variables at startup only.

* `tests/digest.rs` pins the digest of `examples/coder.yaml` (**an operator upgrade that changes it rolls every
  coder: change it on purpose, and say so in the commit**), checks that what is applied does not move it and
  what a pod runs does (each in its own case, each to a digest no other change gave), that input key order is
  not the input, and runs five `proptest` properties: the same input, the same digest; the order of
  `extraEnv` is irrelevant; scale and owner never move it; a different variable, and a different folder, always do.
* **Limit:** a folder given as `configMapRef` is tracked by the ConfigMap's *name*: the operator is pure and has
  no right to read it, so editing that ConfigMap in place is not a rollout (rename it, or use `files`).

## Validation

Issues are all reported, not the first. Besides the rules of the chart's `_validate.tpl` that §59a lists
(placement values, the work volume per placement, more than one worker needs a placement, `githubMcp.port`,
MCP URL, header and prefix, plain `http` to another machine needs `allowInsecureHttp`, `extraEnv` names), it
checks what the reconciler needs and the schema cannot say:

* `configRef` names the config given, in the same namespace; the service has a name that is a DNS label of at
  most 52 characters (`<name>-front`, `<name>-agent-<hash>`, `<name>-db-app` and the StatefulSet's revision
  label derive from it; the 52 is *unverified* here, from Kubernetes issue 64023) and a namespace.
* **A2A:** `interfaces.a2a.enabled` must be true and `bearerTokensSecretRef` set. adam serves A2A in every
  role that serves anything and exits 78 without a token (no token, no server), so a service with A2A off
  would crash-loop; v0 has no other surface. This makes the `Listed: A2ADisabled` reason unreachable in v0
  (see *Deviations*).
* A header's Secret key must be a variable name, not one the operator sets, and not shared with a different
  Secret; `extraEnv` names must be variable names the operator does not set; an MCP server's name is the one
  adam-rs takes (`is_adam_server_name`): letters, digits, `_` and `-`, at most 64 characters, no `__` and not ending
  in `_` (the model sees `<name>__<tool>`; adam-rs `server_name_ok`, `crates/adam-agent-fs/src/load/mcp.rs`,
  *verified 2026-10-15* with `git show` at `0391809`, identical at `9a1fd4e`, **not run**). The loader applies it to
  every server of the extra file, and refuses a file with a server that fails it at every start, so a name such as
  `a__b` would have made the pod restart for ever.
* Quantities (volumes, resources, a cluster) parse; mount paths are absolute, not nested in one another or in a
  path the operator mounts; volume names are DNS labels, unique, not the operator's; `scope: agent` only.
* Folder `files` paths are relative with no `..`, the folder is at most 1 MiB, and holds an
  `instructions.md` (`agent/instructions.md` and `agents/<name>/instructions.md` are also found by adam:
  *verified 2026-10-05*, adam-rs `docs/authoring.md` at `0391809`, "Discovery rules").
* `allowFrom` peers set at least one field, an `ipBlock` is not combined with a selector, operators and
  values agree.
* GitHub: `installationId` positive, owners clean (`*` is refused beside other names, as adam does),
  URLs `http(s)` with no user information.
* The **shape rules of the CRD's CEL** (one of two, a block that goes with a binary, the surfaces v0 does not
  serve, `front` only with `split`) are checked again, because `resolve` relies on them and an object that never
  met an API server's CEL (a test, a CRD installed without the rules) must not be resolved into something
  half-made. `tests/validate.rs` runs every file of `examples/invalid` through `validate`, except the ones it is not
  asked about, which it names: the audience's (it reaches no pod), and what is a bound of the schema alone (the number of
  extra MCP servers, a title's length, a provider's URL length, how many aliases, tools or headers a shared object lists).
  A `ModelEndpoint` or a `ToolProvider` is paired with a coder that names it.
* **Inline objects are untouched** by what follows: the parity goldens and the pinned digest did not move.
  `access.audience` is **not** read here at all: it reaches no pod, a test holds the resolved agent and its digest
  equal with and without it, and the registry (D3) lists an item with a malformed one for administrators only.

## References and the default image (slice D2, AD-029)

An `AgentConfig` may name a `ModelEndpoint` (`model.endpointRef`), a `ToolProvider` per server
(`mcpServers.<n>.providerRef`), and no image. [`src/refs.rs`](src/refs.rs) reads each into **the config whose
fields say it**: the endpoint's address and key where `model` had the reference, the provider's URL and headers where a
server had one, the operator's default where there was no image. `validate` and `resolve` then run on that config, by
the code that reads an inline one. That is what makes the two forms **equal**: an endpoint with the address and key of an
inline model gives the same variables, the same MCP file, the same pods and the same digest, and `tests/references.rs` holds
it on both examples and on `coder-me`, whole `ResolvedAgent` against whole `ResolvedAgent`.

```mermaid
sequenceDiagram
    participant C as Composition root
    participant D as aap-domain
    C->>D: references(config): the names it asks for
    C->>C: read those objects (the API server, a cache, or a map in a test)
    C->>D: resolve(service, config, Externals, owner)
    D->>D: read the references into the config, and one that is not in Externals is an issue naming it
    D->>D: validate it, each referent as the inline form is, the issue naming the referent
    alt issues
        D-->>C: ConfigIssue list, which the controller reports as ConfigResolved False, ConfigInvalid
    else none
        D-->>C: ResolvedAgent: the RuntimeSpec and its digest
    end
```

| Rule | What |
|---|---|
| A referent is missing | An issue on the config's reference (`AgentConfig spec.model.endpointRef`) saying `ModelEndpoint "gateway" was not found in namespace "…": create it, or set …`. A referent of another namespace is not read (a reference is to the same namespace). A kind in `kinds_not_installed` says instead `ModelEndpoint "gateway" cannot be read: this cluster does not serve the kind ModelEndpoint, because its CustomResourceDefinition is not installed (install the CRDs chart, deploy/operator-crds, …), or set … inline`, because "create it" is what nobody can do. Nothing is resolved from half an agent |
| A name that is not an object's | `endpointRef.name` and `providerRef.name` (and, in the controller, the service's `configRef.name`) go into the path of a GET (`…/modelendpoints/<name>`), and the CRD asks for one character only: a name with a space made the pass fail for good, `x?watch=true` added a query to the request. A name that is not a DNS-1123 subdomain (`is_dns_subdomain`: at most 253 characters of lower case letters, digits, `-` and `.`, every part starting and ending with a letter or a digit) is `ConfigInvalid` on `AgentConfig spec.model.endpointRef.name` / `spec.tools.mcpServers[id].providerRef.name`, by `name_issue`, shown cut at 64 characters; `references()` leaves it out, so nothing is requested under it, and `materialize` does not look it up (one issue, not also "not found"). The config's own `Valid` condition says so too. *Not* a CRD pattern: that would tighten `configRef` as well, which is a schema change |
| A referent is checked as the inline form is | A `ModelEndpoint`'s address by `parse_http_url`, its two Secret references and the exactly-one-of-`value`-and-`secretRef` rule; a `ToolProvider`'s URL by `parse_http_url` in its strict form (no user name, password or `${VAR}`), each header name by `is_http_token`, each prefix (plain text), each Secret reference, and plain `http` to another machine against the agent's `tools.allowInsecureHttp`. The issue names the referent: `ToolProvider websearch spec.mcp.url`, `ModelEndpoint gateway spec.baseUrl.value`. A test holds that the sentence is the inline form's, word for word |
| The header variable | A header's variable is named by its Secret key, for every server of the agent, a provider's or an inline one's. Two headers that want one variable from **different** Secrets are `ConfigInvalid`, and the issue names who wants it (`ToolProvider alpha header Authorization (Secret secret-a)`). The same Secret and key wanted twice is one variable and is accepted, as it is inline. A key that is not a variable name, or one the operator sets, is refused |
| `optional` | The server is optional when **either** the agent's entry or the provider says so: `agent.optional \|\| provider.optional`. The agent's field has a default (`false`), so "absent" cannot be told from "`false`", and a rule that let the agent's entry win would make a provider's `optional: true` unreachable from a plain `providerRef`. *A decision of D2, for the owner to confirm* |
| `ToolProvider.mcp.tools` | Written as the server's `tools` in the MCP file, which adam-rs reads as an allow-list. Written sorted and once each (a set: the order a person typed it in must not roll the pods). Empty: no `tools` key, every tool, and the server is then the inline one. An entry adam cannot name for the model (empty, starting with `_`, not ASCII letters, digits, `-` and `_`, or `<server>__<tool>` over 64 characters) is `ConfigInvalid` on `ToolProvider … spec.mcp.tools[i]`, because adam refuses such a file at startup (exit 78). Never ignored. See below |
| The default image | A config with no `environment.image` gets `Externals::default_image` (the operator's file key `defaults.agentImage`, was `--default-agent-image`), in every container that takes the image, the sidecar and the front of `split` included. With no default (none, or only white space) it is `ConfigInvalid` on `AgentConfig spec.environment.image`, naming the flag. A default with white space in it is `ConfigInvalid` on `operator --default-agent-image`, and only for a config that needs it. A config that names an image never reads the default |
| The digest | It is of the `RuntimeSpec`, so it moves with the content of a referent (an address, a key's Secret, a URL, a header, `optional`, `tools`), with the default image **for the configs that name none**, and with nothing else: a title or a list of aliases reaches no pod. A config that pins an image has the digest it had, with any default; a config that pins the image the default names has the digest of one that names none |

**What adam-rs supports for `tools` (verified 2026-10-15, read with `git show` at `0391809`, the revision of the
parity goldens, in a clone of vymalo/another-adam-rs; not run).** The file `ADAM_EXTRA_MCP_FILE` names has "the same
parser, `${VAR}`, `tools`, `optional` and policy as `mcp.json`" (`bin/adam-agent/README.md`, *Configuration*); the
parser reads `tools: Option<Vec<String>>` per server, "the allow-list of tools (an adam extension); `None` allows
all" (`crates/adam-agent-fs/src/schema/mcp.rs`); each entry must become `<server>__<tool>` for the model (not empty, not
starting with `_`, ASCII letters, digits, `-` and `_`, the whole name at most 64 characters:
`crates/adam-agent-fs/src/load/mcp.rs`, `MODEL_NAME_MAX`); the chart writes `"tools"` into the extra file only when the
list is not empty (`deploy/coder/templates/_helpers.tpl`, `coder.extraMcpJson`, and the value's comment: "Empty keeps all
of them; a name the server lacks skips an optional server (and stops a required one)"); and
`crates/adam-assembly/tests/extra_mcp.rs` shows the allow-list applying to a server of the extra file. So a provider's
`tools` is mapped, not refused. Its consequence at run time is adam's: an allow-listed tool the server lacks skips an
**optional** server and stops a **required** one.

`ConfigIssue` fields name the object a person has to edit. The `Valid` condition of an `AgentConfig`
(`validate_config`) does not read the referents: it says the config is well formed, and a referent that is missing or wrong
is the **service's** `ConfigResolved: False`.

## What adam-rs's former operator (removed, its ADR 0046) accepted too (slice K1)

`model.extraBody` becomes `MODEL_EXTRA_BODY` (canonical JSON, none when empty), `model.echoReasoning` `MODEL_ECHO_REASONING`, `model.contextWindow`
`MODEL_CONTEXT_WINDOW`, `coder.maxAccessTier` `MAX_ACCESS_TIER` (on every role of a coder), and `environment.cache.existingClaim` the volume `cache`
(`VolumeSource::ExistingClaim`) mounted at `/cache` of the workers. `validate` refuses an `extraBody` member the runtime owns
(`contract::MODEL_EXTRA_BODY_OWNED`: `model`, `messages`, `tools`, `tool_choice`, `stream`), a `contextWindow` outside 1 to 2^53 - 1, a claim that is not a DNS
subdomain, a user volume named `cache` or mounted over `/cache` (or under it) when the cache is on, an `extraBody` of more than 16 KiB of JSON, **a claim the deployment does not list** (`Externals::cache_claims`, the operator's file key `defaults.cacheAllowedClaims` (was `CACHE_ALLOWED_CLAIMS`): empty means no cache, and the refusal says how to allow one; AD-049), **a claim the operator or CloudNativePG makes whatever is listed** (this agent's `<volume>-<service>-<n>`, `<service>-<volume>`, `<service>-db`, `<service>-db-<n>`, and any name shaped like them), and **a `maxAccessTier` above `Externals::max_access_tier`**, the operator's ceiling (`AGENT_MAX_ACCESS_TIER`, `auto`; AD-050). `MAX_ACCESS_TIER` is the lower of the config's tier and the ceiling (written for a config that names one, or when the ceiling is below `auto`), and `MODEL_EXTRA_BODY` has every `$` doubled because the kubelet expands `$(VAR)` in a literal.
Tests: `extra_body_owned_member_is_config_invalid`, `cache_mounts_at_slash_cache`, the allow-list, the operator's claim names, the mounts at `/cache` and `/cache/cargo`, the ceiling and the kubelet round trip in `tests/examples.rs`, and the guard's claims in `tests/run_pods.rs`. The goldens `coder-cache`, `coder-tiers` and `coder-run-pods-cache` hold them (`tests/golden/README.md`, "K1"); **with run pods the run pod template mounts the cache at `/cache` and the guard admits its claim (`RunPodGuard::cache_claim`)**.

`model.wire` (AD-083) becomes no variable. `resolve` writes `model.wire: <wire>` into an immutable file set `<svc>-config-<hash8>` (`adam.yaml`). Every process of the agent mounts it read-only as one file (`subPath`) at adam's default path, `/etc/adam/adam.yaml`. With no wire there is no file and no digest moves. `extraEnv` may not name `MODEL_WIRE` or `ADAM_CONFIG` (`contract::env::FILE_OWNED`), because the environment beats the file.

`model.auth` (AD-084) also becomes a key of `adam.yaml`, never a variable. With `injector`, `resolve` sets no `MODEL_API_KEY`. `validate` refuses a key beside `injector`, a `key` agent with no key, and an endpoint whose key does not fit the mode. `MODEL_AUTH` is in `FILE_OWNED`.

## Run pods (slice D15a)

A coder whose `AgentConfig` sets `coder.runPods.sizeClass` runs the commands of a run in pods of their own. `resolve` makes, from the config and the deployment's `RunPodSettings` (`Externals::run_pods`): the **pod template** as a file set of the workers (`<svc>-run-pod`, `pod.yaml`, mounted at `/etc/adam/run-pod`, named by `RUN_POD_TEMPLATE_FILE`), the variables of adam's contract (`RUN_ENVIRONMENT=kubernetes`, `RUN_POD_NAMESPACE` from the pod's own namespace, `RUN_POD_INSTANCE`, `RUN_POD_CONTAINER`, the three times), the account the workers run as (and its token, in the workers' pods alone), and the neutral `RunPods` the provider renders. `contract::run_pods` is the one place that spells adam's names for it. A config that does not set the field resolves to exactly what it did, digest included.

`validate` refuses, naming the field: run pods when the operator has none (the file's `runPods` absent: the chart's `runPods.enabled` is false); a class it does not have (the message lists the ones it has); no work volume (run pods mount it, whole, at the same path); a volume named like the template's or mounted over its directory; an `extraEnv` that names a variable the operator sets for run pods (only when they are on: otherwise it is a valid name for a variable of the agent's own); `DEVCONTAINER_RUNTIME=podman` (the coder exits 78 with run pods and Podman); and several workers sharing a per-replica claim. **It does not refuse a GitHub App coder that has no run pods**: at adam-rs `3f714d0` the coder exits 78 and says why unless `ALLOW_COMMANDS_NEXT_TO_SECRETS` is accepted by name in `extraEnv`, and a second copy of that rule here would drift from adam's (§60a, *D15a built*, decision 7).

`RunPodSettings` is **`deny_unknown_fields`**: the chart writes it all, so the defaults are in one place (the chart's `values.yaml`), and a key the operator does not read is a refusal at start and not a setting that does nothing.

**The egress proxy (D15c).** A run pod's network is deny by default (adam-rs ADR 0042) and the one way out is `adam-egress`, a proxy that runs the agent's own coder image. `resolve` adds to the template the six proxy variables (`HTTPS_PROXY`, `https_proxy`, `HTTP_PROXY`, `http_proxy` to `http://<svc>-egress.<namespace>.svc:3128`; `NO_PROXY`, `no_proxy` to `localhost,127.0.0.1` and `egressProxy.extraNoProxy`), and to the neutral `RunPods` the `EgressProxy`: the image, `tini -- adam-egress`, its variables (`EGRESS_LISTEN`, `EGRESS_ALLOW_FILE`, `EGRESS_PORTS`, `EGRESS_DENY_CIDRS`), the allow-list as a file (`# …` header, then the lower-cased, trimmed, unique hosts of `allow` and `extraAllow`, one per line), the ports its policy opens and the ranges it refuses (`networkPolicy.blockedCIDRs` and `clusterCIDRs`, once each). **The allow-list is the deployment's:** an `AgentConfig` cannot extend it (§60a, D15c, decision 1). `RunPodNetworkSettings::enabled` is gone: there is no setting that turns the policy off, and a file that still has the key is refused as an unknown key. `RunPodSettings::validate` repeats the coder chart's checks: at least one replica; ports from 1 to 65535; an entry of `allow` or `extraAllow` that is a host name (`example.com`, or `.example.com` for every subdomain), not a URL, a port, a path, a wildcard, an IP address or a bare suffix (`.com`); a non-empty list; `extraNoProxy` entries without comma or space; quantities for the resources; and an `extraEnv` that names a proxy variable. **Since ANR-1353 it also refuses** an `extraEgress` rule with no `to` (or an empty one), because Kubernetes reads that as every destination, and an `ipBlock` whose prefix is zero (`0.0.0.0/0`, `::/0`). **Since ANR-1355** it refuses a peer whose `namespaceSelector` — or whose `podSelector`, when the peer names no namespace — has no `matchLabels` and no `matchExpressions`: an empty selector is every namespace of the cluster, or every pod of the run pod's own namespace (the agent's own pod and the egress proxy among them, so the proxy would stop being the one way out); a `podSelector: {}` beside a namespace the peer names stays. It also refuses a port entry that names no `port`, which matches every port of its protocol, while a rule with no `ports` stays Kubernetes' "every port", which `deploy/operator/README.md` documents. These are the run pods' own rules: `spec.access.allowFrom` still accepts a wide range and an empty selector, which is a deployment's deliberate choice for the agent's own ingress. **It also refuses a key a rule does not have, at every level** (ANR-1356): `k8s-openapi`'s networking types are generated without `deny_unknown_fields`, so a misspelled `ports:` or `matchLabels:` would be dropped and the widening it causes invisible — `port:` opens every port, `matchLabel:` makes the selector `{}`, which is every namespace. This walk covers `networkPolicy.extraEgress` only; `spec.access.allowFrom` is not walked by it (a separate decision). **Since ANR-1357 the same walk covers `tolerations` and every level of `nodeAffinity`** — a misspelled `requiredDuringSchedulingIgnoredDuringExecution` would otherwise leave no required affinity, and a toleration with a misspelled `effect` would tolerate every effect. **It does not (and cannot) check that the agent's image has `adam-egress`** (§60a, D15c, decision 2).

**The git sandbox (D15d).** adam-rs runs the coder's local `git` in a native sidecar of the coder's pod, because git runs what a repository's configuration names (a `filter.x.clean`, a `core.fsmonitor`) and some repositories are the run's own (its ADR 0041, open decision 6; `adam-git-sandbox` and its relay `adam-git` are in the coder's image from `05cda7f`). `resolve` makes the same for the workers of a coder with run pods, with `contract::run_pods::git_sandbox` as the one place that spells adam's names for it: a sidecar `git-sandbox` **first** in the list (before the GitHub server), from the workload's own image, `tini -- adam-git-sandbox`, told `GIT_SANDBOX_LISTEN=/run/git-sandbox/git.sock`, `GIT_SANDBOX_ROOT` and `GIT_SANDBOX_MAX_COMMANDS`, with literal variables only (**no `Secret`, no `EnvValue::Secret`**), a read-only root file system, startup and liveness probes that run a real command through the relay (`sh -c 'cd <root> && exec env GIT_SANDBOX_SOCKET=… adam-git --version'`, the path quoted for the shell when it needs it), and exactly three mounts: **the work volume at the path the coder mounts it** (the commands carry paths, so `GIT_SANDBOX_ROOT`, the mount, the probe and the coder's `WORKSPACE_ROOT` are one path, `/work` or whatever the config says), its socket's directory (a `Scratch` volume the coder container mounts too) and a `/tmp` of its own (`Scratch`, in memory, sized). The coder container gets `GIT_SANDBOX_SOCKET`, the socket's mount and **the account's credentials as a volume of its own** (`VolumeSource::AccountToken`, mounted read-only where an in-cluster client reads them): the pod automounts no token any more, so the sandbox has none, and `RuntimeSpec::check` refuses a sidecar that mounts the credentials. The front of `split` gets none of it. The resources, the size of `/tmp` and the number of commands are `RunPodSettings::git_sandbox` (the operator chart's `runPods.gitSandbox`, with the coder chart's defaults and checks: a **memory limit is required**, the size is a quantity, the number is 1 to 4096; and one more: a size of zero is refused, since a tmpfs of size 0 has no limit), and **there is no switch**. `validate` refuses, when run pods are on, a volume named `kube-api-access`, `git-sandbox` or `git-sandbox-tmp`, a volume mounted over `/run/git-sandbox` or the credentials' directory, the work volume mounted over `/tmp` (the sandbox mounts it beside a `/tmp` of its own, and two mounts at one path are refused by the API server; another volume may be there, the sandbox does not mount it), and an `extraEnv` named `GIT_SANDBOX_SOCKET`. **The agent's image must contain `adam-git-sandbox`** (adam-rs `05cda7f` or later): the operator cannot tell, and does not refuse (§60a, *D15d built*, decision 2). What a pod reads is in the digest, so a coder with run pods is rolled once by the operator that adds the sandbox, and a change of the sandbox's settings rolls it; a coder without run pods does not move by one byte.

## Deviations from §59a

Choices where §59a says little or says something this crate could not keep. Each is a decision the owner can
reverse in one place.

| Where §59a says | This crate | Why |
|---|---|---|
| A StatefulSet "when a `perReplica` persistent volume exists", else a Deployment | `Workload::stable_identity` is true for a per-replica volume **or** a `WORKER_ID` taken from the pod name (`affinity`, `isolated`); a provider makes a StatefulSet when it is true | `affinity` pins runs by `WORKER_ID` = the pod name, whose volume is one shared claim: on a Deployment every restart renames the pod and strands the runs it owned (adam-coder README, "Workspace placement": the id must survive restarts, "a StatefulSet pod name") |
| The pods are annotated with the digest of the `RuntimeSpec` | The digest is of the spec **without** scale, suspend, ownership, the deletion policy and the network policy | A bigger `scaling.workers` must not roll the running pods (see *The digest*) |
| `interfaces.a2a.enabled` may be false (`Listed: A2ADisabled`) | `validate` refuses it | adam fails closed without a bearer token and serves nothing else, so the pods would crash-loop with exit 78 |
| `access.allowFrom` is a NetworkPolicy's ingress | An empty list makes **no** policy (it does not deny everything), **unless the agent gets the activity listener (ANR-1030a): then a policy is made, rule 1 with no `from` and rule 2 admitting the operator alone** | The bearer token is the gate; an agent nobody can reach is a worse default. Stated in `aap-ports` |
| The front has the chart's settings | The front's resources (`100m` / `256Mi`, limit `512Mi`) and grace period (30 s) are the chart's `front.*` defaults, **not configurable** | `environment.resources` is sized for workers; v0 has no field for the front's |
| `tools.allowInsecureHttp` → `MCP_ALLOW_INSECURE=true` | Always set when true, whatever the servers (the chart sets it only for a plain-http extra server) | `examples/chat.yaml` has no extra server and needs it for the orchestrator's thread tools |
| `scaling.workers` are the pods; `coder.workers` is `WORKERS` | `adam-agent` gets no `WORKERS` | `AgentConfig` has the knob for the coder only; `adam-agent` keeps its default of 4 |
| `status.endpoints.a2a` is `http://<name>.<ns>.svc:8080/` | `PUBLIC_URL` defaults to the same; the chart's is `….svc.cluster.local` | §59a's own status example; both resolve |
| A changed folder is a rollout | True for `files`; a `configMapRef` folder is tracked by name only | The operator is pure and cannot read the ConfigMap |
| `validate -> Result<(), Vec<Issue>>` | The issue type is `ConfigIssue` | `aap_ports::Issue` is a runtime's `{ role, reason, message }`; two types named `Issue` in one controller would be confusing |

## Parity with the chart

§59a's risk "adam's env contract is copied into `aap-domain`" is handled by **parity goldens**: what the
adam-rs chart `deploy/coder` renders (`helm template`) at the revision of [`tools/adam-parity/regen.sh`](../../tools/adam-parity/regen.sh), `b5d1c7e` since ANR-1200 (*verified 2026-11-27*: adam-rs ADR 0038's run pod; `4bc6742` in K1, `581aeed` in D15d, `7598255` in D15c, `3f714d0` from D15a, `0391809`, the revision §59a cites, before), for three sets of values equivalent to `examples/coder.yaml` and two variations (`split` with
isolated workers; two affinity workers on a token with a GitHub Enterprise host), and, since D15a, **four with run pods on** (defaults; a shared ReadWriteMany claim; split; tuned settings), for which the pod template, its environment, volumes and security, and the account of each workload are compared too. The quota, network policy, binding, Role, `PriorityClass` and admission policy are compared in [`aap-runtime-kubernetes`](../runtime-kubernetes/README.md#run-pods-d15a), **the egress proxy's six objects too** (D15c, [there](../runtime-kubernetes/README.md#the-egress-proxy-d15c)), and **the coder's pod, the git sandbox among it** (D15d, [there](../runtime-kubernetes/README.md#the-git-sandbox-d15d)); here the template carries the six proxy variables and the chart's default allow-list is held equal to the operator chart's. `tests/parity.rs` projects
`RuntimeSpec` onto the same shape (as a Kubernetes provider makes the pods) and compares, section by section,
the environment (name and source of every variable), command, mounts, probes, resources, the sidecar, the
volumes and claims, the extra MCP file, the security context, the Service and the budget.

**Not for `adam-agent`**: the chart renders `adam-coder` only (it cannot mount a folder or override the
command), so the folder agent's golden is **written by hand** from `bin/adam-agent/README.md` and the
`Dockerfile` (`tests/golden/chat-env.json`, which says so), and is *verified by reading, not by running*.

How the goldens are regenerated, and the differences that are intended:
[`tests/golden/README.md`](tests/golden/README.md). The check is **local** (helm and a clone of adam-rs); CI
runs the tests against the checked-in goldens only.

## Tests

`cargo test -p aap-domain`:

| File | What |
|---|---|
| `tests/examples.rs` | every row of §59a's table on `coder` and `chat`, and the variations: split, each placement, a token, a pinned installation, a cluster store, a folder from a ConfigMap, no sidecar |
| `tests/activity.rs` | ANR-1030a: the listener's env, port and Service/policy inputs on the selected workload only (front with `split`, never workers or sidecars), nothing moves without the settings, the sleep or adam, the digest keeps the port and drops the peer, `ActivityExternals::new` refuses each unsafe setting, the sidecar and A2A-token collisions, `extraEnv` naming the variables |
| `tests/validate.rs` | each rule refused with the field it is about; no secret of a refused URL in any issue; the MCP server names adam refuses; the examples accepted; every `examples/invalid` file refused (but the ones it names: the audience's and the bounds the operator does not enforce), a shared object's paired with a coder that names it; the exclusive forms checked again |
| `tests/references.rs` | slice D2: a reference gives what the inline form gives (model, servers, a whole config, digest included); `optional` over its four cases; the allow-list written sorted, once each, absent when empty, refused when adam cannot name it; the digest follows a referent's content and not its title; a missing referent named, one of another namespace not read; a referent checked as the inline form is (sentence for sentence); the header-variable clash across providers and with an inline server; the default image everywhere the image goes, the digest rule, the refusals; `references()` |
| `tests/digest.rs` | the digest rules above, the pinned digest and the properties; the audience reaches no pod (the resolved agent and the digest are the same with any audience) |
| `tests/secrets.rs` | the sentinel walk: no secret value in a spec |
| `tests/parity.rs` | the goldens, the five run pod cases included (the template of each equal to the chart's; the variables of run pods on the workers alone); **D15d (+2)**: the git sandbox, its volumes and mounts, and the account's credentials equal to the chart's in the four cases, **the sandbox holds nothing the coder holds** asked of the chart's render and of the operator's by one function, and it follows the settings and the work volume's path |
| `tests/run_pods.rs` | slice D15a (22), D15c (+4) and D15d (+7: **the sandbox is a sidecar of the agent's own image that mounts three things; the token and the socket are the coder container's and the sandbox has neither the token nor a secret; it follows the work volume wherever the config mounts it; it comes before the GitHub server; what it is told rolls the coder; a split front has none; its settings are checked and there is no switch**): a config without run pods resolves as it always did; the variables, the template mount and the account; the claim follows the volume; a split front holds no token; classes; the network policy has no switch and can name more egress; **the egress proxy runs the agent's own image and is told its settings by variables, the template names it and what bypasses it, the allow-list is lower case and once each and no part of the digest, each rule of the allow-list is checked**; **what a pod reads rolls it and what is applied does not**; each refusal naming its field; each setting checked; unknown keys refused; **the run pod template reads no Secret at all** (adam-rs ADR 0038); and the settings the chart **renders** (`deploy/operator/tests/golden/runpods.yaml`) are the settings the operator accepts, with the classes the API is told |
| `tests/conformance.rs` | every resolved spec passes `RuntimeSpec::check` and is made by `MemoryRuntime`/`MemoryStore`; `DATABASE_URL` and the provisioner's connection agree |
| `src/*` unit tests | the syntax checks (DNS label, URL and how a URL is shown, quantity, paths) and the canonical JSON |

Not tested here: anything that needs a cluster (the CEL rules against a real API server are the `kind` job's;
the pods a provider makes from a spec are S4's).

**The activity listener (ANR-1030a, AD-058).** `Externals::activity` (`ActivityExternals`, built only by the checked `new`: it refuses an empty pod-label map, which would admit every pod of the operator's namespace, an empty namespace, Secret name or key, and a port below 1024 or 8080) is `None` by default and then nothing is made or moved. Set, an adam-rs agent with `scaling.idleTimeout` gets `ACTIVITY_LISTEN_ADDR` and `ACTIVITY_BEARER_TOKENS` (a `secretKeyRef`, never a value; both are in `OPERATOR_SET`) and a port named `activity` on the agent container of the workload the Service selects (never a worker or a sidecar), and `Network::activity` (port, and the operator as one peer holding both selectors); the digest keeps the port and sets aside the peer. The agent's GitHub sidecar on the same port (not with `split`, where it is on the workers) and an A2A token list on the same Secret key are a `ConfigIssue`. `tests/activity.rs`.

**The runtime class (K14a, AD-052).** Two settings, both empty by default: `Externals::agent_runtime_class` (the file's `defaults.agentRuntimeClass`, was `AGENT_RUNTIME_CLASS`) is every workload's `Workload::runtime_class_name`, whatever the harness (the a2a image's pod too), and `RunPodSettings::runtime_class_name` (the chart's `runPods.runtimeClassName`) is the run pod template's `spec.runtimeClassName` and the neutral `RunPods::runtime_class_name`. Both are skipped from the serialised spec when they are `None`, so an operator that names no class makes exactly what it made before, digest included; named, the class is part of the digest, and naming it rolls the pods once. An empty value is none (`Externals::with_agent_runtime_class("  ")` is no class), and a name that is not a DNS subdomain is a `ConfigIssue`/a `RunPodSettings::validate` mistake. The `RuntimeClass` object itself is the administrator's: this crate only writes its name. **ANR-402:** a `RunPodClass` may name its own `runtime_class_name` (the chart's `runPodClasses.<name>.runtimeClassName`), which replaces the deployment's for the pods of that class; one private function of the run pods' `ForService` picks the class's, else the deployment's, and both the template and `RunPods::runtime_class_name` (and so the guard's parameter) read it, so the pod and its rule cannot disagree. An empty value is none; a name that is not a DNS subdomain is a `RunPodSettings::validate` mistake naming `classes.<name>.runtimeClassName`.

**The size weight and the node types (ANR-660, AD-066).** `SizeWeight::of(&RunPodClass)` is the larger of `requests.cpu` / 1 vCPU and `requests.memory` / 2 GiB (binary), which must be exactly 0.25, 0.5, 1, 2, 4 or 8: held as quarter-units (1 to 32) from `quantity_nanos` by cross-multiplication with checked arithmetic, no float; a class off the grid or without `requests.cpu` or `requests.memory` is a `RunPodSettings::validate` mistake naming `classes.<name>` (never rounded, so the operator refuses to start; the placeholders of `offering` are never weighed). The run pod template carries it as the annotation `agents.vymalo.com/size-weight` (`contract::run_pods::SIZE_WEIGHT_ANNOTATION`). `RunPodSettings::node_type` (`NodeTypeSettings { labelKey, admitted }`, empty by default and then skipped, so no file or digest moves) adds `labelKey In admitted` to every required node-affinity term of the template, or makes the one term; `validate` refuses half a node type, a malformed key or value, and a `nodeSelector` on the same key. The neutral `RunPods::node_type` carries it to the provider, which writes `nodeTypeKey` and `nodeTypeAdmitted` into the guard's parameters (the chart's policy then pins; nothing is written when none is named). Tests: `tests/run_pods.rs` (the grid, the refusals, the annotation, the affinity), `tests/parity.rs` (the annotation is an intended difference from the coder chart's template, held apart).
