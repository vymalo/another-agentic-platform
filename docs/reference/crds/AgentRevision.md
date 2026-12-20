---
sidebarTitle: "AgentRevision"
---

# AgentRevision

An immutable snapshot of one revision of a released service, written by the operator when the revision is made. Named <service>-r<n>.

The object is `agents.vymalo.com/v1alpha1`, namespaced, kind `AgentRevision`, plural `agentrevisions`. `spec` is required. The table is the whole schema, one row per field path: `[]` is an array's element, `{}` a map's value. A Kubernetes type's own fields are included, because the CRD admits them.

## `spec`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.config</code> | object | yes | — | — | The `AgentConfig` spec the revision ran, with every reference read: the model endpoint, the tool providers and the default image are in it as values. The operator checks it by reading it as an `AgentConfig` spec; the schema does not repeat that one, so this C… |
| <code>spec.number</code> | integer | yes | — | format <code>uint32</code>; minimum <code>1</code>; rule: an AgentRevision is immutable: its spec cannot change | `n` of `<service>-r<n>`, from 1. The service's own count: a number is never given twice. |
| <code>spec.resolved</code> | object | yes | — | rule: an AgentRevision is immutable: its spec cannot change | What the revision resolved to when it was made. |
| <code>spec.resolved.digest</code> | string | yes | — | minLength <code>71</code>; maxLength <code>71</code> | `sha256:<hex>` of the resolved runtime: the `digest` of this revision in `AgentService.status.revisions`. |
| <code>spec.resolved.environmentDigest</code> | string | yes | — | minLength <code>71</code>; maxLength <code>71</code> | `sha256:<hex>` of the canonical JSON of the config's environment, after its reference was read. |
| <code>spec.resolved.harness</code> | object | yes | — | — | The harness type of the config. |
| <code>spec.resolved.harness.binary</code> | string | no | — | one of <code>"adam-agent"</code> | The binary of the adam-rs image, as a config names it. The image has one binary, `adam-agent`, since adam-rs v0.18 (ADR 0109). The earlier `adam-coder` is gone (PLAT-3: a hard cutover, nothing runs in production): the coder is `adam-agent` over `agent.embedde… |
| <code>spec.resolved.harness.type</code> | string | yes | — | one of <code>"adam-rs"</code>, <code>"a2a"</code> | `adam-rs` or `a2a`. |
| <code>spec.resolved.image</code> | string | no | — | maxLength <code>512</code> | The agent image the revision ran. Absent for none (an image the harness names itself is here too). |
| <code>spec.resolved.modelProfiles</code> | string | no | — | maxLength <code>65536</code> | The text of the model's profile file (JSON), when the `ModelEndpoint` the model was read from gave the model a reasoning wire. Like the allow-lists, it is read from an object the config no longer names, so it is kept beside the config. |
| <code>spec.resolved.providerTools</code> | map of array of string | no | — | maxProperties <code>32</code> | The tools each MCP server of the config may offer, by server name, as the `ToolProvider` it was read from allowed them (`mcp.tools`). A provider's allow-list has no field in an inline server, so it is kept beside the config. A server with no entry offers ever… |
| <code>spec.resolved.securityDigest</code> | string | yes | — | minLength <code>71</code>; maxLength <code>71</code> | The same, for the security block. |
| <code>spec.resolved.toolsDigest</code> | string | yes | — | minLength <code>71</code>; maxLength <code>71</code> | The same, for the tools. |
| <code>spec.serviceRef</code> | object | yes | — | rule: an AgentRevision is immutable: its spec cannot change | The service this is a revision of. |
| <code>spec.serviceRef.name</code> | string | yes | — | minLength <code>1</code>; maxLength <code>63</code> |  |
| <code>spec.source</code> | object | yes | — | rule: an AgentRevision is immutable: its spec cannot change | Where the revision came from. |
| <code>spec.source.configRef</code> | object | yes | — | — | The `AgentConfig` a release channel named when the revision was made. It may have changed or gone since. |
| <code>spec.source.configRef.name</code> | string | yes | — | minLength <code>1</code>; maxLength <code>253</code> |  |
| <code>spec.source.generation</code> | integer | no | — | format <code>int64</code> | That config's `metadata.generation` then, when the operator knew it. |

::: in-depth The status the operator writes

Only the operator writes `status`; an object a person applies carries none. It is here because `kubectl get -o yaml` shows it.

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>status.conditions</code> | array of object | no | <code>[]</code> | — | `Reproducible`: whether resolving `spec.config` now gives `spec.resolved.digest`. `False` is expected after the deployment's own settings changed (the run pod classes, for one); it is a fact, never a refusal. |
| <code>status.conditions[].lastTransitionTime</code> | string | yes | — | format <code>date-time</code> | lastTransitionTime is the last time the condition transitioned from one status to another. This should be when the underlying condition changed. If that is not known, then using the time when the API field changed is acceptable. |
| <code>status.conditions[].message</code> | string | yes | — | — | message is a human readable message indicating details about the transition. This may be an empty string. |
| <code>status.conditions[].observedGeneration</code> | integer | no | — | format <code>int64</code> | observedGeneration represents the .metadata.generation that the condition was set based upon. For instance, if .metadata.generation is currently 12, but the .status.conditions[x].observedGeneration is 9, the condition is out of date with respect to the curren… |
| <code>status.conditions[].reason</code> | string | yes | — | — | reason contains a programmatic identifier indicating the reason for the condition's last transition. Producers of specific condition types may define expected values and meanings for this field, and whether the values are considered a guaranteed API. The valu… |
| <code>status.conditions[].status</code> | string | yes | — | — | status of the condition, one of True, False, Unknown. |
| <code>status.conditions[].type</code> | string | yes | — | — | type of condition in CamelCase or in foo.example.com/CamelCase. |

:::

The CRD itself, with every description whole, is [`deploy/crds/agents.vymalo.com.yaml`](https://github.com/vymalo/another-agentic-platform/blob/main/deploy/crds/agents.vymalo.com.yaml).
