# Scrape metrics

The operator and the Platform API each serve `/metrics` in the Prometheus text format. This page says what they export, and turns on the `ServiceMonitor`s that a Prometheus Operator reads.

Both `ServiceMonitor`s are **off by default**. With them off, the chart renders none, and a cluster without the Prometheus Operator CRDs installs as before.

Two Grafana dashboards read these series: [Dashboards](dashboards.md).

Install the operator first: [Install the CRDs and the operator](../deploy/install.md). The API part needs [Turn on the Platform API](../deploy/platform-api.md).

## What the operator exports

`/metrics` is on port 9090 of the operator pod. It holds counters and gauges, written by hand with no client library. A series appears the first time it is counted, so a fresh pod shows few lines. A counter is per process and starts again at 0 when the pod restarts; a gauge is replaced, and the leader clears the ones it publishes when it stops leading.

| Series | Labels | Counts |
|---|---|---|
| `aap_reconcile_total` | `controller`, `result` | Reconcile passes. `controller` is `agentservice`, `agentconfig`, `modelendpoint` or `toolprovider`. `result` is `ok` or `error` |
| `aap_reconcile_errors_total` | `controller`, `class` | Failed passes. `class` is `transient`, `conflict`, `invalid`, `not_found`, `unsupported`, `internal` or `other` |
| `aap_reconcile_timeouts_total` | `controller` | Passes cut short for taking too long |
| `aap_status_patches_total` | `controller` | Status writes |
| `aap_service_state_changes_total` | `state` | Agents whose state changed, by the new state: `Ready`, `Degraded`, `Suspended` or `Blocked` |
| `aap_runtime_signals_total` | none | Ids heard from the runtime provider's watch |
| `aap_tool_probe_total` | `controller`, `result` | MCP probes of a `ToolProvider`, by `result`: `Probed`, `NeedsHeader`, `Invalid`, `Unreachable`, `NotMcp` or `Timeout`. `Reachable` is a condition of the object's status, which a dashboard cannot query, so the outcome is counted here as well (ANR-1520) |
| `aap_services_deleted_total` | none | Agents whose workload and store the finalizer released |
| `aap_retention_purged_total` | none | Retained databases and volumes the retention sweep deleted |
| `aap_agent_sleeps_total` | none | Agents scaled to zero because they reported no work. Counted when the record `status.sleep` is written, just before the scale-down (it can undercount by one if the write reaches the server and the pass then times out) |

Two **gauges** are the operator's own, not a component's (AD-080, ANR-1551). A gauge says what is true now, and the leader publishes both: a follower clears them rather than repeating the last value it saw, so a panel can tell a real reading from a stale one.

| Series | Labels | Says |
|---|---|---|
| `aap_leader_lease_transitions` | none | The API server's `leaseTransitions` on the `Lease` the election holds, sampled by the **leader only**. A gap means no leader; a deployment without leader election has no `Lease` and no series. |
| `aap_run_pods_quota` | `state` (`used` or `hard`) | Run pods in use and what the quota allows in all, summed over the namespaces the operator watches. Read back every 30 s, and only with `runPods` on (that is when the `Role` grants `list` on `resourcequotas`). No `namespace` label: the panel is the deployment's total. |

With the pod-minute meter on ([Turn on the pod-minute meter](../deploy/metering.md)), seven more series appear, in the same place:

