# aap-forms

The admin dashboard's forms ([§60a](../../docs/architecture/README.md), slice D4):
the **agent** (a coder, a folder agent or an image that serves A2A itself, K11b), the **model endpoint** and the **tool server**, to and from the custom resources of
[`aap-api`](../api/README.md), with the deployment's defaults filled in; the validation that names every error by its form
field; and the YAML export.

**Pure**: no async, no I/O, no Kubernetes client. It depends on `aap-api` (the objects), `aap-domain` (the operator's rules) and
`aap-ports` (the neutral objects a store holds). The Platform API ([D7a](../platform-api/README.md)) composes it with `AgentObjects` and `Authenticator`.

```mermaid
sequenceDiagram
    participant C as Client
    participant A as Platform API (D7a)
    participant F as aap-forms
    participant D as aap-domain
    participant S as AgentObjects

    C->>A: PUT /v1/agents/coder-me, the form, If-None-Match *
    A->>A: serde: a body that is not a form is a 400
    A->>S: offered_secrets, list_shared (Model, ToolServer)
    A->>F: validate_agent(form, defaults.deployment_for(..), namespace, referents, offered, defaults.image_policy())
    F->>F: the screens' rules (check_agent)
    F->>D: validate(service, config, externals) on the rendered objects
    D-->>F: issues
    F-->>A: the objects, or every error with its form field (a 422)
    A->>S: put_agent(resources.draft(), Precondition::DoesNotExist)
    S-->>A: the agent written, or an ObjectsError
    A->>F: from_object_errors(..) for an Invalid answer
    A-->>C: 201, or the status of the error
```

## Public API

| Item | What |
|---|---|
| `AgentForm { name, title, description, tags, owner, account, suspend, model, tool_servers, allow_insecure_http, image, audience, uploads_inline_max_bytes, environment, security_profile, tool_universe, policy, agent }` | The agent form. `agent` is `AgentKindForm::Coder(CoderSettings)`, `Folder(FolderSettings)` or `A2a(A2aSettings)`: a coder has a GitHub App and no files, a folder agent has files and no GitHub App, an A2A image has its own image and no model (K11b), and a body that mixes them is not a form. `model` is `Option<ModelChoice>`: required of the first two, absent on an A2A image. `ModelChoice` is `{ endpoint, model, extraBody?, echoReasoning?, contextWindow?, auth?, wire?, oauth?, inputModalities?, promptCacheKey? }`: the model's own settings (`MODEL_EXTRA_BODY`, `MODEL_ECHO_REASONING`, `DEFAULT_MODEL_CONTEXT_WINDOW`; parity gap 16; and, #72, the `device` sign-in `oauth` (`OauthForm`, no secret), `MODEL_INPUT_MODALITIES` and `MODEL_PROMPT_CACHE_KEY`), absent when the object has none. `AgentForm` also has `maxParallelToolCalls?` and `sessions?` (`SessionsForm`; #72), `a2aPush?` (`A2aPushForm`) and `a2aCardSigning?` (`CardSigningForm`, whose `key` is a `SecretPick`: naming one needs `platform:secrets.pick`; #75), all refused on an A2A image, and `CoderSettings` has `languageServers?`. `idleTimeout?` is `spec.scaling.idleTimeout` (AD-058, AD-087): how long the agent reports no work before it sleeps, a duration of the CRD's own rule (`^[1-9][0-9]*[smh]$`, `1m` to `24h`, such as `10m`), absent when the agent never sleeps; an A2A image has no activity listener, so it is refused there, and the rest of `spec.scaling` (the topology, the workers, `wakeAhead`, `wakeTimeout`, `activityProbe`) stays YAML only `account` is `spec.account` (AD-073): the person's opaque id (1 to 128 bytes of `[A-Za-z0-9._:/-]`, an e-mail is never one), which only a caller that holds `platform:agents.own` may name; `check_agent` refuses another value with a fixed message on `account` |
| `ModelEndpointForm`, `BaseUrlForm::{Value, Secret}`, `ToolServerForm`, `HeaderForm` | The forms of the Models and Tool servers screens |
| `SecretPick { secret, key }`, `OfferedKeys` | How a form names a secret: **by reference only**. `OfferedKeys::from_offered(label, &[OfferedSecret])` is what a write may name; a Secret made with `dataFrom` takes any key of valid syntax (below) |
| `Defaults`, `Deployment`, `Defaults::deployment_for(kind, name)`, `Defaults::check()`, `Defaults::image_policy()` | The deployment's defaults (the API's configuration file), and the part of an agent they fill |
| `FolderDefaults { resources, extra_env, secret_env, files }`, `FolderDefaults::problems()`, `is_deployment_file(path)`, `FOLDER_DEFAULT_FILES_MAX_BYTES` | What every folder agent gets. The variables and the files go to `Deployment.extra_env`, `secret_env` and `folder_files`, a folder agent's alone, and are empty by default. `{name}` in a variable's value is the agent's name. A file of the deployment is at the top of the folder and its name starts with `.`. A form may not hold one, and reading an agent puts it in the deployment's part |
| `ImagePolicy::{any_registry, only}`, `check(reference)` | The rule about the image an agent pins for itself: [below](README.md) |
| `to_resources(form, deployment, namespace) -> Resources` | The two objects, with the label of the dashboard. Total: every form gives objects. `Resources::draft()` is the `AgentDraft` a store takes |
| `load_agent(&Agent) -> Loaded<AgentView>`, `ModelEndpointForm::load`, `ToolServerForm::load` | An object read as a form, or the reasons it is YAML only. `Loaded { managed_by, representation }`. A coder form saves `binary: adam-agent` (PLAT-3); a stored `binary: adam-coder`, the earlier spelling that the operator runs as the same pod, loads as a form and is saved in the new spelling on the next edit |
| `validate_agent`, `validate_model`, `validate_tool_server` | The screens' rules and the operator's, each error a `FormError { field, message }` |
| `from_object_errors(FormTarget, &[FieldError])` | What a store answered `Invalid` (an API server's validation), named by form field |
| `check_replace(current, new)` | What an edit may not change: the name, and the kind |
| `externals(models, tool_servers, default_image, run_pod_size_classes) -> Referents` | The `aap-domain::Externals` for a list of the store's shared objects, and the objects that **exist and cannot be read** (an agent that names one is told so, not that it is missing). With size classes (D15a: `Defaults.run_pod_size_classes`) it also tells `aap-domain` the operator has run pods and which classes, so that a form that asks for a class there is not refused for the operator having none, and one that asks for another is; with none, the operator has no run pods and a form that asks is refused saying so |
| `dependents_after(SharedChange, agents, &Referents)` | What editing a shared object breaks in the agents that name it: [below](README.md) |
| `export_agent(&Agent)`, `export_object(&Stored)` | The YAML of the objects, without `status`, `managedFields`, server-set metadata and any label or annotation a tool wrote: [below](README.md) |
| `AgentForm::secret_picks()`, `names_a_secret()` | The secret keys a body names: a write that names one needs `platform:secrets.pick` besides its own permission |

## The forms on the wire

Names are camelCase. A member a form does not have is **refused** (`deny_unknown_fields`): the body is not a form (`400`), and
that is how a value sent in a field called `value` or `password` is stopped, not ignored.

```json
{
  "name": "coder-me", "title": "Coder (me)", "description": "Coding task to verified pull request.",
  "tags": ["coding", "git"], "suspend": false,
  "model": { "endpoint": "gateway", "model": "coding-model" },
  "toolServers": ["websearch"], "allowInsecureHttp": true, "image": null,
  "audience": ["agent.use:coder-me"],
  "agent": {
    "kind": "coder",
    "github": {
      "appId": "Iv1.example",
      "privateKey": { "secret": "github-app", "key": "private-key.pem" },
      "owners": ["stephane-segning"]
    },
    "createRepoOwners": [], "workers": 2, "prDraft": true, "opencodeModel": "coding-model", "runPodSizeClass": "standard"
  }
}
```

A folder agent has `"agent": { "kind": "folder", "files": { "instructions.md": "…" } }`, and an A2A image (K11b) has no `model` and
`"agent": { "kind": "a2a", "image": "ghcr.io/example/a2a:sha-1234567", "port": 8080, "cardPath": "/.well-known/agent-card.json",
"healthPath": "/healthz", "env": [{ "name": "LOG_LEVEL", "value": "info" }, { "name": "API_TOKEN", "secret": { "secret": "a2a-secrets", "key": "API_TOKEN" } }] }`:
`port`, `cardPath` and `healthPath` default to the CRD's values, and each variable is a plain `value` or a `secret`, never both. A model endpoint is `{ name, title,
baseUrl: { "value": "https://…" } | { "secret": { secret, key } }, apiKey: { secret, key }, models }`; a tool server is `{ name, title, url,
headers: { "Authorization": { prefix, secret: { secret, key } } }, tools, optional }`.

A coder may carry `references`: `{ from: "configMap", name, key }` or `{ from: "secret", secret: { secret, key } }`. The Secret form is a pick, so it needs the permission to pick and an offered key. A tool server may also carry `when: { keywords }` and `files`. `when` loads its tools on demand, so its name must be a group name, which `aap-domain` checks. `files` shares the files its tools return. An agent's own `when`, `files` or `optional` beside a `providerRef` is YAML only.

**A form mirrors the objects, including whether a field may be absent.** `description`, `audience`, `workers`, `prDraft`,
`opencodeModel`, `maxAccessTier` (K1: `plan`, `edits`, `auto` or `bypass`, at most the deployment's `defaults.maxAccessTier`, which is `auto` when unset; absent on the wire when absent), `runPodSizeClass` (D15a: a class of `GET /v1/info`'s `runPodSizeClasses`; absent means no run pods, and the wire form of a coder without them has no key, as it was before the field) and `image` are `Option`s because the objects' fields are: a form that wrote an absent field as an empty one would
change an object the person did not edit. The defaults of a *screen* (the audience `agent.use:<name>`, the OpenCode model "the same as
the model", `optional` on for a tool server) are the client's to fill in. `toolServers` is a **set** (the objects keep them by name);
its elements are named in errors by name, `toolServers[websearch]`, like `files[skills/x.md]` and `headers[Authorization]`.

**Shared objects.** `environment`, `securityProfile`, `toolUniverse` and `policy` name an object of the namespace, and are absent on the wire when unused. None goes with the inline form of what it stands for. The `Deployment` holds nothing a reference stands for (`without_referenced`). A replace that drops a name takes that part from the defaults (`replaced`). `validate_agent` needs the named objects in `Referents::with_reusable`.

## Secrets (AD-030)

There is **no type in this crate that can hold a secret's value**. Every secret in a form is a `SecretPick`: the name of a Secret and a key
of it, that the person chose among `GET /v1/secret-keys`. The objects made of a form hold it as the `{ name, key }` of an `aap-api`
`SecretKeyRef`. A write may name only an **offered** key: `validate_*` refuse any other, on the field that names it (`422`), and the message
names the offer label so that the person knows what to add to an ExternalSecret. A form that names a key needs `platform:secrets.pick`
(`names_a_secret()`).

**A Secret made with `dataFrom`** (an ExternalSecret that fetches everything a remote secret holds) has no key to list: `OfferedSecret.key` is `None` for it, and a form may name **any key
of valid syntax** in that Secret, typed by hand (§60a: "a key fetched with `dataFrom` is not listed and is typed by hand"): 1 to 253 letters, digits, `-`, `_` and `.`, not `.`, `..` or
a name that starts with `..`. A Secret that lists its keys takes only those. The message of a refusal says which of the two it is.

`tests/secrets.rs` holds it, under arbitrary input:

* at every object of every form, a member that could carry a value (`value`, `password`, `token`, …) is refused, and so is anything but
  `{ secret, key }` in every secret slot (a string, a number, `null`, an extra member);
* for arbitrary forms and defaults, **every string in the objects, and in their YAML, was given by the form, the deployment's part or
  the namespace, or is a constant of the schema**: the converters have no secret to add and add none; and every member named like a
  secret (`*SecretRef`, `privateKey…`) holds exactly `{ name, key }`;
* a secret's name and key go to the objects as that name and key, wherever a sentinel is in them.

## Free text that reaches the objects and the logs

A field that takes any text can carry a secret by mistake, and the forms cannot tell. What is restricted, and what is not:

* **A header's prefix** (`headers[H].prefix`) is an authentication scheme and **one space** (`Bearer `, `Basic `, `Token `: 1 to 32 letters, digits and `-`), or nothing. A person pastes a token where they are
  asked for a prefix, and the prefix is written to the object, shown in the export and logged; the secret is picked from the Secret keys. The inline form of an `AgentConfig` (and `aap-domain`) takes any
  prefix but one with `${`; the dashboard is stricter on purpose, and what it accepts the operator accepts. No message quotes a prefix.
* **An address** (`baseUrl.value`, the tool server's `url`) is refused with a user name, a password, a query or a fragment, and never quoted. **The path is not checked**: an address with a token in its path
  (`https://search.example/mcp/<token>`) is accepted, because the dashboard cannot tell a path from a secret. It reaches the object, the export and the logs. A server that wants a credential takes it in a header.
* The title, the description, the tags, the aliases and the files of a folder are free text by design, and are not checked for secrets.
* **`Debug`** of `BaseUrlForm` and of `ToolServerForm` hides the user name, password, query and fragment of the address (`https://***@host/path?***`), since a form is logged before it is validated.

## Not here

* The route-to-permission table and the status of each route are the router's ([D7a](../platform-api/src/routes.rs)); the constants are [`aap_api::permission`](../api/README.md).
* The Agents screen's rows (state, the first false condition, *In chat*) read the status, which is `aap-api`'s `AgentServiceStatus` over `Stored::status`.
* The run-pod size class of the Coder screen is `agent.runPodSizeClass` (D15a: `coder.runPods.sizeClass`); the classes there are come from `Defaults::run_pod_size_classes`, which the Platform API serves in `GET /v1/info`.
* Default values of a *screen* (see above) are the client's.

## Kept in the context repository

These sections of this page moved on 2026-12-03 to the private context repository, with the long form of the
architecture:

- Deployment defaults, and what the round trip does with them
- Which objects are a form, and which are YAML only
- Validation, and the form field of every error
- What editing a shared object does to its agents
- The image of an agent
- The YAML export
- Tests


The model endpoint form has `reasoning_wires` (alias to wire) and `reasoning_budgets` (alias to level to tokens) beside `reasoning`. `FolderSettings` has `max_access_tier`. `Defaults` has `max_agents_per_owner` (`maxAgentsPerOwner`, at least 1, absent is no limit), which the Platform API enforces and `Defaults::check` refuses at 0. `AgentForm` has `uploads_inline_max_bytes`, which an A2A image refuses. The `aap-api` README has the rules.
