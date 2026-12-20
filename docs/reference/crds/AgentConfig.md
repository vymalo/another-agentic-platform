---
sidebarTitle: "AgentConfig"
---

# AgentConfig

What an agent is made of. Referenced by an AgentService; the operator validates it and resolves it into a runtime.

The object is `agents.vymalo.com/v1alpha1`, namespaced, kind `AgentConfig`, plural `agentconfigs`. `spec` is required. The tables of this page and of the pages it lists are the whole schema, one row per field path: `[]` is an array's element, `{}` a map's value. A Kubernetes type's own fields are included, because the CRD admits them.

## `spec`

The fields of `spec`; the rows under a field are on the page linked after the table.

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.environment</code> | object | no | <code>{"volumes":[]}</code> | — | The image, resources and volumes of the agent's pods. Exclusive with `environmentRef`: with a reference, leave it empty. |
| <code>spec.environmentRef</code> | object | no | — | — | A shared `AgentEnvironment` of the same namespace that stands for `environment`. Exclusive with `environment`. The kind is not served yet: a config that names one is `ConfigInvalid` until it is. |
| <code>spec.extraEnv</code> | map of string | no | <code>{}</code> | — | Literal environment variables. Names only the adam binaries do not own; never a secret. |
| <code>spec.harness</code> | object | yes | — | rule: harness.type adam-rs needs harness.adam and no harness.a2a; rule: harness.type a2a needs harness.a2a and no harness.adam | The agent framework that runs. |
| <code>spec.model</code> | object | no | — | rule: model.endpointRef is exclusive with model.baseUrl and model.apiKeySecretRef; rule: model needs an endpointRef, or a baseUrl with an apiKeySecretRef (a baseUrl alone, with no key, when auth is injector or device); rule: model.oauth goes with model.auth device, and model.auth device needs model.oauth; rule: model.inputModalities includes text | The model the agent talks to. Required for `adam-rs`; an `a2a` image gets none from the platform (AD-054). |
| <code>spec.secretEnv</code> | array of object | no | — | — | Environment variables whose value is a key of a Secret of the same namespace, copied into the pod spec as a `secretKeyRef` (AD-024): the value is never in the resource. The same names `extraEnv` may not take are refused, and a name may not also be in `extraEn… |
| <code>spec.security</code> | object | no | <code>{}</code> | — | The pod's security context. Everything else of it is fixed by the operator. Exclusive with `securityRef`: with a reference, leave it empty. |
| <code>spec.securityRef</code> | object | no | — | — | A shared `SecurityProfile` of the same namespace that stands for `security`. Exclusive with `security`. The kind is not served yet: a config that names one is `ConfigInvalid` until it is. |
| <code>spec.toolUniverseRef</code> | object | no | — | — | A shared `ToolUniverse` of the same namespace that stands for `tools` (AD-089). Exclusive with `tools`. The kind is not served yet: a config that names one is `ConfigInvalid` until it is. |
| <code>spec.tools</code> | object | no | <code>{"allowInsecureHttp":false,"mcpServers":{}}</code> | — | The tools the agent may use. Exclusive with `toolUniverseRef`: with a reference, leave it empty. |

- [`spec.environment`](AgentConfig/spec-environment.md#specenvironment)
- [`spec.environmentRef`](AgentConfig/spec-environment.md#specenvironmentref)
- [`spec.harness`](AgentConfig/spec-harness.md#specharness)
- [`spec.model`](AgentConfig/spec-model.md#specmodel)
- [`spec.secretEnv`](AgentConfig/spec-model.md#specsecretenv)
- [`spec.security`](AgentConfig/spec-model.md#specsecurity)
- [`spec.securityRef`](AgentConfig/spec-model.md#specsecurityref)
- [`spec.toolUniverseRef`](AgentConfig/spec-model.md#spectooluniverseref)
- [`spec.tools`](AgentConfig/spec-model.md#spectools)
- [`status`](AgentConfig/status.md), which the operator writes

The CRD itself, with every description whole, is [`deploy/crds/agents.vymalo.com.yaml`](https://github.com/vymalo/another-agentic-platform/blob/main/deploy/crds/agents.vymalo.com.yaml).
