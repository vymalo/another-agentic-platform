---
sidebarTitle: "ToolUniverse"
---

# ToolUniverse

A named set of tools, set once and built from other sets by extends (AD-089). It has the shape of AgentConfig.spec.tools, plus extends and a per-server include.

The object is `agents.vymalo.com/v1alpha1`, namespaced, kind `ToolUniverse`, plural `tooluniverses`. `spec` is required. The table is the whole schema, one row per field path: `[]` is an array's element, `{}` a map's value. A Kubernetes type's own fields are included, because the CRD admits them.

## `spec`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.allowInsecureHttp</code> | boolean | no | <code>false</code> | — | Allow a plain `http://` MCP server on another machine. Read only from the universe a config names, never from a parent: a parent must not widen what the agents of its children may reach. |
| <code>spec.extends</code> | array of object | no | <code>[]</code> | maxItems <code>8</code> | The universes this one builds on, at most 8, in order. A later one wins over an earlier one, and this universe's own entries win over all of them. The chain is at most 4 deep and 16 universes in all; a cycle makes the config that reaches it `ConfigInvalid`. |
| <code>spec.extends[].name</code> | string | yes | — | minLength <code>1</code>; maxLength <code>253</code> | Name of the universe. |
| <code>spec.githubMcp</code> | object | no | — | — | The read-only GitHub MCP server, as a native sidecar. When set, it replaces the one a parent set. |
| <code>spec.githubMcp.host</code> | string | no | — | — | `GITHUB_HOST` of the sidecar, for GitHub Enterprise. Empty or unset: github.com. |
| <code>spec.githubMcp.port</code> | integer | no | <code>8082</code> | format <code>int32</code>; minimum <code>1</code>; maximum <code>65535</code> | Its loopback port. Checked again by the reconciler. |
| <code>spec.githubMcp.sidecar</code> | boolean | no | <code>true</code> | — | Run the sidecar. |
| <code>spec.mcpServers</code> | map of object | no | <code>{}</code> | maxProperties <code>32</code> | MCP servers, by name, at most 32. An entry replaces a parent's entry of the same name as a whole. |
| <code>spec.mcpServers{}</code> | object | no | — | rule: a universe's mcpServers entry: providerRef is exclusive with url and headers; rule: a universe's mcpServers entry needs a url, or a providerRef; rule: a universe's mcpServers entry: include needs a providerRef | One MCP server of a universe: the shape of an inline `mcpServers` entry, plus `include`. |
| <code>spec.mcpServers{}.files</code> | boolean | no | <code>false</code> | — | Share the files its tools return with the person, as an inline server's `files`. |
| <code>spec.mcpServers{}.headers</code> | map of object | no | <code>{}</code> | — | Request headers, by header name. Each value is a Secret key. Not with `providerRef`. |
| <code>spec.mcpServers{}.headers{}</code> | object | no | — | — | A header whose value is a Secret key. |
| <code>spec.mcpServers{}.headers{}.prefix</code> | string | no | — | — | Plain text put in front of the secret, e.g. `Bearer `. |
| <code>spec.mcpServers{}.headers{}.secretRef</code> | object | yes | — | — | The Secret key that holds the value. It is named by the variable that carries it. |
| <code>spec.mcpServers{}.headers{}.secretRef.key</code> | string | yes | — | minLength <code>1</code> | Key inside the Secret. |
| <code>spec.mcpServers{}.headers{}.secretRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the Secret. |
| <code>spec.mcpServers{}.include</code> | array of string | no | <code>[]</code> | maxItems <code>32</code> | The tools of the provider this universe offers, at most 32. The agent may call the provider's own tools that are also listed here; the provider's empty list means every tool, so then this list is the whole allow-list. A name the provider does not list is an i… |
| <code>spec.mcpServers{}.optional</code> | boolean | no | <code>false</code> | — | The agent starts without it when it is unreachable. |
| <code>spec.mcpServers{}.providerRef</code> | object | no | — | — | A `ToolProvider` of the same namespace. Exclusive with `url` and `headers`. |
| <code>spec.mcpServers{}.providerRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the referenced object. |
| <code>spec.mcpServers{}.requireApproval</code> | array of string | no | — | maxItems <code>32</code> | The tools that wait for the person's yes, as an inline server's `requireApproval`. |
| <code>spec.mcpServers{}.url</code> | string | no | — | — | Its `http` or `https` URL, as an inline server's. Required unless `providerRef` is set. |
| <code>spec.mcpServers{}.when</code> | object | no | — | — | Load the server on demand, as an inline server's `when`. |
| <code>spec.mcpServers{}.when.keywords</code> | array of string | yes | — | minItems <code>1</code>; maxItems <code>16</code> | The words, any one of which in the run's task (ignoring case) loads the server's tools: 1 to 16, each 1 to 64 characters with no control character (checked by the reconciler). |