| Series | Labels | Counts |
|---|---|---|
| `aap_meter_events_total` | none | Pod-minute lines handed to the sink (the sink queues them; delivery to the collector is its own) |
| `aap_meter_unattributed_total` | `reason` | Pod-minutes that made no line. `reason` is `no-weight`, `unknown-node-type`, `unknown-account`, `no-identity`, `no-end` or `no-start`. `no-identity` is a run pod without its run id, and a pod labelled as an agent whose owner chain does not end at an `AgentService` (ANR-1327) |
| `aap_meter_backfill_skipped_total` | none | Pod-minutes older than the 24 h backfill bound, skipped |
| `aap_meter_send_failures_total` | none | Lines the sink refused (its queue was full or closed): the minute is held and sent again |
| `aap_meter_invalid_total` | none | Lines the sink called invalid: a bug, dropped and never retried |
| `aap_meter_account_failures_total` | none | Times the broker could not answer (a `401`, a `5xx`, a timeout): the pod's minutes are held for the next pass |
| `aap_meter_owner_failures_total` | none | Times an agent pod's owner chain could not be read (a `5xx`, a timeout): the minutes are held for the next pass (ANR-1327) |

Only the leading replica counts them. A pod of an agent makes no line: only run pods carry the size-weight annotation, so it stops at `no-weight` (its account is read from `AgentService.spec.account`, AD-073; its weight is ANR-1045), and before that its identity is the `AgentService` its owner chain ends at, not its labels (ANR-1327). The sink's own counters appear too while `metering.enabled` is true (ANR-1194), in the same place:

| Series | Type | Counts |
|---|---|---|
| `aap_meter_sink_queued_total` | counter | Events the sink took into its queue |
| `aap_meter_sink_sent_total` | counter | Events the collector acknowledged (2xx) |
| `aap_meter_sink_dropped_queue_full_total` | counter | Events the sink refused because the queue was full (the meter holds the minute and sends it again) |
| `aap_meter_sink_refused_total` | counter | Events the collector refused for good (a 4xx other than 408/429, or a partialSuccess rejection); never sent again |
| `aap_meter_sink_retries_total` | counter | POST attempts that failed transiently and were repeated |
| `aap_meter_sink_unsent_at_shutdown_total` | counter | Events still unsent when the shutdown's deadline ran out |
| `aap_meter_sink_outcomes_dropped_total` | counter | Collector acknowledgements the sink dropped because the meter did not drain them (never while a meter runs) |
| `aap_meter_sink_queue_depth` | gauge | Events still held by the sink: the queue and the batch in flight |
| `aap_meter_sink_retrying_secs` | gauge | Seconds the current retrying episode has been in flight (0 when none; alert on any rise) |

When the meter's tombstone store is on (ANR-1198), ten more counters appear, in the same place:

