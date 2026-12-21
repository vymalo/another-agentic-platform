---
sidebarTitle: "AgentEnvironment"
---

# AgentEnvironment

The image, resources, cache, volumes and audience tokens of an agent's pods, set once and named by the AgentConfigs that use them (spec.environmentRef).

The object is `agents.vymalo.com/v1alpha1`, namespaced, kind `AgentEnvironment`, plural `agentenvironments`. `spec` is required. The table is the whole schema, one row per field path: `[]` is an array's element, `{}` a map's value. A Kubernetes type's own fields are included, because the CRD admits them.

## `spec`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.audienceTokens</code> | array of object | no | — | maxItems <code>8</code> | Projected service-account tokens, at most 8 (AD-063). The pod runs as a ServiceAccount named like the AgentConfig that uses this environment, which you create. |
| <code>spec.audienceTokens[].audience</code> | string | yes | — | minLength <code>1</code>; maxLength <code>256</code>; matches <code>^[^ \\t\\n\\x0b\\f\\r]([\\s\\S]*[^ \\t\\n\\x0b\\f\\r])?$</code> | The audience the token is projected for: the issuer's, never the API server's. At most 256 bytes, with no white space at either end. |
| <code>spec.audienceTokens[].expirationSeconds</code> | integer | yes | — | format <code>uint32</code>; minimum <code>600</code>; maximum <code>86400</code> | Its lifetime in seconds, 600 to 86400. The kubelet renews it while the pod runs. |
| <code>spec.audienceTokens[].mountPath</code> | string | yes | — | minLength <code>1</code> | The directory the token's file `token` is mounted in. An absolute path. |
| <code>spec.audienceTokens[].name</code> | string | yes | — | minLength <code>1</code>; maxLength <code>63</code> | The volume's name: a DNS label, unique among the volumes and tokens of the environment. |
| <code>spec.cache</code> | object | no | — | — | The shared package cache: a claim you manage, mounted at `/cache`. |
| <code>spec.cache.existingClaim</code> | string | yes | — | minLength <code>1</code> | The name of a PersistentVolumeClaim in the service's namespace, `ReadWriteMany`, that you manage and whose root is writable by uid and gid 10001. The operator creates and deletes nothing; a missing claim keeps the pod `Pending`. |
| <code>spec.image</code> | object | no | — | — | The image. Absent: the operator's default agent image, as for an inline environment. |
| <code>spec.image.ref</code> | string | yes | — | minLength <code>1</code> | The reference: a tag, or a tag and a digest. |
| <code>spec.resources</code> | object | no | — | — | CPU and memory of the agent container. |
| <code>spec.resources.claims</code> | array of object | no | — | — | Claims lists the names of resources, defined in spec.resourceClaims, that are used by this container. This is an alpha field and requires enabling the DynamicResourceAllocation feature gate. This field is immutable. It can only be set for containers. |
| <code>spec.resources.claims[].name</code> | string | yes | — | — | Name must match the name of one entry in pod.spec.resourceClaims of the Pod where this field is used. It makes that resource available inside a container. |
| <code>spec.resources.claims[].request</code> | string | no | — | — | Request is the name chosen for a request in the referenced claim. If empty, everything from the claim is made available, otherwise only the result of this request. |
| <code>spec.resources.limits</code> | map of — | no | — | — | Limits describes the maximum amount of compute resources allowed. More info: https://kubernetes.io/docs/concepts/configuration/manage-resources-containers/ |
| <code>spec.resources.requests</code> | map of — | no | — | — | Requests describes the minimum amount of compute resources required. If Requests is omitted for a container, it defaults to Limits if that is explicitly specified, otherwise to an implementation-defined value. Requests cannot exceed Limits. More info: https:/… |
| <code>spec.terminationGracePeriodSeconds</code> | integer | no | — | format <code>int64</code>; minimum <code>0</code> | The pod's `terminationGracePeriodSeconds`. |
| <code>spec.volumes</code> | array of object | no | <code>[]</code> | maxItems <code>16</code> | Volumes, at most 16. None: the operator renders a Deployment. |
| <code>spec.volumes[].mountPath</code> | string | yes | — | minLength <code>1</code> | Where it is mounted. |
| <code>spec.volumes[].name</code> | string | yes | — | minLength <code>1</code>; maxLength <code>63</code> | The volume's name; the claim template of a StatefulSet is named after it. |
| <code>spec.volumes[].scope</code> | string | yes | — | one of <code>"run"</code>, <code>"agent"</code>, <code>"project"</code> | Who shares the volume. v0 uses `agent`; the reconciler refuses the others. |
| <code>spec.volumes[].source</code> | object | yes | — | — | What backs it. |
| <code>spec.volumes[].source.persistent</code> | object | yes | — | — | A persistent volume claim. |
| <code>spec.volumes[].source.persistent.perReplica</code> | boolean | no | <code>false</code> | — | One claim per replica (a StatefulSet's `volumeClaimTemplate`), or a single shared claim. |
| <code>spec.volumes[].source.persistent.size</code> | — | yes | — | — | Requested size, e.g. `20Gi`. |
| <code>spec.volumes[].source.persistent.storageClass</code> | string | no | — | — | Storage class. Unset: the cluster's default. |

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
