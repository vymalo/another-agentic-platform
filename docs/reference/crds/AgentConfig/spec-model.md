# AgentConfig: `spec.model`, `spec.secretEnv`, `spec.security`, `spec.securityRef`, `spec.toolUniverseRef`, `spec.tools`

Part of the schema of [AgentConfig](../AgentConfig.md).

## `spec.model`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.model.apiKeySecretRef</code> | object | no | — | — | The Secret key that holds the API key (`MODEL_API_KEY`). With `baseUrl`, unless `endpointRef` is set. |
| <code>spec.model.apiKeySecretRef.key</code> | string | yes | — | minLength <code>1</code> | Key inside the Secret. |
| <code>spec.model.apiKeySecretRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the Secret. |
| <code>spec.model.auth</code> | string | no | — | one of <code>"key"</code>, <code>"injector"</code>, <code>"device"</code> | How the agent authenticates to the model gateway: the modes of adam's `model.auth` this platform builds (`leaf`, which needs a leaf source the platform does not give, is not one of them). |
| <code>spec.model.baseUrl</code> | object | no | — | rule: exactly one of baseUrl.value and baseUrl.secretRef | The endpoint (`MODEL_BASE_URL`): a value or a Secret key. With `apiKeySecretRef`, unless `endpointRef` is set. |
| <code>spec.model.baseUrl.secretRef</code> | object | no | — | — | The Secret key that holds the URL. |
| <code>spec.model.baseUrl.secretRef.key</code> | string | yes | — | minLength <code>1</code> | Key inside the Secret. |
| <code>spec.model.baseUrl.secretRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the Secret. |
| <code>spec.model.baseUrl.value</code> | string | no | — | — | The URL. |
| <code>spec.model.contextWindow</code> | integer | no | — | format <code>int64</code>; minimum <code>1</code>; maximum <code>9007199254740991</code> | The context window of the model `model` names, in tokens (`DEFAULT_MODEL_CONTEXT_WINDOW`): what each usage report of a call on that alias says as its window, so a screen shows how full the context is. Unset: reports carry no window. |
| <code>spec.model.echoReasoning</code> | string | no | — | one of <code>"reasoning_content"</code>, <code>"reasoning"</code> | The member a model's earlier reasoning is sent back under. |
| <code>spec.model.endpointRef</code> | object | no | — | — | A `ModelEndpoint` of the same namespace that holds the address and the key (AD-029). Exclusive with `baseUrl` and `apiKeySecretRef`. The operator reads the endpoint into the same variables the inline form gives (§60a), so an edit of the endpoint rolls every a… |
| <code>spec.model.endpointRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the referenced object. |
| <code>spec.model.extraBody</code> | object | no | — | maxProperties <code>64</code> | A JSON object merged into every chat-completions request (`MODEL_EXTRA_BODY`), to make a gateway or a model emit its reasoning, for example `{reasoning_effort: medium}`. Not a secret: it shows in the pod's environment. It may not set `model`, `messages`, `too… |
| <code>spec.model.inputModalities</code> | array of string | no | — | minItems <code>1</code>; maxItems <code>2</code> | What the model `model` names can read (`MODEL_INPUT_MODALITIES`): `text`, or `text` and `image`. With `image` an image the person sends or a tool returns reaches the model. Unset: adam's own default (text only). The operator writes `text` or `text,image`, wha… |
| <code>spec.model.model</code> | string | yes | — | minLength <code>1</code> | The model alias (`MODEL`). |
| <code>spec.model.oauth</code> | object | no | — | — | The sign-in of `auth: device`: the OAuth 2.0 issuer, the public client and the scope (`model.oauth` of adam's configuration file). Needed by `auth: device` and refused with any other. **There is no secret in it**: the client is a public one, and the code the … |
| <code>spec.model.oauth.clientId</code> | string | yes | — | minLength <code>1</code>; maxLength <code>512</code>; matches <code>^[!-~]+$</code> | The public client the issuer knows the agent as (`model.oauth.clientId`). Not a secret. |
| <code>spec.model.oauth.issuer</code> | string | yes | — | minLength <code>1</code>; maxLength <code>2048</code> | The issuer (`model.oauth.issuer`): `https`, or `http` on a loopback address. Its `/.well-known/openid-configuration` names the device and token endpoints, which must be on its origin. |
| <code>spec.model.oauth.scope</code> | string | no | — | minLength <code>1</code>; maxLength <code>512</code>; matches <code>^[!-~]+( [!-~]+)*$</code> | The scope asked for (`model.oauth.scope`), words joined by single spaces. Unset: adam's own default (`offline_access`). |
| <code>spec.model.promptCacheKey</code> | string | no | — | one of <code>"off"</code>, <code>"conversation"</code> | Whether a request carries a prompt cache key (`MODEL_PROMPT_CACHE_KEY`). |
| <code>spec.model.reasoningEffort</code> | string | no | — | one of <code>"none"</code>, <code>"minimal"</code>, <code>"low"</code>, <code>"medium"</code>, <code>"high"</code>, <code>"xhigh"</code>, <code>"max"</code> | A reasoning effort a gateway accepts (ADR 0063): the vocabulary of a model profile's `reasoningEfforts`, the seven levels the gateway's probe observed. **`none` is a level of its own**: some models reason unless it is sent, and for the others "off" is the abs… |
| <code>spec.model.wire</code> | string | no | — | one of <code>"responses"</code>, <code>"chat"</code> | The wire protocol of the model gateway: the closed set adam builds in (adam-rs `MODEL_WIRE`, the file key `model.wire`, default `responses`). The source read is in AD-083. |

## `spec.secretEnv`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.secretEnv[].name</code> | string | yes | — | minLength <code>1</code> | The variable's name. |
| <code>spec.secretEnv[].secretRef</code> | object | yes | — | — | The Secret key that holds the value. |
| <code>spec.secretEnv[].secretRef.key</code> | string | yes | — | minLength <code>1</code> | Key inside the Secret. |
| <code>spec.secretEnv[].secretRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the Secret. |

## `spec.security`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.security.fsGroup</code> | integer | no | — | format <code>int64</code>; minimum <code>1</code> | `fsGroup`. Unset: 10001. |
| <code>spec.security.fsGroupChangePolicy</code> | string | no | — | one of <code>"OnRootMismatch"</code>, <code>"Always"</code> | `fsGroupChangePolicy` of a pod. |
| <code>spec.security.runAsGroup</code> | integer | no | — | format <code>int64</code>; minimum <code>1</code> | `runAsGroup`. Unset: 10001. |
| <code>spec.security.runAsUser</code> | integer | no | — | format <code>int64</code>; minimum <code>1</code> | `runAsUser`. Unset: 10001, the adam image's user. |

## `spec.securityRef`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.securityRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the referenced object. |

## `spec.toolUniverseRef`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.toolUniverseRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the referenced object. |

## `spec.tools`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.tools.allowInsecureHttp</code> | boolean | no | <code>false</code> | — | Allow a plain `http://` MCP server on another machine (`MCP_ALLOW_INSECURE`). Never automatic. |
| <code>spec.tools.githubMcp</code> | object | no | — | — | The read-only GitHub MCP server, as a native sidecar. |
| <code>spec.tools.githubMcp.host</code> | string | no | — | — | `GITHUB_HOST` of the sidecar, for GitHub Enterprise. Empty or unset: github.com. |
| <code>spec.tools.githubMcp.port</code> | integer | no | <code>8082</code> | format <code>int32</code>; minimum <code>1</code>; maximum <code>65535</code> | Its loopback port. Checked again by the reconciler. |
| <code>spec.tools.githubMcp.sidecar</code> | boolean | no | <code>true</code> | — | Run the sidecar. |
| <code>spec.tools.mcpServers</code> | map of object | no | <code>{}</code> | maxProperties <code>32</code> | Extra MCP servers, by name, at most 32 (the bound lets an API server price the CEL rules of a server). Written to a ConfigMap that holds `${VAR}` references only. |
| <code>spec.tools.mcpServers{}</code> | object | no | — | rule: mcpServers.providerRef is exclusive with url and headers; rule: an MCP server needs a url, or a providerRef | One extra MCP server: a `ToolProvider` by name (`providerRef`), or the URL and headers inline, never both. |
| <code>spec.tools.mcpServers{}.files</code> | boolean | no | <code>false</code> | — | Share the images, audio clips and blobs the server's tools return with the person as files of the run, instead of describing them to the model (`files: true` of adam-rs `mcp.json`). Beside a `providerRef` the provider has a `files` of its own, and the files a… |
| <code>spec.tools.mcpServers{}.headers</code> | map of object | no | <code>{}</code> | — | Request headers, by header name. Each value is a Secret key. Not with `providerRef`. |
| <code>spec.tools.mcpServers{}.headers{}</code> | object | no | — | — | A header whose value is a Secret key. |
| <code>spec.tools.mcpServers{}.headers{}.prefix</code> | string | no | — | — | Plain text put in front of the secret, e.g. `Bearer `. |
| <code>spec.tools.mcpServers{}.headers{}.secretRef</code> | object | yes | — | — | The Secret key that holds the value. It is named by the variable that carries it. |
| <code>spec.tools.mcpServers{}.headers{}.secretRef.key</code> | string | yes | — | minLength <code>1</code> | Key inside the Secret. |
| <code>spec.tools.mcpServers{}.headers{}.secretRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the Secret. |
| <code>spec.tools.mcpServers{}.optional</code> | boolean | no | <code>false</code> | — | The agent starts without it when it is unreachable. Beside a `providerRef` the provider has an `optional` of its own, and the server is optional when either says so. |
| <code>spec.tools.mcpServers{}.providerRef</code> | object | no | — | — | A `ToolProvider` of the same namespace that holds the URL and the headers (AD-029). Exclusive with `url` and `headers`. The operator reads the provider into the same entry of the extra MCP file the inline form gives (§60a), so an edit of the provider rolls ev… |
| <code>spec.tools.mcpServers{}.providerRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the referenced object. |
| <code>spec.tools.mcpServers{}.requireApproval</code> | array of string | no | — | maxItems <code>32</code> | The tools of the server that wait for the person's yes before each call (`APPROVAL_TOOLS` of adam-rs, `approvals/v1`), at most 32: a tool's own name (`send`), or its start and a `*` (`send_*`, or `*` for every tool). Beside a `providerRef` the provider has a … |
| <code>spec.tools.mcpServers{}.url</code> | string | no | — | — | Its `http` or `https` URL, with no user name, password or `${…}` in it (checked by the reconciler). Required unless `providerRef` is set. |
| <code>spec.tools.mcpServers{}.when</code> | object | no | — | — | Load the server on demand: its tools are offered only to a run whose task mentions one of the keywords, and the model loads them otherwise with the loader tool `load__group__<server>` (adam-rs ADR 0066). The server's name becomes the group's name, so it is lo… |
| <code>spec.tools.mcpServers{}.when.keywords</code> | array of string | yes | — | minItems <code>1</code>; maxItems <code>16</code> | The words, any one of which in the run's task (ignoring case) loads the server's tools: 1 to 16, each 1 to 64 characters with no control character (checked by the reconciler). |