| Series | Labels | Counts |
|---|---|---|
| `aap_meter_tombstones_written_total` | none | Tombstones written for pods found gone with minutes not known delivered |
| `aap_meter_tombstones_released_total` | none | Tombstones deleted because their minutes were acknowledged |
| `aap_meter_tombstones_restored_total` | none | Tombstones read when this replica began to lead (a crash or a failover left them to send) |
| `aap_meter_tombstones_expired_total` | none | Tombstones deleted because the 24 h backfill bound passed over them |
| `aap_meter_tombstones_unbacked_total` | none | Vanished pods that got **no** tombstone because the namespace's set is full (still metered from memory only) |
| `aap_meter_tombstones_unreadable_total` | none | Records in the tombstone store this version could not read (a newer replica's): kept as they are |
| `aap_meter_tombstones_refused_total` | none | Tombstone `ConfigMap`s refused as not the operator's (wrong labels, name, or an owner reference) |
| `aap_meter_tombstones_invalid_total` | none | Records that parsed but are not valid (a text a line cannot carry, a weight off the grid): dropped |
| `aap_meter_vanished_held_expired_total` | none | Vanished pods held in memory for want of a readable store whose minutes passed the 24 h bound |
| `aap_meter_tombstone_errors_total` | `op` | Reads (`op="load"`) and writes (`op="save"`) of the tombstone store that failed |

Alert on `aap_meter_sink_retrying_secs > 0` (the collector cannot be reached), on `aap_meter_sink_queue_depth` near `metering.collector.queue` (the queue is filling), and on a rising `aap_meter_sink_refused_total` (a batch the collector said no to). The names come from `crates/usage-otlp/src/stats.rs`; the values are the sink's `StatsSnapshot`, rendered on every `/metrics` request.

The names come from `crates/controller/src/metrics.rs`. The label values are fixed in the code: none of them is a name from your cluster.

With tracing on, the same endpoint also serves `aap_trace_enabled`, `aap_trace_spans_exported_total` and `aap_trace_spans_dropped_total{reason}`. They are in [Send traces to a collector](traces.md#is-it-working).

A real answer, read on 2026-11-27 from the replica that held the lease on a two-replica install:

```text
# HELP aap_reconcile_total Reconcile passes.
# TYPE aap_reconcile_total counter
aap_reconcile_total{controller="agentconfig",result="ok"} 8
aap_reconcile_total{controller="agentservice",result="ok"} 22
# HELP aap_runtime_signals_total Runtime ids reported by the provider's watch.
# TYPE aap_runtime_signals_total counter
aap_runtime_signals_total 46
```

The other replica, the follower, showed only `aap_runtime_signals_total 13`. A follower writes nothing, so it counts no passes ([Run two replicas](replicas.md)). Read every replica, not one. A `ServiceMonitor` selects a Service, and Prometheus scrapes each pod behind it as its own target: that is how Prometheus works, and it was not tried here.

## What the API exports

Two series, from `crates/platform-api/src/metrics.rs`:

| Series | Labels | Counts |
|---|---|---|
| `aap_api_requests_total` | `route`, `method`, `status` | Requests. `route` is a template of the API's route table (`/v1/agents/{name}`), or `unmatched`. `method` is `GET`, `PUT`, `DELETE`, `POST`, `HEAD`, `OPTIONS` or `other`. `status` is the number |
| `aap_api_auth_failures_total` | `reason` | Requests refused at authentication. The person's listener (a bearer JWT) reports `missing`, `unavailable`, `malformed`, `bad_signature`, `unknown_key`, `expired`, `wrong_issuer`, `wrong_audience` or `missing_claim`. The workload listener (a client certificate, AD-068) reports `cert_missing`, `cert_malformed`, `cert_bad_chain`, `cert_wrong_use`, `cert_expired`, `cert_unknown_identity`, `cert_no_identity` or `cert_unavailable`. Seventeen words, every one from a closed set |

Every label value is chosen by the API from a closed set. A path, a token, a name or a user id cannot reach a series. The endpoint has **no authentication**: a scraper learns route templates, status counts and the reasons of failures, and nothing else.

A real answer, from the API binary of the chart's pin run against a kind cluster, after one request with no token, one with a token that is not a JWT, and one to a path that is not a route:

```text
# HELP aap_api_auth_failures_total Requests refused at authentication, by reason.
# TYPE aap_api_auth_failures_total counter
aap_api_auth_failures_total{reason="malformed"} 1
aap_api_auth_failures_total{reason="missing"} 1
# HELP aap_api_requests_total Requests of the Platform API, by route template, method and status.
# TYPE aap_api_requests_total counter
aap_api_requests_total{route="/v1/me",method="GET",status="401"} 2
aap_api_requests_total{route="unmatched",method="GET",status="404"} 1
```

## Scrape into a collector

A collector (the OpenTelemetry Collector's `prometheus` receiver, or a Prometheus) reads the operator's `/metrics` (port 9090) and the API's `/metrics` (`api.metrics.port`, 9090 by default). The chart's two `ServiceMonitor`s — one for the operator, one for the API — are the way a Prometheus Operator scrapes them; a collector's `prometheus` receiver (or a target allocator) reads the same targets, or the pod endpoints directly when there is no Prometheus Operator. The two Grafana dashboards of [Dashboards](dashboards.md) query the same series, so a Prometheus that holds them and a collector that holds them read one another. K5's trace exporter is untouched: this is metrics, not traces; the pod-minute logs leave over the OTLP wire the meter adapter itself sends (AD-069), not over a scrape. **Logs are the third signal and take a third path**: the binaries write them to their container's log stream, and a collector's `filelog` receiver reads them ([Send logs to a collector](logs.md)).

## The values

The operator's block. `networkPolicy.metrics.allowFrom` says who may reach port 9090, and it is **required** once the `ServiceMonitor` is on while the operator's `NetworkPolicy` is enabled:

```yaml
networkPolicy:
  metrics:
    allowFrom:               # the Prometheus pods that may scrape :9090
      - namespaceSelector:
          matchLabels:
            kubernetes.io/metadata.name: monitoring
        podSelector:
          matchLabels:
            app.kubernetes.io/name: prometheus
metrics:
  serviceMonitor:
    enabled: true
    interval: 30s
    labels:
      release: kube-prometheus-stack   # the label your Prometheus selects ServiceMonitors by
```

The API's block. It does nothing unless `api.enabled` is true:

```yaml
api:
  metrics:
    allowFrom:               # the Prometheus pods that may scrape the API's metrics port
      - namespaceSelector:
          matchLabels:
            kubernetes.io/metadata.name: monitoring
        podSelector:
          matchLabels:
            app.kubernetes.io/name: prometheus
    serviceMonitor:
      enabled: true
      interval: 30s
      labels:
        release: kube-prometheus-stack
```

**Do not paste a second top-level `api:` or `networkPolicy:` block into the file.** YAML keeps the last one, so the first is dropped without a warning. With the `api:` block already in your file, the pasted `api:` replaces it: `helm template` still exits 0, and the render has no `aap-operator-api` object (run on 2026-11-27: 11 objects and none from `templates/api-*`, against 21 objects, 10 of them from `templates/api-*`, with the form below). Merge the keys under the `api:` and `networkPolicy:` you already have, or put them in a second file and pass both. Helm merges the maps. It replaces a list whole, so a list in the second file (`allowFrom`) replaces the first file's:

```sh
helm upgrade --install aap-operator deploy/operator --namespace aap-system \
  -f values.yaml -f metrics.values.yaml --wait
```

Replace the `monitoring` namespace and the `labels` with yours.

A peer that has only a `podSelector` means the pods of the release's own namespace. A Prometheus in another namespace needs a `namespaceSelector`.

### Confirm it works

1. **Read the endpoint itself.** Forward the port and ask. The port-forward does not go through the `NetworkPolicy`, so this proves the operator, not the policy:

   ```sh
   kubectl -n aap-system port-forward deploy/aap-operator 9090:9090 &
   curl -s http://127.0.0.1:9090/metrics
   kill %1
   ```

2. **Check what your Prometheus selects.** The `ServiceMonitor` is in the release namespace (`aap-system` here) and selects the Service there (`namespaceSelector.matchNames` in the render). Your Prometheus must be set to read `ServiceMonitor`s in that namespace. The `labels` you gave must match its `serviceMonitorSelector`. If the target never appears, look there first.
3. **Then alert on a few series,** for example a rising `aap_reconcile_errors_total`, or a rising `aap_trace_spans_dropped_total` when tracing is on. The thresholds are yours: nothing here proves one.

### What the chart makes

| Object | Name | When |
|---|---|---|
| Service | `aap-operator-metrics`, port `metrics` 9090 | Always. It gets the label `aap.vymalo.com/scrape: metrics` only while the `ServiceMonitor` is on |
| `ServiceMonitor` | `aap-operator` | `metrics.serviceMonitor.enabled` |
| Service | `aap-operator-api-metrics` | The API's metrics port is exposed: a peer in `api.metrics.allowFrom`, or the `ServiceMonitor` |
| `ServiceMonitor` | `aap-operator-api` | `api.enabled` and `api.metrics.serviceMonitor.enabled` |

The chart sets `fullnameOverride: aap-operator`, so these names do not follow your release name.

The API's port is **not exposed by default**. The file then has no `metricsListen`, and the binary listens on `127.0.0.1:9090`: you can reach it from inside the pod only. When it is exposed, it listens on every address of the pod, on `api.metrics.port` (9090). That port must differ from `api.port` (8080) and `api.healthPort` (8081). Peers in `api.metrics.allowFrom` reach it while `api.networkPolicy` is enabled **and your cluster enforces it**. Without enforcement, any pod that can reach the API pod can read it.

## What the chart refuses

Each row was run with `helm template`, with one change to the values above. The checks live in `_validate.tpl`, which `templates/servicemonitor.yaml` includes, and every chart refusal prints that template's location, not the check's — the exact line it prints is in [the agent page](../../../.agents/docs/guides/operate/metrics.md).

| Change | Exit | The chart says |
|---|---|---|
| `metrics.serviceMonitor.enabled` with no `networkPolicy.metrics.allowFrom` | 1 | `metrics.serviceMonitor.enabled needs networkPolicy.metrics.allowFrom: with none, the operator's NetworkPolicy drops the scrape (list the Prometheus pods or namespace, or set networkPolicy.enabled=false)` |
| `api.metrics.serviceMonitor.enabled` with no `api.metrics.allowFrom` | 1 | `api.metrics.serviceMonitor.enabled needs api.metrics.allowFrom: with none, the API's NetworkPolicy drops the scrape (list the Prometheus pods or namespace, or set api.networkPolicy.enabled=false)` |
| `api.metrics.port=8080` | 1 | `api.metrics.port must differ from api.port and api.healthPort: /metrics is a listener of its own, never the API's` |

Each one has a control that renders: the same values with the `allowFrom` added exit 0. Two more things were checked. With `networkPolicy.enabled=false` the operator's `ServiceMonitor` needs no peer, and exits 0. With `api.enabled` false, the API's `ServiceMonitor` is not rendered.

The binary has its own check. The file the chart renders for the API, with `metricsListen: 0.0.0.0:9090`, passes `api --check` (exit 0). The same file with `metricsListen` set to the API's port 8080 exits 1: `listen and metricsListen are both on port 8080: the API, the health endpoints and /metrics are three listeners and each needs a port of its own`.

## What proves it

| Check | Where | What it holds |
|---|---|---|
| `render-check.sh` | the `chart` job of [`operator-image.yml`](../../../.github/workflows/operator-image.yml) | Both `ServiceMonitor`s render from `tests/metrics.values.yaml`, which sets every metrics value. It holds the refusals above, each broken on purpose |
| kubeconform | the same job | That render is valid against the `ServiceMonitor` schema vendored in `deploy/operator/tests/schemas/monitoring.coreos.com/` |
| `api --check` | the `api-image` job | The file of that render, which carries `metricsListen: 0.0.0.0:9191`, is accepted by the API image |

Run for this page, on 2026-11-27: `helm template` rendered the operator block alone, the API block with the Platform API page's values, and both with the install page's values. kubeconform, strict, with the vendored schema, found every object valid: 8, 17 and 22 objects, exit 0. As a control, the operator's `ServiceMonitor` with `path` misspelt as `pathh` was refused (`additional properties 'pathh' not allowed`, exit 1). The operator's `/metrics` was read through a port-forward on a kind cluster. The API's was read from the API binary of the published image at the chart's pin, run on a workstation against the same cluster.

*The run this page was checked against, with its ids, is recorded in [the agent page](../../../.agents/docs/guides/operate/metrics.md).*

### What is unverified

- **A scrape by a real Prometheus.** The renders and the schema are what is checked. No job, and no run for this page, installed a Prometheus Operator and read a target from it ([the chart's README](../../../deploy/operator/README.md#metrics-and-servicemonitors)).
- **The API's `/metrics` through the chart's Service and policy.** The API binary was run directly. No job scrapes `aap-operator-api-metrics`.
- **Enforcement.** Whether `networkPolicy.metrics.allowFrom` keeps other pods out depends on your CNI. No job here tests a refused scrape.
