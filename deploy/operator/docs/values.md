# aap-operator (the chart): Values

This page is part of [aap-operator (the chart)](../README.md).

## Values

**A value set to `null` in a values file deletes that default**, and the chart answers it one of three ways, on purpose: **off** for a block whose absence only drops an optional feature (`api.autoscaling`, `tuning`, `leaderElection`); **refused by name** for a block the templates cannot render without (`networkPolicy`, `externalSecrets`, `registry`, and the components below), so the message says what is missing instead of a `nil pointer`; and **off** for `ingress` and `api.workload`. Nothing is silently accepted and then broken (ANR-1559, ANR-1560).

| Value | Default | What |
|---|---|---|
| `image.repository`, `image.tag`, `image.digest`, `image.pullPolicy` | `ghcr.io/vymalo/another-agentic-platform/operator`, the chart's pin (`sha-<7 hex>`), none, `IfNotPresent` | The tag is **written by CI only** (`bump-tag.sh`), never by hand. `latest` and a malformed digest are refused |
| `imagePullSecrets` | `[]` | For a private package ([below](leader-election-and-releases.md#the-image)). **Never a run pod**: a run pod names no pull secret (adam-rs ADR 0038), so `runPods.image` must be publicly pullable |
| `replicas` | `1` | **K7:** the operator's replicas. One: no leader election, `Recreate`. More: a rolling update, the replicas campaign for a `Lease` in the primary namespace and only its holder reconciles; a `PodDisruptionBudget` of one keeps the lease through a drain. `replicaCount` is refused |
| `leaderElection.leaseSecs`, `.renewSecs`, `.retrySecs` | `15`, `10`, `2` | **K7:** the lease's timers, in seconds, the client-go defaults. Read only when `replicas > 1`; refused unless `retrySecs < renewSecs < leaseSecs`, each at least 1 |
| `watchNamespaces` | `[]` (the release's namespace) | **K6a:** the namespaces watched; one `Role` and `RoleBinding` in each, never a `ClusterRole`. The first is the primary: the file's `watch.namespaces`, first entry (was `WATCH_NAMESPACE`), the API's `defaults.namespace`, the run pods' cluster-scoped names. A list of names, never a wildcard. **The operator watches every one (K6b).** The namespaces must exist (`--create-namespace` makes only the release's), and two releases must not name the same one: the Roles and RoleBindings would collide (Helm refuses the second), so uninstall the other release first. **A namespace that does not exist** is listed as empty (the operator may not `get` namespaces), so a typo is silent and that namespace reconciles nothing. **A namespace whose `Role` is missing, or one deleted while the operator runs, makes `/readyz` false, so the pod leaves the registry `Service`'s endpoints and every namespace is unlisted**: the operator names the namespaces still waiting every 30 s |
| `watchNamespace` | empty | One namespace, the shorthand, and the primary. Not with `watchNamespaces`: one or the other. A name, never a wildcard: **there is no value that gives the operator a `ClusterRole`** |
| `cacheAllowedClaims` | `[]` | **K1:** the claims an `AgentConfig` may name as its package cache; the file's `defaults.cacheAllowedClaims` (was `CACHE_ALLOWED_CLAIMS`). Empty: no agent may have a cache. Names the operator makes are refused whatever is listed (AD-049) |
| `maxAccessTier` | `auto` | **K1:** the highest access tier a config or a dashboard form may ask for; the file's `defaults.maxAccessTier` (was `AGENT_MAX_ACCESS_TIER`) and, with the API on, its `defaults.maxAccessTier`. `auto` renders nothing (AD-050) |
| `defaultAgentImage` | `ghcr.io/vymalo/another-adam-rs/coder:sha-b6ff2ba@sha256:40455550ae416be0a36057a583a6a310ec3e012395bd58e1a4116c6bf418d55f` | The image of an agent whose `AgentConfig` names none (the file's `defaults.agentImage`; AD-029): the coder image, **by tag and digest** (the chart refuses a value without both, and `latest`). Empty: no key, no default, and such an agent is `ConfigInvalid`. **Not** moved by `bump-tag.sh`: [below](leader-election-and-releases.md#the-default-agent-image) |
| `agent.runtimeClassName` | `""` | **K14a (AD-052):** the `RuntimeClass` of every agent's own pod (the file's `defaults.agentRuntimeClass`, was `AGENT_RUNTIME_CLASS`). Empty: no key and the pods are as they were. Named: the operator writes it into the pod template of every workload (both harnesses) and it is in the digest, so naming it rolls the agents once. The `RuntimeClass` object is the **administrator's** and this chart never makes one: [below](run-pods-what-a-person-must-know.md#the-sandboxed-runtime-k14a) |
| `runPods.enabled` and the rest of `runPods.*`, `runPodClasses.*` | off | The operator sets up run pods for a coder that asks for them (`coder.runPods.sizeClass`): [its own section](run-pods.md#run-pods) lists every value. On, the operator reads them from the `runPods` block of its configuration file, and the chart refuses what the operator would refuse at start |
| `storeCnpg` | `true` | The right on CloudNativePG `Cluster`s (`get patch create delete`). The image is built with the `store-cnpg` feature; `false` is for a cluster that has no CloudNativePG |
| `registry.tokenSecret.name`, `.key` | none, `token` | An existing Secret that holds the registry's bearer token. The operator reads the file **once**, at start: after a rotation, restart the pod |
| `registry.publicUrl` | none | the file's `registry.publicUrl` (was `REGISTRY_PUBLIC_URL`): the registry document's own URL, its `anchor` |
| `externalSecrets.enabled`, `.apiVersion`, `.refreshInterval`, `.secretStoreRef`, `.key`, `.properties.registryToken` | off, `external-secrets.io/v1`, `1h`, `ClusterSecretStore/ssegning-aws`, `prod/another-agentic/env`, `agent_registry_token` | The token from AWS Secrets Manager, as in the system chart: one ExternalSecret, one property. Not together with `registry.tokenSecret.name` |
| `networkPolicy.enabled` | `true` | |
| `networkPolicy.registry.allowFrom` | `[]` | NetworkPolicyPeers that may read the registry. **Required while there is a token and a policy**: an empty list would make the registry unreachable, which the chart refuses. A peer with only a `podSelector` means the pods of the operator's own namespace (the release's), not the watched ones |
| `networkPolicy.metrics.allowFrom` | `[]` | Who may scrape `/metrics`. Empty: nobody. **A peer with only a `podSelector` means pods of the operator's own namespace**: a Prometheus in another namespace needs a `namespaceSelector` |
| `metrics.serviceMonitor.enabled`, `.interval`, `.labels` | off, `30s`, `{}` | A Prometheus Operator `ServiceMonitor` for the operator's `/metrics`: [below](platform-api-the-pod.md#metrics-and-servicemonitors). On, the chart refuses an empty `networkPolicy.metrics.allowFrom` while the policy is enabled |
| `dashboards.enabled`, `.instanceSelector`, `.folder`, `.labels` | off, `{}`, `another-platform`, `{}` | **ANR-1547:** the two dashboards as objects of the Grafana operator (`grafana.integreatly.org/v1beta1`): [below](platform-api-the-pod.md#grafana-dashboards-anr-1547). On, `instanceSelector` and `folder` are required (the CRD refuses an empty selector) |
| `otel.*`, `api.otel.*` | off | **K5:** traces of the operator and of the API, OTLP/HTTP JSON to a collector: [below](platform-api-traces.md#traces-k5). Off, not a trace of them in any render |
| `networkPolicy.apiServer.ports`, `.cidrs` | `[443, 6443]`, `[]` | The API server as the pod reaches it (the Service is 443, most clusters' endpoint 6443). `cidrs`, from `kubectl get endpoints kubernetes`, narrows it to those addresses |
| `retention.afterDeleteDays` | unset (the operator's own 90) | **ANR-770:** days the database and volumes of a deleted agent (`deletionPolicy: Retain`) are kept before the operator deletes them; `0` keeps them for ever. Unset: no variable in the render |
| `activity.to`, `.port`, `.timeoutSecs`, `.tokenSecret`, `.agentTokensSecret`, `.dns` | `[]`, `8081`, `3`, none, the same as `tokenSecret`, kube-dns | **AD-058, ANR-1030b:** the operator asks each agent `GET /internal/activity` so an idle adam agent can sleep. Empty `to`: off, and not a trace of it in any render. **One bearer for the deployment**: the operator mounts `tokenSecret` as a file (no comma in it) and every agent's pod reads the same value from `agentTokensSecret`, a Secret of that name that **must exist in every watched namespace** (the chart makes none). The file gets `agentTokensSecret` and `operatorPod` (the release's namespace and the operator's selector labels), so an agent's NetworkPolicy admits the listener to the operator's pods alone. `port` is 1024 to 65535 and never 8080, refused at render time. Turning it on rolls every adam agent that sets `idleTimeout` once; an a2a agent never sleeps |
| `routes.providers` | `{}` | **AD-090:** route providers, each `ingress` or `none`. Empty: no route is watched. [Guide](../../../docs/guides/deploy/expose-an-agent-on-a-hostname.md) |
| `drain.enabled` | `false` | **AD-059 (R4b):** retire a release's old revisions on the agent's own answer. Its own switch, not the activity source's, and refused without `activity.to`. On, a draining revision keeps one ready replica and is asked on its own Service; the file's `drain.enabled` |
| `activity.activator.replicas`, `.allowFrom`, `.agentPort`, `.listenPort`, `.metricsPort`, `.hostSuffix`, `.router.*`, `.resources` | `1`, `[]` (then `api.config.defaults.allowFrom`), `8080`, `8080`, `9090`, `.svc`, see `values.yaml`, 20m / 64Mi requested, 500m / 256Mi limits | **AD-087, ANR-1068:** the activator, the front of a sleeping agent, in the operator's image (`operator activator --config`, `/healthz` and `/readyz` on the metrics port). **On exactly while the activity source is on** (the operator's file requires it then); off with it, and then not a trace in any render. In **each watched namespace**: a `Deployment`, `Service`, `ServiceAccount`, `Role`, `RoleBinding`, `NetworkPolicy` and `ConfigMap`, all named `<fullname>-activator`. The operator's file gets `activator.labels`, the pods' labels (one definition, so they cannot differ). The container port is named `http`, the name an agent's own `<svc>` targets, so that Service reaches the activator while the agent sleeps. The `Role` allows `get`, `list`, `watch` and `patch` on `agentservices` and `get` on `agentservices/status`, nothing else. The policy has **no authentication behind it**, so ingress is `allowFrom` alone on `listenPort` (empty is refused while the policy is on) and egress is the API server, DNS (`activity.dns`) and `activity.to` on `agentPort`; `networkPolicy.metrics.allowFrom` may scrape `metricsPort`. Ports are 1024 to 65535 and differ, every `router` value is range-checked, and both `cpu` and `memory` limits are required. The pod takes its pull, priority and scheduling settings from the top level. Memory is bounded by `router.maxInFlight` times `router.maxBodyBytes`: keep the limit above it |
| `signing.issuer.url`, `.audience`, `.sidecar.image`, `.sidecar.resources` | `""`, `""`, `""`, `{}` | **AD-063, ANR-1656 (slice G2):** the deployment's half of signing a run's model calls — the credential broker's base URL, the audience of the projected token a run's signer presents, and the `run-signer` image pinned by tag and digest like `defaultAgentImage`. Empty `issuer.url`: this deployment signs nothing, `signing` is not a key of the operator's file, and not a trace of it is in any render. **Nothing renders it into a pod yet** (slice G4 renders the sidecar and the `AudienceToken` volume): the block exists so the deployment states the broker and the image once, and so the chart and `operator run --check` refuse a half-set one. The three keys are set together or not at all; `sidecar.resources` alone is refused too, at render time |
| `toolProbe.to`, `.ports`, `.dns` | `[]`, `[80, 443]`, kube-dns and `[53]` | **K3a:** the MCP servers the operator may reach to probe a `ToolProvider`: [below](../README.md#the-tool-probe-k3a). Empty `to`: off, and not a rule of it in any render |
| `logLevel` | `info` | The file's `log.filter` |
| `tuning.concurrency`, `.resyncSecs`, `.resyncPendingSecs`, `.reconcileTimeoutSecs` | unset (the binary's 4, 300, 15; 4 for the pass timeout when `replicas > 1`) | The file's `reconcile.concurrency`, `resyncSecs`, `resyncPendingSecs`, `timeoutSecs`; another key is refused. `concurrency` is **per controller and per watched namespace**: up to `4 × concurrency × watchNamespaces` passes in flight. With `replicas > 1`, `reconcileTimeoutSecs` must be below `leaderElection.leaseSecs - leaderElection.renewSecs` (the margin between the renew deadline and the earliest takeover) |
| `resources` | 50m / 64Mi requested, 256Mi limit | |
| `serviceAccount.create`, `.name`, `.annotations` | `true`, the fullname, none | |
| `podAnnotations`, `podLabels`, `priorityClassName`, `nodeSelector`, `tolerations`, `affinity` | empty | |
| `api.*` | `api.enabled: false` | The Platform API: [its own table](platform-api.md#the-platform-api). Of the values above only three reach it: `imagePullSecrets` (the pull secrets of both pods), `watchNamespaces` (its `Role` and its `defaults.namespace` are in the first) and `nameOverride` / `fullnameOverride` (its names are `<fullname>-api`). Everything else is its own: image, service account, resources, policy, scheduling, log level. CI bumps `image.tag` and `api.image.tag` in one commit, but they are two values |

**There is no `replicaCount`** (a value of that name is refused: the key is `replicas`), no `crds.install` (§59a listed one before §93 decided on a
separate app) and no `values.schema.json`: neither of the sibling charts, `deploy/coder` and `deploy/chart` of
another-agentic-system, has one; [`templates/_validate.tpl`](../templates/_validate.tpl) refuses what would deploy something other
than what the values say.

The pod is `runAsNonRoot` (65532, the image's user), `seccompProfile: RuntimeDefault`, with `allowPrivilegeEscalation: false`,
every capability dropped and a read-only root filesystem (the binary writes no file). It mounts the service account token, which is
how it reaches the API.

## Rights

The `Role` is the sum of the three crates' tables, no more
([controller](../../../crates/controller/README.md), [runtime](../../../crates/runtime-kubernetes/README.md),
[store](../../../crates/store-cnpg/README.md#cluster-rights)); `tests/render-check.sh` compares it with this table line by line. **K6a:**
one in each namespace of `watchNamespaces`, each with a `RoleBinding` to the release's service account, and never a `ClusterRole`.

| Resources | Verbs |
|---|---|
| `agentservices`, `agentconfigs` (`agents.vymalo.com`) | `get list watch patch` |
| `modelendpoints`, `toolproviders` (`agents.vymalo.com`) | `get list watch` (the shared objects of the dashboard, AD-029: read to resolve a reference and watched, **never written**) |
| `agentservices/status`, `agentconfigs/status` | `patch` |
| `modelendpoints/status`, `toolproviders/status` | `patch` (K2: the status of the shared kinds, in a rule of its own with that verb alone; `render-check.sh` holds it, and that the kinds themselves stay read-only) |
| `events` (`events.k8s.io`) | `create patch` |
| `statefulsets`, `deployments` (`apps`) | `get list watch patch create delete` |
| `replicasets` (`apps`), `jobs` (`batch`) | `get` (ANR-1327: an agent pod's owner chain, by name and by uid; a `StatefulSet`'s `get` is the runtime row's. No list, no watch) |
| `services`, `configmaps`, `persistentvolumeclaims` | `get list patch create delete` |
| `networkpolicies`, `ingresses` (`networking.k8s.io`; `ingresses` only with an `ingress` route provider), `poddisruptionbudgets` (`policy`) | `get list patch create delete` |
| `pods` | `list watch` |
| `clusters` (`postgresql.cnpg.io`), with `storeCnpg` | `get patch create delete` |

With `runPods.enabled` the table gains these rows, and no other (`tests/render-check.sh` compares the whole `Role`, and lists what it must not hold):

| Resources | Verbs |
|---|---|
| `serviceaccounts`, `resourcequotas` | `get list patch create delete` |
| `rolebindings` (`rbac.authorization.k8s.io`) | `get list patch create delete` |
| `roles` (`rbac.authorization.k8s.io`), **named `<fullname>-run-pods`** (`resourceNames`) | `bind` |
| `pods` | `delete` (the run pods of a service that stops asking for them or goes: `list watch` above is all it has otherwise) |

**No right on Secrets** (a Secret an agent names is read by the kubelet; the operator never sees a value), none on
`agentservices/finalizers`, none on `databases`, `poolers` or `clusters/status`, and nothing outside the namespaces it watches.

One exception: [`sharedPostgres`](shared-postgres.md).

### The activator's role

With the activity source on, each watched namespace also holds a `Role` and `RoleBinding` named `<fullname>-activator`, bound to the activator's own service account (AD-087). It is separate from the operator's `Role` above, and it holds only this:

| Resources | Verbs |
|---|---|
| `agentservices` (`agents.vymalo.com`) | `get list watch patch` (read the agents, and write the `agents.vymalo.com/wake-at` annotation) |
| `agentservices/status` | `get` |

It holds no right on Secrets, Services, Pods or workloads, and no `ClusterRole`. `tests/render-check.sh` checks it.
