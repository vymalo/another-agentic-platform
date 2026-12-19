---
sidebarTitle: "AgentRoute"
---

# AgentRoute

Hostnames for one agent of the namespace, made real by a route provider of the operator's file. Public routes are refused unless the provider allows them.

The object is `agents.vymalo.com/v1alpha1`, namespaced, kind `AgentRoute`, plural `agentroutes`. `spec` is required. The table is the whole schema, one row per field path: `[]` is an array's element, `{}` a map's value. A Kubernetes type's own fields are included, because the CRD admits them.

## `spec`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.agentRef</code> | object | yes | — | — | The `AgentService` this route exposes, of the same namespace. The backend is its front Service. |
| <code>spec.agentRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the referenced object. |
| <code>spec.hostnames</code> | array of string | yes | — | minItems <code>1</code>; maxItems <code>8</code>; rule: hostnames: each is a lowercase DNS name of two or more labels, at most 253 characters; rule: hostnames: a wildcard is not allowed; rule: hostnames: each is listed once | The hostnames, 1 to 8: lowercase DNS names of two or more labels, no wildcard, each once. A hostname names one route of a namespace. |
| <code>spec.providerRef</code> | object | yes | — | — | A provider of the operator's file, by its key under `routes.providers`. It is not an object: an unknown name makes the route `Accepted=False`. |
| <code>spec.providerRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the referenced object. |
| <code>spec.tlsSecretRef</code> | object | no | — | — | A TLS Secret of the namespace, by name. Never a value (AD-024). |
| <code>spec.tlsSecretRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the referenced object. |
| <code>spec.visibility</code> | object | no | <code>{"public":false}</code> | — | Who may reach the hostnames. Absent: the cluster's own network only. |
| <code>spec.visibility.public</code> | boolean | no | <code>false</code> | — | Reachable beyond the cluster's own network. Refused unless the provider allows public routes. |

::: in-depth The status the operator writes

Only the operator writes `status`; an object a person applies carries none. It is here because `kubectl get -o yaml` shows it.

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>status.conditions</code> | array of object | no | <code>[]</code> | — | `Accepted` (the route passed every check) and `Programmed` (the provider made the hostnames reach the agent). The reasons are in [`route_reason`]. |
| <code>status.conditions[].lastTransitionTime</code> | string | yes | — | format <code>date-time</code> | lastTransitionTime is the last time the condition transitioned from one status to another. This should be when the underlying condition changed. If that is not known, then using the time when the API field changed is acceptable. |
| <code>status.conditions[].message</code> | string | yes | — | — | message is a human readable message indicating details about the transition. This may be an empty string. |
| <code>status.conditions[].observedGeneration</code> | integer | no | — | format <code>int64</code> | observedGeneration represents the .metadata.generation that the condition was set based upon. For instance, if .metadata.generation is currently 12, but the .status.conditions[x].observedGeneration is 9, the condition is out of date with respect to the curren… |
| <code>status.conditions[].reason</code> | string | yes | — | — | reason contains a programmatic identifier indicating the reason for the condition's last transition. Producers of specific condition types may define expected values and meanings for this field, and whether the values are considered a guaranteed API. The valu… |
| <code>status.conditions[].status</code> | string | yes | — | — | status of the condition, one of True, False, Unknown. |
| <code>status.conditions[].type</code> | string | yes | — | — | type of condition in CamelCase or in foo.example.com/CamelCase. |
| <code>status.observedGeneration</code> | integer | no | — | format <code>int64</code> | The `metadata.generation` the controller last judged. |

:::

The CRD itself, with every description whole, is [`deploy/crds/agents.vymalo.com.yaml`](https://github.com/vymalo/another-agentic-platform/blob/main/deploy/crds/agents.vymalo.com.yaml).
