---
sidebarTitle: "AgentService"
---

# AgentService

A durable, addressable adam-rs agent service. It names an AgentConfig and the operator makes the workload, Service, NetworkPolicy and storage for it.

The object is `agents.vymalo.com/v1alpha1`, namespaced, kind `AgentService`, plural `agentservices`. `spec` is required. The tables of this page and of the pages it lists are the whole schema, one row per field path: `[]` is an array's element, `{}` a map's value. A Kubernetes type's own fields are included, because the CRD admits them.

## `spec`

The fields of `spec`; the rows under a field are on the page linked after the table.

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.access</code> | object | no | <code>{"allowFrom":[]}</code> | — | Who may reach the service. |
| <code>spec.account</code> | string | no | — | minLength <code>1</code>; maxLength <code>128</code>; matches <code>^[A-Za-z0-9._:/-]+$</code> | The account this agent's own pods' minutes are for: the person's opaque id from the identity provider (the `sub`, trimmed and lower-cased), 1 to 128 bytes of `[A-Za-z0-9._:/-]`; an `@` is never one, so an e-mail is not an account. The Platform API writes it o… |
| <code>spec.authorization</code> | object | no | — | — | Who may use the agent, by a shared `AccessPolicy` of the same namespace (AD-091). Exclusive with `access.audience`. The kind is not served yet: a service that names a policy is `ConfigInvalid` until it is. |
| <code>spec.configRef</code> | object | yes | — | — | The AgentConfig, in the same namespace, this service runs. |
| <code>spec.deletionPolicy</code> | string | no | <code>"Retain"</code> | one of <code>"Retain"</code>, <code>"Delete"</code> | What happens to data (work volumes, an operator-owned database) when the service is deleted. |
| <code>spec.description</code> | string | no | — | — | What the agent does, in a sentence. Listed in the agent registry. |
| <code>spec.interfaces</code> | object | no | <code>{"a2a":{"enabled":false},"mcp":{"enabled":false},"responses":{"enabled":false}}</code> | — | The protocol surfaces the service serves. Nothing is exposed by default. |
| <code>spec.owner</code> | string | no | — | minLength <code>1</code>; maxLength <code>63</code>; matches <code>^[a-z0-9][a-z0-9_-]*$</code> | The person or account this agent belongs to, as the orchestrator names them: 1 to 63 characters of lower-case letters, digits, `-` and `_`. Absent: nobody's, and no owner-scoped route of the Platform API can touch it. Changing it never restarts the agent (it … |
| <code>spec.registry</code> | object | no | <code>{"tags":[]}</code> | — | How the agent is listed in the agent registry. |
| <code>spec.release</code> | object | no | — | rule: release.channels: a channel name is at most 32 characters of lower-case letters, digits and -, starting and ending with a letter or a digit; rule: release.defaultChannel names one of release.channels | The release channels of the service (AD-059, §10a). Absent: one revision, replaced in place, and the workload keeps the name `<service>`. Present: a channel is a pointer to an `AgentConfig`, and the operator names a workload per live revision (`<service>-r<n>… |
| <code>spec.scaling</code> | object | no | <code>{"topology":"combined","workers":1}</code> | rule: scaling.front is only allowed with topology: split; rule: scaling.wakeAhead and scaling.wakeTimeout need scaling.idleTimeout; rule: scaling.activityProbe needs scaling.idleTimeout | How many processes run, and in which topology. |
| <code>spec.store</code> | object | yes | — | — | Where the agent's durable run ledger lives. |
| <code>spec.suspend</code> | boolean | no | <code>false</code> | — | Scale the workload to zero replicas. The only scale-to-zero of v0. |

- [`spec.access`](AgentService/spec-access.md#specaccess)
- [`spec.authorization`](AgentService/spec-access.md#specauthorization)
- [`spec.configRef`](AgentService/spec-access.md#specconfigref)
- [`spec.interfaces`](AgentService/spec-access.md#specinterfaces)
- [`spec.registry`](AgentService/spec-access.md#specregistry)
- [`spec.release`](AgentService/spec-access.md#specrelease)
- [`spec.scaling`](AgentService/spec-scaling.md#specscaling)
- [`spec.store`](AgentService/spec-scaling.md#specstore)
- [`status`](AgentService/status.md), which the operator writes

The CRD itself, with every description whole, is [`deploy/crds/agents.vymalo.com.yaml`](https://github.com/vymalo/another-agentic-platform/blob/main/deploy/crds/agents.vymalo.com.yaml).
