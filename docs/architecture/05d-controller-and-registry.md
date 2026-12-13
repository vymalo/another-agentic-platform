# 5d. The controller, the registry and the agent front

This is the library behind the operator. It holds the reconcilers and the loops that run beside them. It also holds the registry
that lists agents, and the pieces that put agents to sleep and wake them. Back to [the building block view](05-building-block-view.md).

## The controller

[`aap-controller`](../../crates/controller/README.md) is generic over `RuntimeProvider` and `StoreProvisioner`. No
Kubernetes type is in a port signature, and the binary `bin/operator` names the provider types. It holds the
reconcilers of the four kinds and five loops that run beside them. Every pass and every loop writes only while this
replica leads ([`aap-leader-kubernetes`](../../crates/leader-kubernetes/README.md)).

```mermaid
flowchart LR
  accTitle: C4 component view of aap-controller
  accDescr: The reconcilers and the loops of the controller crate, what each one reads and writes, and the ports and adapters it uses.
  subgraph ctl["aap-controller [Container: library crate]"]
    direction TB
    svc["Service and config reconcilers<br/>[Component: service, config, derive]<br/>Resolve, apply, set conditions and state"]
    shared["Shared-kind reconcilers<br/>[Component: shared]<br/>Status of ModelEndpoint and ToolProvider"]
    idle["Idle loop<br/>[Component: sleeper, sleep, wake]<br/>Proposes sleep, plans the sleep record"]
    meter["Pod-minute meter<br/>[Crate aap-meter, plus the tombstones adapter]<br/>Counts minutes, sends events"]
    ret["Retention sweep<br/>[Component: retention]<br/>Deletes kept data after the period"]
    quota["Quota gauge<br/>[Component: quota]<br/>Publishes the run pods quota"]
    dir["ReflectorDirectory<br/>[Component: directory]<br/>AgentDirectory over the caches"]
  end
  ports["aap-ports<br/>[Library]<br/>RuntimeProvider, StoreProvisioner, ActivitySource, LeaderElection"]
  usage["aap-usage<br/>[Library]<br/>UsageSink, AccountSource, TombstoneStore"]
  k8s["Kubernetes API server<br/>[External]"]
  svc -->|"Applies through RuntimeProvider and StoreProvisioner"| ports
  svc -->|"Writes status, server-side apply"| k8s
  shared -->|"Writes status when it differs"| k8s
  idle -->|"Polls through ActivitySource"| ports
  idle -->|"Leaves a mark the service reconciler reads"| svc
  meter -->|"Sends events through UsageSink"| usage
  meter -->|"Lists pods, keeps tombstones in ConfigMaps"| k8s
  ret -->|"Purges through the two ports"| ports
  quota -->|"Reads ResourceQuotas"| k8s
  dir -->|"Reads the reflector caches"| svc
```

| Component | Source files | What it does |
|---|---|---|
| Service and config reconcilers | `service`, `config`, `context`, `derive`, `pass`, `error` | One pass per object: finalizer, `resolve`, store, runtime, conditions and state, Events, the deletion policy, and back-off by error class. `derive` is the pure part that turns what a pass saw into conditions and a state. |
| Shared-kind reconcilers | `shared`, `watches` | Judge each `ModelEndpoint` and `ToolProvider` alone, find the services that use it, and write its status only when it changed. With the tool probe on, they also write the `Reachable` condition. |
| `ReflectorDirectory` | `directory` | The `AgentDirectory` over the reflectors' caches, for the registry. |
| Idle loop | `idle::{sleeper, sleep, wake}` | Polls each agent that may sleep, decides when one has been idle long enough, and plans its sleep record. See [5e](05e-sleep-wake-and-meter.md). |
| Pod-minute meter | the crate `aap-meter`, wired by `Operator::with_meter`; `tombstones` (its ConfigMap adapter) stays here | Counts the whole minutes each run pod and agent pod ran, and sends one event per minute. Off unless `metering.enabled` is set. It counts through `aap-meter`'s `Counters` seam, which the controller's `Metrics` implements. See [5e](05e-sleep-wake-and-meter.md). |
| Retention sweep | `retention` | An hourly sweep. It deletes the store and the volume claims that a deleted `Retain` agent left behind, once the retention period has passed (90 days by default; `0` turns it off). It never deletes the data of a running agent. |
| Run pods quota gauge | `quota` | Reads back the `ResourceQuota`s the operator made for run pods and publishes the sum over the watched namespaces as `aap_run_pods_quota`. It runs only while this replica leads, and only when the deployment has run pods. |
| Metrics and leader gauge | `metrics`, `leader_gauge` | Counters in Prometheus text with no client library, and the gauge of the election's transitions. |

## The registry, the probe and the agent front

| Path | What |
|---|---|
| [`crates/registry`](../../crates/registry/README.md) | `aap-registry`: the `agent-registry/v1` document builder and an axum router: one static bearer compared in constant time, strong `ETag` and `304`, `Cache-Control: private, max-age=30`, a refusal rather than a truncation past 500 items or 1 MiB; the system's reader is vendored in its tests |
| [`crates/tool-probe`](../../crates/tool-probe/README.md) | `aap-tool-probe` (K3b, AD-053): the MCP probe of a `ToolProvider`: `initialize` and `tools/list` over Streamable HTTP, a JSON or SSE answer, at most 64 tool names, a closed set of reasons for the `Reachable` condition, and a stub server in its testkit |
| [`crates/activity-http`](../../crates/activity-http/README.md) | `aap-activity-http` (AD-058, P2c): the `ActivitySource` over an agent's `GET /internal/activity` with the agents' bearer; an error is never idleness, no proxy and no redirect; also `HttpRevisionActivity`, the `RevisionActivity` over `GET /internal/activity/revision` of a revision's Service (R4b): only `openRuns: 0` is drained |
| [`crates/activator`](../../crates/activator/README.md) | `aap-activator` (AD-058, P3b): the activator as a library, an axum router over the `Waker`, `Upstream` and `CardSource` ports: the card answered with no wake (a card never seen for a sleeping agent takes the wake path and is kept, AD-087), one wake per agent, each request forwarded once, `503` with `Retry-After` at the deadline; no Kubernetes code |
