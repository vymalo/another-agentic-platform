# Send logs to a collector

The operator and the Platform API log to the **container's log stream**: one JSON object per line and per event, on stderr, which the kubelet writes to the node's log file. A collector reads those files and exports them over OTLP, exactly as it reads any other pod's.

There is **nothing to turn on here**, and no chart value: neither binary ships a logs exporter, and neither reads a variable for one. The application's logs are its output, and the transport is the collector's.

This is the third signal of the same story: [Scrape metrics](metrics.md) reads `/metrics`, [Send traces to a collector](traces.md) turns on the two exporters the binaries do have, and this page covers what is left.

## Look at the logs first

Before a collector, the plain way:

```sh
kubectl -n aap-system logs deploy/aap-operator --tail=50
kubectl -n aap-system logs deploy/aap-operator-api --tail=50
```

Both write to stderr, and `kubectl logs` reads it. A previous run of a pod is `--previous`.

The filter is the **file's**, not a variable. `log.filter` takes a `tracing` filter (`info,kube=warn,aap_controller=debug`) and is `info` when absent:

```yaml
log:
  filter: info
  format: json
```

`log.format` is `json` (the default: one object per line, no colour) or `text` (the human-readable line, with colour). The chart sets neither value, so a release logs JSON. A pod that needs the text line sets it in the file.

`RUST_LOG` is read by neither binary. The operator's file is `/etc/aap-operator/config.yaml` (the chart's ConfigMap `aap-operator`); the API's is the ConfigMap `aap-operator-api`. Change the key, then roll the pod: the subscriber is built once at start.

A JSON line carries `timestamp`, `level`, `fields` (the message and the event's fields), `target` and, inside a span, `span` and `spans`. The shape is *unverified* against a running install. In `text` format, a line of the operator looks like this:

```text
2026-11-27T15:42:10.512034Z  INFO aap_controller::operator: the caches are synced namespaces=aap-system
```

The API's request line carries the method, the route template, the status, the latency and the token's subject, in the request span:

```text
2026-11-27T15:42:11.907221Z  INFO request{method=GET route=/v1/agents subject=alice status=200 latency_ms=3}: aap_platform_api::trace: request
```

## Let a collector read them

The kubelet keeps each container's output in a file on the node, under `/var/log/pods/<namespace>_<pod>_<uid>/<container>/`. The OpenTelemetry Collector's **`filelog` receiver** reads them, and the **`k8sattributes` processor** attaches the pod's own attributes (namespace, pod, container, node) by asking the API server. That pair is the whole pipeline; no sidecar, no code change.

A smallest collector configuration, as a `ConfigMap` for a collector installed with its chart:

```yaml
receivers:
  filelog:
    include: [/var/log/pods/*_aap-system_*/*/*.log]
    start_at: end
    include_file_path: true
    operators:
      - type: container
        id: container-parser
processors:
  k8sattributes:
    auth_type: serviceAccount
    extract:
      metadata: [k8s.namespace.name, k8s.pod.name, k8s.container.name, k8s.node.name]
  batch: {}
exporters:
  otlphttp:
    endpoint: http://your-backend:4318
service:
  pipelines:
    logs:
      receivers: [filelog]
      processors: [k8sattributes, batch]
      exporters: [otlphttp]
```

Three things this configuration decides, and why:

- **`include_file_path: true`** keeps the file's path, which is how `k8sattributes` and a backend tell two containers apart when their lines look alike.
- **`start_at: end`** reads from now on. A collector that restarts with `beginning` re-reads every line still on the node and sends it twice; a backend that wants exactly once needs the receiver's `storage` on a volume, which is the collector's decision, not this platform's.
- **The `container` operator** splits the file's header line from the message, so the body is the line the binary wrote and not the kubelet's JSON wrapper.

The collector needs to see the node's `/var/log/pods` (a `hostPath` mount, which its chart sets) and a service account allowed to `get`, `list` and `watch` pods, namespaces and nodes for `k8sattributes`. Neither is this chart's: the platform ships no collector.

## What a line holds, and never holds

The binaries' log lines are written to be safe to ship, with **one thing that is personal data**:

- **The route template, never the path.** The API logs `/v1/agents/{name}`, not the name a request carried.
- **The token's `sub`, on the API's request line.** It is the caller's subject, as the issuer wrote it. That is the one identity in a log line, and the reason a logs backend is a place personal data lands: treat it as you treat any other personal data, and keep the backend's retention in mind.
- **No token, header, body or form value**, no secret key and no Secret's name, no URL with credentials.
- **The class of an error, never its text** when the text could quote a value the answer came from.
- **An agent's namespace and name** in the operator's lines, which is the object it reconciled, not a person.

The same rule holds for the spans, minus the subject: a span never carries one ([what a span never holds](traces.md#what-a-span-holds-and-never-holds)). A log line is written by the code that has the value, so the rule is kept by construction and reviewed with the code, not enforced by the collector. **A collector does not redact**: a line that carries a value is sent as it is. If your deployment adds a log line of its own through an agent's or a tool server's image, that image's output is yours to judge.

## Two streams that are not this one

- **The pod-minute meter's events** are OTLP/HTTP JSON **logs**, sent by the operator's own exporter when `metering.enabled` is on ([Turn on the pod-minute meter](../deploy/metering.md)). Those lines are usage records with an opaque account, not the operator's log, and they go to the endpoint the meter names — not to the pipeline above.
- **Kubernetes Events** about an agent (the ones [Find why an agent is not Ready](not-ready.md) reads) are objects in the API server, not log lines. A collector can read them with the `k8sobjects` receiver; that is a different signal.

## Is it working?

```sh
kubectl -n observability logs deploy/otel-collector --tail=20
```

The collector says it started its `logs` pipeline, and a backend that receives OTLP shows lines whose `k8s.container.name` is `operator` or `api`. The controls, in order:

1. `kubectl logs deploy/aap-operator` shows the line, so the binary logs at all.
2. The collector's log shows no `filelog` error for the glob: a pattern that matches nothing is silent in some versions, so check a backend's count.
3. The line in the backend carries `k8s.pod.name`, so `k8sattributes` reached the API server.

The platform adds no metric for this: there is no counter of log lines, because no component of the platform sends them.

## Why not an exporter in the binaries

Recorded as [AD-079](../../architecture/11-decisions.md#ad-079--logs-are-read-by-a-collector-not-exported-by-the-platform), for the owner to confirm. In short: the binaries already write what an operator reads, the collector is the component that speaks the wire format, and a hand-rolled OTLP logs encoder would be a second protocol to own beside the traces' (K5). The meter's logs are the one exception, and it is a usage record with a contract of its own (AD-069).

*What this page was checked against, the code paths behind each claim, and the gates are recorded in [the agent page](../../../.agents/docs/guides/operate/logs.md).*
