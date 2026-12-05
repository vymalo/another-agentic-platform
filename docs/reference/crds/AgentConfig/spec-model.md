# AgentConfig: `spec.model`, `spec.security`, `spec.tools`

Part of the schema of [AgentConfig](../AgentConfig.md).

## `spec.model`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.model.apiKeySecretRef</code> | object | no | — | — | The Secret key that holds the API key (`MODEL_API_KEY`). With `baseUrl`, unless `endpointRef` is set. |
| <code>spec.model.apiKeySecretRef.key</code> | string | yes | — | minLength <code>1</code> | Key inside the Secret. |
| <code>spec.model.apiKeySecretRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the Secret. |
| <code>spec.model.auth</code> | string | no | — | one of <code>"key"</code>, <code>"injector"</code> | How the agent authenticates to the model gateway: the modes of adam's `model.auth` this platform builds (`device` is not one of them). |
| <code>spec.model.baseUrl</code> | object | no | — | rule: exactly one of baseUrl.value and baseUrl.secretRef | The endpoint (`MODEL_BASE_URL`): a value or a Secret key. With `apiKeySecretRef`, unless `endpointRef` is set. |
| <code>spec.model.baseUrl.secretRef</code> | object | no | — | — | The Secret key that holds the URL. |
| <code>spec.model.baseUrl.secretRef.key</code> | string | yes | — | minLength <code>1</code> | Key inside the Secret. |
| <code>spec.model.baseUrl.secretRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the Secret. |
| <code>spec.model.baseUrl.value</code> | string | no | — | — | The URL. |
| <code>spec.model.contextWindow</code> | integer | no | — | format <code>int64</code>; minimum <code>1</code>; maximum <code>9007199254740991</code> | The context window of the model `model` names, in tokens (`MODEL_CONTEXT_WINDOW`): what each usage report of a call on that alias says as its window, so a screen shows how full the context is. Unset: reports carry no window. |
| <code>spec.model.echoReasoning</code> | string | no | — | one of <code>"reasoning_content"</code>, <code>"reasoning"</code> | The member a model's earlier reasoning is sent back under. |
| <code>spec.model.endpointRef</code> | object | no | — | — | A `ModelEndpoint` of the same namespace that holds the address and the key (AD-029). Exclusive with `baseUrl` and `apiKeySecretRef`. The operator reads the endpoint into the same variables the inline form gives (§60a), so an edit of the endpoint rolls every a… |
| <code>spec.model.endpointRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the referenced object. |
| <code>spec.model.extraBody</code> | object | no | — | maxProperties <code>64</code> | A JSON object merged into every chat-completions request (`MODEL_EXTRA_BODY`), to make a gateway or a model emit its reasoning, for example `{reasoning_effort: medium}`. Not a secret: it shows in the pod's environment. It may not set `model`, `messages`, `too… |
| <code>spec.model.model</code> | string | yes | — | minLength <code>1</code> | The model alias (`MODEL`). |
| <code>spec.model.reasoningEffort</code> | string | no | — | one of <code>"none"</code>, <code>"minimal"</code>, <code>"low"</code>, <code>"medium"</code>, <code>"high"</code>, <code>"xhigh"</code>, <code>"max"</code> | A reasoning effort a gateway accepts (ADR 0063): the vocabulary of a model profile's `reasoningEfforts`, the seven levels the gateway's probe observed. **`none` is a level of its own**: some models reason unless it is sent, and for the others "off" is the abs… |
| <code>spec.model.wire</code> | string | no | — | one of <code>"responses"</code>, <code>"chat"</code> | The wire protocol of the model gateway: the closed set adam builds in (adam-rs `MODEL_WIRE`, the file key `model.wire`, default `responses`). The source read is in AD-083. |

## `spec.security`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.security.fsGroup</code> | integer | no | — | format <code>int64</code>; minimum <code>1</code> | `fsGroup`. Unset: 10001. |
| <code>spec.security.fsGroupChangePolicy</code> | string | no | — | one of <code>"OnRootMismatch"</code>, <code>"Always"</code> | `fsGroupChangePolicy` of a pod. |
| <code>spec.security.runAsGroup</code> | integer | no | — | format <code>int64</code>; minimum <code>1</code> | `runAsGroup`. Unset: 10001. |
| <code>spec.security.runAsUser</code> | integer | no | — | format <code>int64</code>; minimum <code>1</code> | `runAsUser`. Unset: 10001, the adam image's user. |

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
| <code>spec.tools.mcpServers{}.url</code> | string | no | — | — | Its `http` or `https` URL, with no user name, password or `${…}` in it (checked by the reconciler). Required unless `providerRef` is set. |
| <code>spec.tools.mcpServers{}.when</code> | object | no | — | — | Load the server on demand: its tools are offered only to a run whose task mentions one of the keywords, and the model loads them otherwise with the loader tool `load__group__<server>` (adam-rs ADR 0066). The server's name becomes the group's name, so it is lo… |
| <code>spec.tools.mcpServers{}.when.keywords</code> | array of string | yes | — | minItems <code>1</code>; maxItems <code>16</code> | The words, any one of which in the run's task (ignoring case) loads the server's tools: 1 to 16, each 1 to 64 characters with no control character (checked by the reconciler). |
