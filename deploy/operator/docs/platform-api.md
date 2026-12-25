# aap-operator (the chart): The Platform API

This page is part of [aap-operator (the chart)](../README.md).

## The Platform API

The dashboard's REST API ([§60a](../../../docs/architecture/README.md), slice D7b1;
the binary is [`bin/api`](../../../bin/api/README.md), the router [`aap-platform-api`](../../../crates/platform-api/README.md)). **Off by default**
(`api.enabled: false`): with it off nothing of the component is rendered and none of its values is checked, and the three golden renders
([Tests](tests-and-limits.md#tests)) are byte for byte what they were before it existed. It is a Deployment of its own, not a part of the operator, for the reasons of §60a:
least privilege per process (the API may write the specs people edit and list the ExternalSecrets that offer keys; the operator may not, and
the operator writes workloads, which the API may not), exposure (the API takes people's tokens, the operator takes none) and failure (a bug in
the API never stops reconciliation).

```mermaid
flowchart LR
  C[a client<br/>web, desktop, mobile] -->|HTTPS, Bearer JWT| E[the edge<br/>TLS, JWT check, rate limits]
  E -->|Ingress api.ingress| S[Service aap-operator-api :8080]
  S --> P[Deployment aap-operator-api<br/>N replicas, RollingUpdate]
  CM[ConfigMap aap-operator-api<br/>config.yaml] -->|mounted read-only| P
  P -->|Role: the four kinds, list ExternalSecrets<br/>no Secrets| K[(the API server)]
  P -->|the issuer's public keys| I[(the OIDC issuer)]
  K -.->|the operator reconciles| O[Deployment aap-operator]
```

### What a deployment must provide

| | |
|---|---|
| **An issuer** | `api.config.oidc.issuer` (an `http(s)` URL), `audiences` (at least one) and `rolesClaim` (the claim whose values are the person's permissions, `agentic_roles` on netcup). **No default**: the chart refuses `api.enabled` without them. The API only reads the issuer's public keys; nothing secret is configured |
| **The registries an agent may pin its own image from** | `api.config.defaults.allowedImageRegistries`, at least one, **no default**. A person who may write agents can name a folder agent's image, and that pod is handed the model endpoint's API key and the A2A bearer. An entry is a registry host and does **not** bound repositories: `ghcr.io` admits every image on `ghcr.io` |
| **Who may reach the API** | `api.networkPolicy.from`: NetworkPolicyPeers, which are the pods of the edge (the Ingress controller). Required while the policy is on (an empty list would make the API unreachable); `api.networkPolicy.enabled=false` for a cluster without a CNI that enforces policies |
| **Where the issuer is** | `api.networkPolicy.issuer.ports` (default 443) and `.to` (default: **any address on those ports**, see [the NetworkPolicy](platform-api-traces.md#the-networkpolicy): set it). An issuer inside the cluster over plain `http` says its own port and peer. The default DNS rule (`kube-dns` in `kube-system`) is wrong on a cluster with a node-local DNS cache: set `api.networkPolicy.dns.to` |
| **Where the API server is** | `api.networkPolicy.apiServer.cidrs`, from `kubectl get endpoints kubernetes` (default: **any address on 443 and 6443**, see [the NetworkPolicy](platform-api-traces.md#the-networkpolicy): set it) |
| **Who may call a new agent** | `api.config.defaults.allowFrom` (the peers of `access.allowFrom`, usually the orchestrator's namespace). **Empty by default: a new agent made from the dashboard can be called by nobody** |
| **The A2A bearer's Secret** | `api.config.defaults.a2aBearer` (default `agent-a2a-bearer`, key `AGENT_REGISTRY_AGENT_TOKEN`): the Secret key that must hold the orchestrator's `AGENT_REGISTRY_AGENT_TOKEN`, or the orchestrator lists an agent and cannot call it |
| **The edge** (below) | TLS, a check of the JWT, CORS passes through, and **a rate limit: per address, and per token only behind a check of the JWT** (a limit keyed by the raw `Authorization` header is dodged by forging a new value each time): the API implements none of them |

### Values

| Value | Default | What |
|---|---|---|
| `api.enabled` | `false` | |
| `api.image.repository`, `.tag`, `.digest`, `.pullPolicy` | `ghcr.io/vymalo/another-agentic-platform/api`, the chart's pin (`sha-<7 hex>`), none, `IfNotPresent` | The tag is **written by CI only** (`cargo xtask chart bump-tag <file> <tag> api`), in step with `image.tag` ([below](leader-election-and-releases.md#the-image)). `latest` and a malformed digest are refused. `imagePullSecrets` (top level) apply to both images |
| `api.replicas` | `1` | The API is stateless; two are fine. The operator's count is `replicas` (top-level), not `replicaCount`: this is the API's |
| `api.autoscaling.enabled`, `.minReplicas`, `.maxReplicas`, `.targetCPUUtilizationPercentage` | off, `1`, `3`, `80` | An HPA (`autoscaling/v2`) for the API, so gitops can drop the `charts/hpa` it added for `aap-operator-api`. **On, the API Deployment renders no `replicas` at all**, so the HPA and a GitOps sync cannot fight over the count and no Argo `ignoreDifferences` is needed; `api.replicas` is then ignored. CPU only, as a percentage of the container's request (1 to 100): a memory target is not offered because a memory target with no request refuses to scale. **It needs metrics-server, which this chart does not ship** — without it the HPA reports `FailedGetResourceMetric` and leaves the count at `minReplicas`. The operator's own count stays `replicas` (top-level), and agents keep the fixed workers the operator reconciles from `scaling.workers`: there is no autoscaling field on `AgentService`. |
| `api.port`, `api.healthPort` | `8080`, `8081` | The API, and `/healthz` and `/readyz`. The chart writes both into the file (`listen`, `healthListen`), so the probes, the Service and the file cannot disagree; they are not keys of `api.config` |
| `api.metrics.port`, `.allowFrom`, `.serviceMonitor.enabled`, `.serviceMonitor.interval`, `.serviceMonitor.labels` | `9090`, `[]`, off, `30s`, `{}` | The API's `/metrics` and its `ServiceMonitor` (K4): [below](platform-api-the-pod.md#metrics-and-servicemonitors). The chart writes `port` into the file (`metricsListen`) only while the port is exposed; it is not a key of `api.config` |
| `api.config.oidc` | none | `issuer`, `audiences`, `rolesClaim` (required), `jwksUrl` (optional) |
| `api.config.auth.dpop` | absent | DPoP (RFC 9449): `publicOrigins`, `maxAgeSeconds` (60), `futureSkewSeconds` (5). Off without it. A proof is accepted once per replica ([how-to](../../../docs/guides/deploy/platform-api-dpop.md)) |
| `api.config.cors.allowedOrigins` | `[]` | Exact origins, `scheme://host[:port]`, lower case, no path, **no wildcard**, not the default port of the scheme (a browser leaves it out). Empty: no CORS. Refused here as the binary refuses it |
| `api.config.defaults` | cnpg store (1 instance, 5Gi), `a2aBearer`, `allowFrom: []`, `allowedImageRegistries: []` | `aap_forms::Defaults` ([the crate](../../../crates/forms/README.md)); the rest of its keys (`coder`, `folder`, `security`, `offerLabel`) are as in [`bin/api/config.example.yaml`](../../../bin/api/config.example.yaml). A map is merged with the default, a list replaces it; `store` holds exactly one of `cnpg`, `secretRef`, `sharedPostgres` and `cnpgRef` (a `Cluster` someone else made, [the guide](../../../docs/guides/deploy/use-a-cnpg-database.md)), so to switch say `cnpg: null` beside the new one. `sharedPostgres: {}` makes each agent ask for a database and a role on the one cluster of the chart's `sharedPostgres` ([the page](shared-postgres.md)); the chart refuses it while `sharedPostgres.enabled` is false, and refuses a member in the map **`defaults.namespace` is the chart's**: the namespace the operator watches, where the `Role` is. A different value is refused |
| `api.serviceAccount.create`, `.name`, `.annotations` | `true`, `<fullname>-api`, none | |
| `api.terminationGracePeriodSeconds`, `api.preStopSleepSeconds` | `40`, `5` | [Below](platform-api-the-pod.md#a-pod-that-leaves) |
| `api.ingress.enabled`, `.className`, `.host`, `.path`, `.pathType`, `.annotations`, `.tls.enabled`, `.tls.secretName` | off, none, none, `/v1`, `Prefix`, none, `true`, none | The edge's route (below). `host` is required when it is on |
| `api.networkPolicy.enabled`, `.from`, `.apiServer`, `.dns`, `.issuer` | `true`, `[]`, `443, 6443`, `kube-dns:53`, `443` | [Below](platform-api-traces.md#the-networkpolicy) |
| `api.workload.enabled`, `.port`, `.handshakeTimeoutSecs`, `.maxHandshakesPerIp`, `.maxConnections`, `.maxLeafLifetimeSecs`, `.clients`, `.identity.{mode,trustDomain,clients}`, `.tls.secretName`, `.clientCa.configMap`, `.clientCa.key`, `.from` | off, `8443`, `5`, `8`, `256`, off, `[]`, absent, none, none, `ca.crt`, `[]` | The mutual-TLS listener of the workloads ([below](platform-api-workload-listener.md#the-workload-listener-anr-1011)); `maxLeafLifetimeSecs` warns once about a long-lived presented leaf and never refuses (ANR-1374); `identity.mode` is the workload-identity mode of AD-077 (`dnsSan|uriSan|spiffe`; the block is absent by default, which is no workload identity, and `spiffe` is reserved) |
| `api.extraEnv`, `api.extraVolumes`, `api.extraVolumeMounts` | `[]` | The container's extra environment (a list of `EnvVar`), volumes (`Volume`) and mounts (`VolumeMount` of them): for an issuer behind a private CA or a proxy, [below](platform-api-the-pod.md#an-issuer-behind-a-private-ca-or-a-proxy). Refused: the variables the binary no longer reads (`API_CONFIG_FILE`, `RUST_LOG`, `API_LISTEN_ADDR`, `HEALTH_ADDR`, `METRICS_ADDR`: everything is the file's, ANR-970), a volume named `config`, a mount of a volume that is not in `extraVolumes`, and any mount at or under `/etc/aap-api`, where the configuration file is |
| `api.logLevel`, `api.resources`, `api.podAnnotations`, `api.podLabels`, `api.priorityClassName`, `api.nodeSelector`, `api.tolerations`, `api.affinity`, `api.topologySpreadConstraints` | `info`, 50m / 64Mi requested and 256Mi limit, empty | |

`templates/_validate.tpl` refuses, with the value's name, what the chart can check at render time and the binary would refuse at start (the issuer
as a URL with no query, fragment or credentials and a port from 1 to 65535, the audiences, the roles claim, an origin as a browser writes it, a
registry as a host, the keys of `defaults`, a size, both or neither store, a tag `latest`, a grace period shorter than the sleep plus 32 s) and a few
things only the chart can know (a `defaults.namespace` that is not the watched one, a policy with no `from`, an Ingress with no host).

**That is not a promise that the binary accepts what is rendered.** The chart cannot check the types below `defaults`:
`coder`, `folder` and `security` are the CRDs' own, and only the binary finds their unknown keys. A URL or a size also has more rules than a template
can hold. The binary refuses what is left **at start**, names the key, and fails closed. The new pod exits and never becomes ready
(`CrashLoopBackOff`). With `maxUnavailable: 0` the old pods go on serving the old file.

CI runs **`api --check` on the file the chart renders for each shape it is tested in** ([Tests](tests-and-limits.md#tests)). That finds a
value the chart renders and the binary refuses, for those shapes. It does not prove there is none. Run `api --check` on your own values before you deploy
them (`cargo xtask chart api-config` writes the file).
