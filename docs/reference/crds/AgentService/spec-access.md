# AgentService: `spec.access`, `spec.authorization`, `spec.configRef`, `spec.interfaces`, `spec.registry`, `spec.release`, `spec.scaling`

Part of the schema of [AgentService](../AgentService.md).

## `spec.access`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.access.allowFrom</code> | array of object | no | <code>[]</code> | — | Peers allowed to reach port 8080: the `from` of a NetworkPolicy ingress rule. There is no egress rule: the agent needs git hosts, the model gateway and registries. |
| <code>spec.access.allowFrom[].ipBlock</code> | object | no | — | — | ipBlock defines policy on a particular IPBlock. If this field is set then neither of the other fields can be. |
| <code>spec.access.allowFrom[].ipBlock.cidr</code> | string | yes | — | — | cidr is a string representing the IPBlock Valid examples are "192.168.1.0/24" or "2001:db8::/64" |
| <code>spec.access.allowFrom[].ipBlock.except</code> | array of string | no | — | — | except is a slice of CIDRs that should not be included within an IPBlock Valid examples are "192.168.1.0/24" or "2001:db8::/64" Except values will be rejected if they are outside the cidr range |
| <code>spec.access.allowFrom[].namespaceSelector</code> | object | no | — | — | namespaceSelector selects namespaces using cluster-scoped labels. This field follows standard label selector semantics; if present but empty, it selects all namespaces. If podSelector is also set, then the NetworkPolicyPeer as a whole selects the pods matchin… |
| <code>spec.access.allowFrom[].namespaceSelector.matchExpressions</code> | array of object | no | — | — | matchExpressions is a list of label selector requirements. The requirements are ANDed. |
| <code>spec.access.allowFrom[].namespaceSelector.matchExpressions[].key</code> | string | yes | — | — | key is the label key that the selector applies to. |
| <code>spec.access.allowFrom[].namespaceSelector.matchExpressions[].operator</code> | string | yes | — | — | operator represents a key's relationship to a set of values. Valid operators are In, NotIn, Exists and DoesNotExist. |
| <code>spec.access.allowFrom[].namespaceSelector.matchExpressions[].values</code> | array of string | no | — | — | values is an array of string values. If the operator is In or NotIn, the values array must be non-empty. If the operator is Exists or DoesNotExist, the values array must be empty. This array is replaced during a strategic merge patch. |
| <code>spec.access.allowFrom[].namespaceSelector.matchLabels</code> | map of string | no | — | — | matchLabels is a map of {key,value} pairs. A single {key,value} in the matchLabels map is equivalent to an element of matchExpressions, whose key field is "key", the operator is "In", and the values array contains only "value". The requirements are ANDed. |
| <code>spec.access.allowFrom[].podSelector</code> | object | no | — | — | podSelector is a label selector which selects pods. This field follows standard label selector semantics; if present but empty, it selects all pods. If namespaceSelector is also set, then the NetworkPolicyPeer as a whole selects the pods matching podSelector … |
| <code>spec.access.allowFrom[].podSelector.matchExpressions</code> | array of object | no | — | — | matchExpressions is a list of label selector requirements. The requirements are ANDed. |
| <code>spec.access.allowFrom[].podSelector.matchExpressions[].key</code> | string | yes | — | — | key is the label key that the selector applies to. |
| <code>spec.access.allowFrom[].podSelector.matchExpressions[].operator</code> | string | yes | — | — | operator represents a key's relationship to a set of values. Valid operators are In, NotIn, Exists and DoesNotExist. |
| <code>spec.access.allowFrom[].podSelector.matchExpressions[].values</code> | array of string | no | — | — | values is an array of string values. If the operator is In or NotIn, the values array must be non-empty. If the operator is Exists or DoesNotExist, the values array must be empty. This array is replaced during a strategic merge patch. |
| <code>spec.access.allowFrom[].podSelector.matchLabels</code> | map of string | no | — | — | matchLabels is a map of {key,value} pairs. A single {key,value} in the matchLabels map is equivalent to an element of matchExpressions, whose key field is "key", the operator is "In", and the values array contains only "value". The requirements are ANDed. |
| <code>spec.access.audience</code> | array of string | no | — | maxItems <code>32</code>; rule: access.audience: the value * is only allowed alone; rule: access.audience: a value is visible ASCII characters, with no space or control character | Who may use the agent in a client (AD-028): the values of the person's roles claim that admit them. By convention a value is the agent's use permission, `agent.use:<agent-name>` (10 characters and the name, so a name of at most 54 fits the 64 of a value; the … |

## `spec.authorization`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.authorization.policyRef</code> | object | yes | — | — | The `AccessPolicy`, in the same namespace, whose audience the agent has. |
| <code>spec.authorization.policyRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the referenced object. |

## `spec.configRef`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.configRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the referenced object. |

## `spec.interfaces`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.interfaces.a2a</code> | object | no | <code>{"enabled":false}</code> | rule: interfaces.a2a needs bearerTokensSecretRef: no token, no server; rule: interfaces.a2a.push and interfaces.a2a.cardSigning need interfaces.a2a.enabled: they settle how the A2A server behaves | The A2A surface. |
| <code>spec.interfaces.a2a.bearerTokensSecretRef</code> | object | no | — | — | The Secret key that holds the bearer tokens (`A2A_BEARER_TOKENS`). No token, no server: the agent fails closed. |
| <code>spec.interfaces.a2a.bearerTokensSecretRef.key</code> | string | yes | — | minLength <code>1</code> | Key inside the Secret. |
| <code>spec.interfaces.a2a.bearerTokensSecretRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the Secret. |
| <code>spec.interfaces.a2a.cardSigning</code> | object | no | — | — | The signature of the agent card (A2A 1.0, a JWS over the canonical card, `A2A_CARD_SIGNING_*`). **Present: on.** Absent: the card is unsigned. The key is a Secret key, never a value. Only an adam-rs agent. |
| <code>spec.interfaces.a2a.cardSigning.jku</code> | string | no | — | minLength <code>1</code>; maxLength <code>512</code>; matches <code>^https://[!-~]+$</code> | The `jku` in the signature's header (`A2A_CARD_SIGNING_JKU`): the https URL where clients fetch the key set, for example `https://agents.example.com/.well-known/jwks.json`. Unset: none. |
| <code>spec.interfaces.a2a.cardSigning.keyId</code> | string | no | — | minLength <code>1</code>; maxLength <code>512</code>; matches <code>^[!-~]+$</code> | The `kid` of the signature (`A2A_CARD_SIGNING_KEY_ID`). Unset: the key's RFC 7638 thumbprint. |
| <code>spec.interfaces.a2a.cardSigning.privateKeySecretRef</code> | object | yes | — | — | The Secret key that holds the private key (a PKCS#8 PEM file), in the namespace of the service. |
| <code>spec.interfaces.a2a.cardSigning.privateKeySecretRef.key</code> | string | yes | — | minLength <code>1</code> | Key inside the Secret. |
| <code>spec.interfaces.a2a.cardSigning.privateKeySecretRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the Secret. |
| <code>spec.interfaces.a2a.enabled</code> | boolean | no | <code>false</code> | — | Serve A2A. Without it the agent is not listed in the registry. Off when omitted, as before K1 (adam-rs's operator defaults it to on: a manifest that writes `a2a` with only a token reference must not turn a disabled agent on at the next apply, so this operator… |
| <code>spec.interfaces.a2a.publicUrl</code> | string | no | — | — | The URL clients reach the agent at (`PUBLIC_URL`). Empty: `http://<name>.<ns>.svc:8080/`. |
| <code>spec.interfaces.a2a.push</code> | object | no | — | rule: push.allowedUrls: plain http is refused (push webhooks are https; http is for a loopback webhook in development only) | Push notifications (adam-rs ADR 0030, `A2A_PUSH_*`): a client names a webhook for a task and is told when the task changes. **Present: on**, and `allowedUrls` is the whole policy. Absent: off, and the card says `pushNotifications: false`. Only an adam-rs agen… |
| <code>spec.interfaces.a2a.push.allowedUrls</code> | array of string | yes | — | minItems <code>1</code>; maxItems <code>32</code> | The webhooks a client may name: URL prefixes (`https://hooks.example.com/a2a/`) or hosts (`hooks.example.com`, `*.example.com`, `hooks.example.com:8443`), comma-free and space-free (`A2A_PUSH_ALLOWED_URLS`). A client's webhook that matches none, is not `https… |
| <code>spec.interfaces.a2a.push.giveUpAfterSecs</code> | integer | no | — | format <code>int64</code>; minimum <code>1</code>; maximum <code>604800</code> | How long one notification may keep failing before delivery to that webhook is abandoned and the reason recorded (`A2A_PUSH_GIVE_UP_AFTER_SECS`), 1 to 604800. Unset: adam's own default (3600). |
| <code>spec.interfaces.a2a.push.requestTimeoutSecs</code> | integer | no | — | format <code>int32</code>; minimum <code>1</code>; maximum <code>120</code> | How long one request to a webhook may take (`A2A_PUSH_REQUEST_TIMEOUT_SECS`), 1 to 120. Unset: adam's own default (15). |
| <code>spec.interfaces.mcp</code> | object | no | <code>{"enabled":false}</code> | — | The MCP surface. Exists for the target design; v0 refuses `true`. |
| <code>spec.interfaces.mcp.enabled</code> | boolean | no | <code>false</code> | rule: v0 serves A2A only: this interface cannot be enabled | Must be false in v0. |
| <code>spec.interfaces.responses</code> | object | no | <code>{"enabled":false}</code> | — | The Responses surface. Exists for the target design; v0 refuses `true`. |
| <code>spec.interfaces.responses.enabled</code> | boolean | no | <code>false</code> | rule: v0 serves A2A only: this interface cannot be enabled | Must be false in v0. |

## `spec.registry`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.registry.tags</code> | array of string | no | <code>[]</code> | — | Free-form tags. |
| <code>spec.registry.title</code> | string | no | — | — | Display title. |

## `spec.release`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.release.channels</code> | map of object | yes | — | maxProperties <code>8</code> | Channel name to what it points at: at most 8 channels. |
| <code>spec.release.channels{}</code> | object | no | — | — | What a channel points at: the `AgentConfig` whose revision serves it. The same shape as `configRef`, so a channel's image, model and tools are what that config says. |
| <code>spec.release.channels{}.configRef</code> | object | yes | — | — | The `AgentConfig`, in the service's namespace, the channel points at. |
| <code>spec.release.channels{}.configRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the referenced object. |
| <code>spec.release.defaultChannel</code> | string | yes | — | minLength <code>1</code>; maxLength <code>32</code> | The channel a request that names none gets. One of `channels`. |

## `spec.scaling`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.scaling.activityProbe</code> | object | no | — | — | How the operator asks the agent whether it holds work (AD-075, the contract `activity/v1`), for an agent whose probe is not derived: an adam-rs agent's probe is the activity listener the operator renders. Off unless set, and it changes nothing without `idleTi… |
| <code>spec.scaling.activityProbe.httpGet</code> | object | yes | — | — | Where the agent serves the contract: its port and path. |
| <code>spec.scaling.activityProbe.httpGet.path</code> | string | yes | — | rule: scaling.activityProbe.httpGet.path is an absolute path: it starts with `/` | The path: absolute, it starts with `/`. |
| <code>spec.scaling.activityProbe.httpGet.port</code> | integer | yes | — | format <code>int32</code>; minimum <code>1</code>; maximum <code>65535</code> | The port the agent serves the contract on: 1 to 65535. |
| <code>spec.scaling.activityProbe.periodSeconds</code> | integer | no | <code>30</code> | format <code>int32</code>; minimum <code>1</code>; maximum <code>3600</code> | How often the agent is asked, in seconds: 1 to 3600. Default 30. |
| <code>spec.scaling.activityProbe.timeoutSeconds</code> | integer | no | <code>2</code> | format <code>int32</code>; minimum <code>1</code>; maximum <code>60</code> | How long one question may take, in seconds: 1 to 60. Default 2. |
| <code>spec.scaling.activityProbe.tokenSecretRef</code> | object | no | — | — | The Secret and key the **agent's pod** reads its copy of the bearer from, by reference only. The operator sends the bearer it holds in its own configuration and never reads this Secret (AD-024). |
| <code>spec.scaling.activityProbe.tokenSecretRef.key</code> | string | yes | — | minLength <code>1</code> | Key inside the Secret. |
| <code>spec.scaling.activityProbe.tokenSecretRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the Secret. |
| <code>spec.scaling.front</code> | object | no | — | — | The front of a `split` topology. |
| <code>spec.scaling.front.replicas</code> | integer | no | <code>1</code> | format <code>int32</code>; minimum <code>1</code> | Replicas of `<name>-front`. A PodDisruptionBudget is made when there is more than one. |
| <code>spec.scaling.idleTimeout</code> | string | no | — | rule: scaling.idleTimeout is a duration from 1m to 24h, such as 15m | How long the agent must report no work before it sleeps (scaled to zero). A duration such as `15m`, from `1m` to `24h`. Absent: the agent never sleeps (AD-058). |
| <code>spec.scaling.topology</code> | string | no | <code>"combined"</code> | one of <code>"combined"</code>, <code>"split"</code> | `combined`: one workload runs every role. `split`: a control plane (`<name>-front`) and workers. |
| <code>spec.scaling.wakeAhead</code> | string | no | — | rule: scaling.wakeAhead is a duration from 10s to 1h, such as 2m | How long before a scheduled firing a sleeping agent is woken. A duration from `10s` to `1h`. Only with `idleTimeout`; absent: 2m. |
| <code>spec.scaling.wakeTimeout</code> | string | no | — | rule: scaling.wakeTimeout is a duration from 5s to 5m, such as 60s | How long a request waits for a sleeping agent to wake before the caller is told to retry. A duration from `5s` to `5m`. Only with `idleTimeout`; absent: 60s. |
| <code>spec.scaling.workers</code> | integer | no | <code>1</code> | format <code>int32</code>; minimum <code>1</code> | Replicas of the workload `<name>` (the adam workers as pods). |
