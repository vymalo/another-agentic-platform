# aap-domain

The pure core of the v0 operator ([§59a](../../docs/architecture/README.md)):

* **`validate(&AgentService, &AgentConfig, &Externals) -> Result<(), Vec<ConfigIssue>>`** (and `validate_config(&AgentConfig)`, the config's rules alone): the rules §59a leaves to
  the reconciler (the ones `aap-api` could not put in CEL, and the cross-object ones), and the same rules applied to the
  `ModelEndpoint` and the `ToolProvider`s the config names.
* **`resolve(&AgentService, &AgentConfig, &Externals, OwnerHandle) -> Result<ResolvedAgent, Vec<ConfigIssue>>`**: the
  `RuntimeSpec` of the agent, the `StoreSpec` of its ledger and the sha256 **digest** the pods are
  stamped with. The referenced objects and the operator's default image come in `Externals` and are read into the
  config before anything else (slice D2 of the admin dashboard, AD-029, [§60a](../../docs/architecture/README.md)).
* **The env contract** of `adam-agent`: every variable, default and rule of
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
| `resolve_release(service, configs, externals, owner, previous)` → `Option<ReleasePlan>` | **Release channels, R2 and R3a (AD-059, §10a)**: each channel's `AgentConfig` goes through `resolve`, each distinct digest is a `LiveRevision` named `<service>-r<n>` with its own `workload`, and a service without `spec.release` gives `None`. See *Release channels* below |
| `resolve_security`, `check_images` | Read a `SecurityProfile` (AD-089) |
| `spec_digest(&RuntimeSpec)`, `digest_json`, `canonical_json` | the digest and the canonical serialisation it is of, so a provider or a test can recompute it |
| `contract` | the names, paths, ports, probe periods, sidecar command and defaults of adam, as constants (`contract::env::OPERATOR_SET` lists every variable the operator may set; `contract::run_pods` is the contract of run pods, D15a) |
| `RunPodSettings`, `RunPodClass`, `SizeWeight`, `NodeTypeSettings`, `RunImage`, `RunPodQuotaSettings`, `RunPodNetworkSettings`, `EgressProxySettings`, `GitSandboxSettings`, `ContainerResources` (`EgressResources` is the same type by its D15c name); `Externals::with_run_pods` | **Run pods (D15a)**: what the deployment gives, read by the operator from the `runPods` block of its configuration file (was `RUN_PODS_FILE`): the classes, the image, the quota, the network policy, **the egress proxy (D15c: its allow-list, extra hosts, names that bypass it, replicas, ports and resources)**, **the git sandbox (D15d: its resources, the size of its `/tmp`, the number of commands at once)**, **the `RuntimeClass` (K14a: `runtimeClassName`, none by default)**, the node placement, the names of the `PriorityClass` and the Role. `RunPodSettings::validate()` returns every mistake of the file, each naming its key, and the operator refuses to start with one; `RunPodSettings::offering(names)` is the stand-in a client that only knows the class names validates with (the Platform API) |

## Release channels

R2 and the first part of R3 of AD-059 (§10a) are the pure resolver. It reads the channels, resolves what they point at, says which revisions are live, and gives each one its workload. It writes no status and applies nothing.

```mermaid
sequenceDiagram
    participant C as Controller (R3b, R4)
    participant D as resolve_release
    participant R as resolve
    C->>D: service, the configs the channels name, status.revisions as it was
    loop each channel
        D->>R: the service with that channel's configRef
        R-->>D: ResolvedAgent and its digest, or issues
    end
    loop each revision
        D->>R: the same config, as the service named service-r(n)
        R-->>D: the revision's workload, or issues
    end
    D-->>C: ReleasePlan (live revisions and their channels), or every issue
```

```mermaid
stateDiagram-v2
    [*] --> Known: the digest is in status.revisions
    [*] --> New: the digest is not
    Known --> Live: keeps its number
    New --> Live: takes the highest number plus one
    Live --> [*]: a channel points at it
```

* A channel is judged as a service of its own config, so a channel that does not resolve says why, by channel name.
* Two channels on one digest are one revision. A digest the service has run keeps its number, so a rollback gets the old name back.
* A number is never given twice: a new digest takes one more than the highest `status.revisions` holds. A previous name that is not `<service>-r<n>`, or a number that cannot grow, blocks the release instead.
* Any issue blocks the whole release. A channel that did not resolve must not leave the others to run alone.
* A new digest takes its number in the order of its first channel's name: `production` is `r1`, `staging` `r2`, whatever their digests.
* `LiveRevision.workload` is the config resolved as the service `<service>-r<n>`, so no two revisions share a workload, file set, volume or Service. Its `store_id` and `store` stay the service's: one run ledger, one CNPG database.
* Its `digest` stamps the revision's pods. `LiveRevision.digest` is the one under the service's own name, which `status.revisions` keeps.
* A service with `spec.release` has a name of at most 40 characters, not 52: `<name>-r<n>`, with `n` up to ten digits, must fit 52. `validate` and `resolve_release` (`ReleaseIssue::NameTooLong`) refuse a longer name, and say why.
* Not here: `readyReplicas`; the controller writes `status.revisions` (R4a) and retires drained revisions (R4b). Routing a channel is R5. The controller calls this and applies one workload per live revision (R3b, `crates/controller/src/revisions.rs`).

## What `resolve` makes

One `Workload` per process kind: a `combined` service has one (role `All`, `<svc>`, `scaling.workers`
replicas); a `split` one has the workers (`<svc>`, role `Worker`) and the front (`<svc>-front`, role
`ControlPlane`, `scaling.front.replicas`). The table of §59a, row by row, is
[`tests/examples.rs`](tests/examples.rs); what it is held to is the chart, below.

* **Roles read what they need.** Workers have the model, GitHub, workspace and MCP settings, the
  volumes, the sidecar and the key file; the front has `ROLE`, `PUBLIC_URL`, `A2A_BEARER_TOKENS`,
  `DATABASE_URL`, `extraEnv` and (for `adam-agent`) the folder, and nothing else; a worker does not get
  `PUBLIC_URL` or the tokens (§59a, the chart's `statefulset.yaml` and `front-deployment.yaml`).
* **The coder** runs the entrypoint. It has `ADAM_PROFILE=coder`,
  `MCP_ALLOW_STDIO=true`, the coder's variables and `GITHUB_MCP_URL`. **A folder agent** runs `tini -- adam-agent` and has `ADAM_AGENT_DIR=/etc/adam/agent`.
  It has neither the coder's variables nor `MCP_ALLOW_STDIO`. The image does not set it; `adam-agent`
  must refuse local processes unless its deployment opts in.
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
* **The references file.** `coder.references` names a ConfigMap key or a Secret key. It is mounted read-only at `/etc/adam/references`, in the pods that run workers. `ADAM_REFERENCES_FILE` names it.
  A ConfigMap key is the new `VolumeSource::ExternalFile`. A Secret key is a `SecretFile` of mode 0440, never a variable.
  adam-rs reads the variable at `b5d1c7e` and on `main` (*verified 2026-12-05*). The coder chart renders it from `main` only, so `tests/examples.rs` holds it and no parity golden does.
* **Keys of an MCP entry.** An entry may carry `optional`, `files: true` and `when: {keywords}`. With `files` adam shares the files its tools return. With `when` adam loads the tools on demand. The server's name is then a group name: lower-case letters and digits, single `_`, at most 40 characters. The operator writes a key only when set, so the file and the digest of a server that uses none do not move.
  The keys are adam-rs `mcp.json`'s (*verified 2026-12-05* in `crates/adam-agent-fs/src/schema/mcp.rs`, equal at `b5d1c7e`). The coder chart renders neither, so no parity golden holds them: `tests/references.rs` and `tests/validate.rs` do.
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

## Kept in the context repository

These sections of this page moved on 2026-12-03 to the private context repository, with the long form of the
architecture:

- The digest
- Validation
- References and the default image (slice D2, AD-029)
- What adam-rs's former operator (removed, its ADR 0046) accepted too (slice K1)
- Run pods (slice D15a)
- Deviations from §59a
- Parity with the chart
- Tests