::: in-depth The status the operator writes

Only the operator writes `status`; an object a person applies carries none. It is here because `kubectl get -o yaml` shows it.

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>status.conditions</code> | array of object | no | <code>[]</code> | — | `Accepted`, `InUse` and `AgentsReady`; on a `ToolProvider` the deployment probes, also `Reachable` (K3b); on an accepted `ToolUniverse`, also `ToolsResolved`, which informs and gates nothing (AD-089). |
| <code>status.conditions[].lastTransitionTime</code> | string | yes | — | format <code>date-time</code> | lastTransitionTime is the last time the condition transitioned from one status to another. This should be when the underlying condition changed. If that is not known, then using the time when the API field changed is acceptable. |
| <code>status.conditions[].message</code> | string | yes | — | — | message is a human readable message indicating details about the transition. This may be an empty string. |
| <code>status.conditions[].observedGeneration</code> | integer | no | — | format <code>int64</code> | observedGeneration represents the .metadata.generation that the condition was set based upon. For instance, if .metadata.generation is currently 12, but the .status.conditions[x].observedGeneration is 9, the condition is out of date with respect to the curren… |
| <code>status.conditions[].reason</code> | string | yes | — | — | reason contains a programmatic identifier indicating the reason for the condition's last transition. Producers of specific condition types may define expected values and meanings for this field, and whether the values are considered a guaranteed API. The valu… |
| <code>status.conditions[].status</code> | string | yes | — | — | status of the condition, one of True, False, Unknown. |
| <code>status.conditions[].type</code> | string | yes | — | — | type of condition in CamelCase or in foo.example.com/CamelCase. |
| <code>status.observedGeneration</code> | integer | no | — | format <code>int64</code> | The `metadata.generation` the controller last judged. |
| <code>status.probe</code> | object | no | — | — | The MCP server's tools, on a `ToolProvider` the deployment probes (K3b, AD-053). Absent when probing is off, or when the object was not probed (invalid, a header is needed, or the server is unreachable). The reachability is the `Reachable` condition; **no too… |
| <code>status.probe.incomplete</code> | boolean | no | — | — | The server still named a `nextCursor` after the operator read its five pages: there may be more tools than those listed, so the count is a lower bound (absent when false). |
| <code>status.probe.tools</code> | array of string | no | <code>[]</code> | — | The tool names the server listed, sorted, each once, **at most 64** (the operator's bound: the schema has none, because only the operator writes it): the rest are counted in `toolsMore`. |
| <code>status.probe.toolsMore</code> | integer | no | — | format <code>int32</code> | How many tool names are not in `tools` (absent when there are at most 64). |
| <code>status.usedBy</code> | array of string | no | <code>[]</code> | — | The `AgentService`s of the namespace that run a config naming this object, sorted, each once, **at most [`MAX_USED_BY`]** (the operator's bound: the schema has none, because only the operator writes it): the rest are counted in `usedByMore`. |
| <code>status.usedByMore</code> | integer | no | — | format <code>int32</code> | How many users are not in `usedBy` (absent when there are at most [`MAX_USED_BY`]). |

:::

The CRD itself, with every description whole, is [`deploy/crds/agents.vymalo.com.yaml`](https://github.com/vymalo/another-agentic-platform/blob/main/deploy/crds/agents.vymalo.com.yaml).
