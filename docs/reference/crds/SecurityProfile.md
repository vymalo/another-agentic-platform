---
sidebarTitle: "SecurityProfile"
---

# SecurityProfile

The pod security context of an agent, set once and named by the AgentConfigs that share it. The operator's fixed hardening can be restated here, never loosened.

The object is `agents.vymalo.com/v1alpha1`, namespaced, kind `SecurityProfile`, plural `securityprofiles`. `spec` is required. The table is the whole schema, one row per field path: `[]` is an array's element, `{}` a map's value. A Kubernetes type's own fields are included, because the CRD admits them.

## `spec`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.capabilities</code> | object | no | — | — | The container's capabilities. The operator always drops all of them. |
| <code>spec.capabilities.add</code> | array of string | no | <code>[]</code> | maxItems <code>8</code>; rule: SecurityProfile capabilities.add must be empty: an agent never gains a capability | No capability is ever added: the list must be empty. |
| <code>spec.capabilities.drop</code> | array of string | no | <code>[]</code> | maxItems <code>1</code>; rule: SecurityProfile capabilities.drop can only be [ALL] | Only `[ALL]`, or nothing, is accepted. |
| <code>spec.filesystem</code> | object | no | — | — | What the pod may mount from the node. |
| <code>spec.filesystem.allowHostPath</code> | boolean | no | <code>false</code> | rule: SecurityProfile filesystem.allowHostPath can only be false: an agent never mounts the node's files | A `hostPath` volume. Never allowed; only `false` is accepted. |
| <code>spec.fsGroup</code> | integer | no | — | format <code>int64</code>; minimum <code>1</code> | `fsGroup`. Unset: 10001. |
| <code>spec.fsGroupChangePolicy</code> | string | no | — | one of <code>"OnRootMismatch"</code>, <code>"Always"</code> | `fsGroupChangePolicy` of a pod. |
| <code>spec.hostNetwork</code> | boolean | no | — | rule: SecurityProfile hostNetwork can only be false: an agent never shares the host network | The host's network namespace. The operator never shares it; only `false` is accepted. |
| <code>spec.hostPID</code> | boolean | no | — | rule: SecurityProfile hostPID can only be false: an agent never shares the host process namespace | The host's process namespace. The operator never shares it; only `false` is accepted. |
| <code>spec.images</code> | object | no | — | — | What images the agents may run. |
| <code>spec.images.requireDigest</code> | boolean | no | <code>false</code> | — | Refuse an agent whose image reference has no `@sha256:` digest: the agent image, and the images of the sidecars the operator renders from the config. Off by default. |
| <code>spec.networking</code> | object | no | — | — | What the pod may reach. |
| <code>spec.networking.defaultEgress</code> | string | no | <code>"allow"</code> | one of <code>"allow"</code>, <code>"deny"</code>; rule: SecurityProfile networking.defaultEgress deny is refused: egress allow-lists are not built yet | `allow`: the agent's NetworkPolicy limits what reaches it and nothing it reaches. `deny` is refused until egress allow-lists exist: a profile must not say one thing and do another. |
| <code>spec.privileged</code> | boolean | no | — | rule: SecurityProfile privileged can only be false: an agent never runs privileged | A privileged container. The operator never sets it; only `false` is accepted. |
| <code>spec.runAsGroup</code> | integer | no | — | format <code>int64</code>; minimum <code>1</code> | `runAsGroup`. Unset: 10001. |
| <code>spec.runAsNonRoot</code> | boolean | no | — | rule: SecurityProfile runAsNonRoot can only be true: the operator always runs agents as a non-root user | The pod runs as a non-root user. The operator always sets it; only `true` is accepted. |
| <code>spec.runAsUser</code> | integer | no | — | format <code>int64</code>; minimum <code>1</code> | `runAsUser`. Unset: 10001, the adam image's user. |
| <code>spec.title</code> | string | yes | — | minLength <code>1</code>; maxLength <code>128</code> | What the dashboard shows. 1 to 128 characters. |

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
