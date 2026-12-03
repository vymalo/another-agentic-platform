# Scrape metrics: The values

This page is part of [Scrape metrics](../metrics.md).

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

Each row was run with `helm template`, with one change to the values above. The checks live in `_validate.tpl`, which `templates/servicemonitor.yaml` includes, and every chart refusal prints that template's location, not the check's — the exact line it prints is in [the agent page](../../../../.agents/docs/guides/operate/metrics.md).

| Change | Exit | The chart says |
|---|---|---|
| `metrics.serviceMonitor.enabled` with no `networkPolicy.metrics.allowFrom` | 1 | `metrics.serviceMonitor.enabled needs networkPolicy.metrics.allowFrom: with none, the operator's NetworkPolicy drops the scrape (list the Prometheus pods or namespace, or set networkPolicy.enabled=false)` |
| `api.metrics.serviceMonitor.enabled` with no `api.metrics.allowFrom` | 1 | `api.metrics.serviceMonitor.enabled needs api.metrics.allowFrom: with none, the API's NetworkPolicy drops the scrape (list the Prometheus pods or namespace, or set api.networkPolicy.enabled=false)` |
| `api.metrics.port=8080` | 1 | `api.metrics.port must differ from api.port and api.healthPort: /metrics is a listener of its own, never the API's` |

Each one has a control that renders: the same values with the `allowFrom` added exit 0. Two more things were checked. With `networkPolicy.enabled=false` the operator's `ServiceMonitor` needs no peer, and exits 0. With `api.enabled` false, the API's `ServiceMonitor` is not rendered.

The binary has its own check. The file the chart renders for the API, with `metricsListen: 0.0.0.0:9090`, passes `api --check` (exit 0). The same file with `metricsListen` set to the API's port 8080 exits 1: `listen and metricsListen are both on port 8080: the API, the health endpoints and /metrics are three listeners and each needs a port of its own`.
