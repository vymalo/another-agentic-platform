# aap-operator (the chart)

The Helm chart of the operator of [§59a](../../docs/architecture/README.md): **one or more replicas** (a leader election when more than one)
of the `operator` binary ([`bin/operator`](../../bin/operator/README.md)), which reconciles `AgentService` and `AgentConfig` in
**every namespace of `watchNamespaces`** (the first is the primary) and serves the agent registry. The CRDs are another chart, [`deploy/operator-crds`](../operator-crds/README.md)
(§93: a separate Argo CD app); the agents are custom resources of their own, in adam-rs's chart `deploy/coder-agent` and the
system chart (S11, S12), not here. The chart also carries, **off by default**, a second component: the [Platform API](docs/platform-api.md#the-platform-api)
(`api.enabled`), the dashboard's REST API, a Deployment of its own with a ServiceAccount and Role of its own.

```mermaid
flowchart LR
  subgraph rel[the release namespace]
    D[Deployment aap-operator<br/>1 replica, Recreate; 2+ elect a leader] -->|reads and writes| API[(the API server)]
    SA[ServiceAccount aap-operator]
    S1[Service aap-operator-registry :8080]
    S2[Service aap-operator-metrics :9090]
    ES[ExternalSecret aap-operator-registry] -.->|makes the Secret| T[(token file)]
    T -->|mounted read-only| D
    CM[ConfigMap aap-operator<br/>config.yaml, mounted by the pod]
  end
  subgraph watch[each namespace of watchNamespaces]
    R[Role + RoleBinding<br/>to the release's account, the READMEs' rights, no Secrets]
    RP[Role aap-operator-run-pods<br/>with run pods]
  end
  SA --- R
  AWS[(AWS Secrets Manager<br/>prod/another-agentic/env)] -.-> ES
  O[the orchestrator] -->|Bearer token| S1
  D -->|creates| A[StatefulSets, Services, ConfigMaps,<br/>NetworkPolicies of each agent]
```

| Object | What |
|---|---|
| `Deployment aap-operator` | `replicas` (1 by default: `Recreate`, no leader election; 2 or more: a rolling update, the replicas campaign for a `Lease` and only its holder reconciles — [below](docs/leader-election-and-releases.md#leader-election-k7)). `operator run --config /etc/aap-operator/config.yaml` (ANR-962), probes `/healthz` (startup, liveness) and `/readyz` (readiness) on 8081, `/metrics` on 9090, and `POD_NAME` from the downward API (nothing else in its environment) |
| `ConfigMap aap-operator` | The operator's configuration file (`config.yaml`, ANR-962, AD-064), rendered from the values: [below](docs/leader-election-and-releases.md#the-configuration-file). Mounted at `/etc/aap-operator`, read once, and the pod rolls with it (one `checksum/config`) |
| `ServiceAccount`, `Role`, `RoleBinding` | The account in the release's namespace; one `Role` and one `RoleBinding` in each namespace of `watchNamespaces` (K6a). Exactly the rights below. **No right on Secrets** (but `create` and `delete`, and no other verb, while `sharedPostgres.enabled`: AD-024, amended, Proposed), no `ClusterRole` |
| `Service aap-operator-registry` | ClusterIP 8080, **only with a registry token**. No Ingress |
| `Service aap-operator-metrics` | ClusterIP 9090 |
| `NetworkPolicy aap-operator` | Ingress only from who the values name; egress only to the API server's ports |
| `ExternalSecret aap-operator-registry` | Only with `externalSecrets.enabled`: the registry token from AWS Secrets Manager |
| `Role` `aap-operator-run-pods`, `PriorityClass`, `ValidatingAdmissionPolicy` and its binding | Only with `runPods.enabled`: [run pods](docs/run-pods.md#run-pods). Their settings are the `runPods` block of the operator's file. Nothing of them is rendered, or checked, while it is off, and the render is then byte for byte what it was before they existed |
| `Deployment`, `Service`, `ServiceAccount`, `Role`, `RoleBinding`, `NetworkPolicy`, `ConfigMap` `<fullname>-activator` | **In each watched namespace, only while the activity source is on** (`activity.to` set; AD-087): the activator, the front of a sleeping agent, from the operator's own image (`operator activator --config`). Its values are `activity.activator.*` ([values](docs/values.md#values)). Its `Role` has `get`, `list`, `watch` and `patch` on `agentservices` and `get` on `agentservices/status`, nothing else ([rights](docs/values.md#the-activators-role)). The operator's file gains `activator.labels`, and the operator refuses `activity.enabled` without it (exit 78) |
| `ServiceMonitor` `aap-operator` | Only with `metrics.serviceMonitor.enabled`: [metrics](docs/platform-api-the-pod.md#metrics-and-servicemonitors). Nothing of it is rendered, and the CRD need not exist, while it is off |
| `GrafanaFolder` `<fullname>-dashboards`, `GrafanaDashboard` `<fullname>-{operator,api}` | Only with `dashboards.enabled`: [Grafana dashboards](docs/platform-api-the-pod.md#grafana-dashboards-anr-1547). Nothing of them is rendered, and the Grafana operator's CRDs need not exist, while it is off |
| `Deployment`, `Service`, `ConfigMap`, `ServiceAccount`, `Role`, `RoleBinding`, `NetworkPolicy` `aap-operator-api` and an optional `Ingress` | Only with `api.enabled`: [the Platform API](docs/platform-api.md#the-platform-api). Nothing of it is rendered, or checked, while it is off |

## Install

**Helm 4 and Kubernetes 1.37 or later, and nothing else (AD-067).** Both charts say `kubeVersion: ">=1.37.0-0"`, so Helm refuses an install on an older
cluster. A vendor suffix such as `v1.37.2-k3s1` passes. There is no Helm 3 path, and `cargo xtask chart render-checks` refuses to run under Helm 3.

```sh
helm template aap-operator-crds deploy/operator-crds | kubectl apply --server-side -f -     # once, and on a change of a type
helm upgrade --install aap-operator deploy/operator --namespace another-agentic-system \
  -f deploy/operator/examples/netcup.values.yaml
```

On netcup an Argo CD Application does this (`helm.valuesObject`, the contents of
[`examples/netcup.values.yaml`](examples/netcup.values.yaml)), and CI bumps `image.tag` ([below](docs/leader-election-and-releases.md#the-image)). The chart's
`image.tag` is a real pin, written by `cargo xtask chart bump-tag` on every green build of `main`. A deployment that follows this chart keeps it,
and one that pins a release sets `image.tag` and `image.digest` itself. New to the platform? [Get started](../../docs/get-started.md)
walks a cluster from nothing, and [Install the CRDs and the operator](../../docs/guides/deploy/install.md) explains the values.

### Upgrading

**Install or upgrade the CRDs first, then the operator.** An operator from slice D2 onward expects every CRD of the chart: `agentservices`, `agentconfigs` and the shared kinds.
Without a shared kind's CRD it no longer stalls, because it watches those kinds apart and a list that fails holds no other agent back.
But an agent whose config references a shared object stays `ConfigInvalid` until the CRD is there, saying the kind is not installed.
Never run an operator older than D1 against CRDs that store a reference (`endpointRef`, `providerRef`). It types `baseUrl` as required and cannot decode such an `AgentConfig`.
The same rule is in
[`deploy/operator-crds`](../operator-crds/README.md#upgrading), with the reasons. The two Argo CD Applications sync apart:
sequence them with the CRDs first (a sync wave, or their Application first). **K2:** the operator writes the `status` of `modelendpoints` and `toolproviders`, which only a CRDs chart from K2 onward gives a subresource for. With an older CRDs chart the API server answers `404` to every such write. The operator logs a warning that says to install the CRDs chart. It retries with the back-off of an internal error (30 s, doubling, 10 minutes at most: not every 5 s). It reconciles every agent as before, so nothing is lost but the status until the chart is there.

**Activity (ANR-1030b).** What changes for an install that had `activity` in its values (or in its file):
- `activity.port` of **8080** (the old default) and any port below 1024 are now refused, **even with activity disabled**, by `helm template` and by the operator's file at load (exit 78). The default is 8081.
- `enabled: true` in the operator's file now needs `agentTokensSecret` and `operatorPod`; the chart renders both. `agentTokensSecret` defaults to `activity.tokenSecret`; with **more than one** watched namespace the chart refuses unless `activity.agentTokensSecret.name` is set explicitly, because that means "a copy of the Secret exists in every watched namespace" and the chart makes none (an agent whose Secret is missing fails with `CreateContainerConfigError`).
- `activity.to` must list the peers where the agents run, that is the namespaces of `watchNamespaces`; otherwise the polls time out, the operator logs a warning once per failure kind, and the agents stay awake.
- Turning it on **rolls every adam agent once**, `idleTimeout` or not, because the activity port is in the digest. Each agent gets the listener, and the drain (`drain.enabled`) asks a draining revision on it.
- Agents on images without the listener (the pin has it since ANR-1200) stay awake: the container ignores the port.
- An adam agent with **no `allowFrom`** now gets a NetworkPolicy. It admits only A2A (8080) and the operator on the activity port. Any other ingress to the agents' pods, a metrics scraper for one, is blocked: list it in `allowFrom`.

**Activator (AD-087).** An install that sets `activity.to` now gets an activator in each watched namespace: a Deployment, Service, ServiceAccount, Role, RoleBinding, NetworkPolicy and ConfigMap, all `<fullname>-activator`. The operator's file gains `activator.labels`. While the policy is on, the chart refuses an empty `activity.activator.allowFrom` (after the `api.config.defaults.allowFrom` fallback). The activator has no authentication, so the policy is its only guard. The operator's image does not change: the activator is its `activator` command. A sleeping agent's `<name>` Service now selects the activator. A request for a card the activator has never seen wakes the agent once and keeps the card.

**Generating the activity bearer in the cluster (the owner's convention, 2026-11-27).** The one bearer the operator and every agent share can be made where it is used and pushed to AWS Secrets Manager, rather than typed into a Secret by hand:

- an External Secrets **`Password` generator** makes it in the operator's namespace (or a one-shot Job writes a Secret), with `symbols` that leave out `,`: the operator refuses a token that holds one, because an agent splits `ACTIVITY_BEARER_TOKENS` on commas;
- a **`PushSecret`** in the operator's namespace pushes that Secret to the deployment's AWS Secrets Manager path;
- one **`ExternalSecret` per watched namespace** pulls the same property back under `activity.agentTokensSecret.name`, and one for the operator's own namespace under `activity.tokenSecret.name`: the chart makes none of these Secrets and reads the operator's from the file it mounts.

*Unverified:* the generator's and `PushSecret`'s exact names and fields are External Secrets Operator's and were not checked against its documentation here; what this chart and `bin/operator` implement is the one bearer, the comma it refuses, and the names the copies must have. **The registry token is not generated by the system**: the orchestrator must know the same value, so it is provisioned, or pulled from AWS Secrets Manager as `externalSecrets.*` already does.

**K1, run pods:** the admission policy reads the parameter `claims` of each agent's `<service>-run-pods-policy` ConfigMap and falls back to `claim` when there is none, which is what an operator before K1 wrote: upgrade the chart and the operator's image together (one release). Between the new policy and the new operator's first pass over an agent its run pods are admitted for the work claim alone, not refused; the pass rewrites the ConfigMap, whatever the agent's digest.

## Further sections

These sections are on pages of their own:

- [Values](docs/values.md#values)
- [Rights](docs/values.md#rights)
- [Run pods](docs/run-pods.md#run-pods)
- [The sandboxed runtime (K14a)](docs/run-pods-what-a-person-must-know.md#the-sandboxed-runtime-k14a)
- [The registry and its token](docs/run-pods-what-a-person-must-know.md#the-registry-and-its-token)
- [The Platform API](docs/platform-api.md#the-platform-api)
- [The pod-minute meter (ANR-1103, AD-069)](docs/platform-api-workload-listener.md#the-pod-minute-meter-anr-1103-ad-069)
- [The usage ingest is removed (AD-069)](docs/platform-api-workload-listener.md#the-usage-ingest-is-removed-ad-069)
- [Leader election (K7)](docs/leader-election-and-releases.md#leader-election-k7)
- [The image](docs/leader-election-and-releases.md#the-image)
- [Releases](docs/leader-election-and-releases.md#releases)
- [The configuration file](docs/leader-election-and-releases.md#the-configuration-file)
- [The default agent image](docs/leader-election-and-releases.md#the-default-agent-image)
- [Tests](docs/tests-and-limits.md#tests)
- [Known limitations](docs/tests-and-limits.md#known-limitations)
- [What is not proven](docs/tests-and-limits.md#what-is-not-proven)
