# Send traces to a collector: Is it working?

This page is part of [Send traces to a collector](../traces.md).

## Is it working?

With tracing on, `/metrics` of each component says so:

```text
# TYPE aap_trace_enabled gauge
aap_trace_enabled 1
# TYPE aap_trace_spans_exported_total counter
aap_trace_spans_exported_total 0
# TYPE aap_trace_spans_dropped_total counter
aap_trace_spans_dropped_total{reason="export_failed"} 2
```

- `aap_trace_enabled 1`: tracing runs. `0`: a tracing setting was given and was refused, so tracing is off. No `aap_trace_*` line at all: no tracing setting was given.
- `aap_trace_spans_dropped_total{reason}` is `queue_full`, `export_failed`, `rejected`, `shutdown` or `flush_deadline`.

These lines are excerpts of a real answer: the API binary was run on 2026-11-27 with `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT` pointing at a closed port, and one request was sent to it. It logged one warning, `trace spans are not reaching the collector: batches are dropped and counted in aap_trace_spans_dropped_total, and the export backs off`, and counted its spans as `export_failed` (2 in that run). With `OTEL_EXPORTER_OTLP_PROTOCOL=grpc` added, it logged `tracing is off: a tracing setting was refused` with the variable and the reason, kept serving (`GET /v1/me` answered `401`), and its `/metrics` said `aap_trace_enabled 0`.

The exporter never blocks a request or a pass. Its queue holds 2048 spans. A full queue drops the span and counts it. A failed export drops its batch and counts it, with no retry, and the wait before the next try doubles from 1 s to 60 s.

## What a span holds, and never holds

A span can say only what the closed list in [`crates/trace/README.md`](../../../../crates/trace/README.md) allows. An attribute is a variant of one enum, so no code can set a key outside the list.

**The operator's spans** hold: the controller, the object kind, its namespace and name, the step (`config.read`, `store.ensure`, `store.release`, `runtime.ensure`, `runtime.status`, `runtime.endpoints`, `runtime.delete` or `status.patch`), the agent's state, the result (`ok`, `error` or `timeout`), and, on a failure, the **class** of the error.

**The API's spans** hold: the method, the **route template** (`/v1/agents/{name}`, never the path), the status code, the closed words of an authentication or permission failure, the slug of a problem answer (`aap.problem.type`) and the class of an error (`error.type`). No agent name is in an API span.

**Never in a span:** a token or a header value, a body or a form value, a secret or a Secret's name, a URL, an agent's instructions, a tool's name or argument, the raw path, the user's subject (not even hashed). The operator and the API do not read an inbound `traceparent`, and none goes to the API server. The class of an error is recorded, never its text.

## What proves it

| Check | Where | What it holds |
|---|---|---|
| `chain-e2e`, step 6b | [`operator-image.yml`](../../../../.github/workflows/operator-image.yml) | A pinned OpenTelemetry Collector (`0.165.0`, pinned by digest in `deploy/operator/tests/e2e/otel-collector.yaml`) runs in kind. The operator and the API are told to send to it. Its log holds spans of the operator (a `reconcile agentservice` pass) and of the API (`GET /v1/agents`, by its template), through the egress rule of each policy. No secret and no token is in any log. `push` does not need this job |
| `cargo xtask chart render-checks` | the `chart` job | Off means not a trace in any render. On, the variables, the headers volume, the CA mount and the egress rule, each broken on purpose |
| `api --check` and `operator run --check` | `api-image` and `chart` | The rendered file of each (the API's, from the `otel` and `otel-ratio` shapes) is accepted by the images |
| `cargo nextest run` | `operator.yml`, job `test` | The pipeline against a test collector and a hanging one, and `testkit::assert_clean` on what a span holds |

*The run this page was checked against, with its ids, is recorded in [the agent page](../../../../.agents/docs/guides/operate/traces.md).*

Run for this page, on 2026-11-27: the two blocks above rendered with `helm template` alone and with the install, Platform API and metrics pages' values added. kubeconform, strict, found every object valid (7, 22 and 22 objects). The refusals in the two tables above were run, each with its control.

### What is unverified

- **A backend other than the OpenTelemetry Collector.** The e2e reads the Collector's `debug` log, and only as far as its greps read it ([the chart's README](../../../../deploy/operator/docs/platform-api-traces.md#traces-k5)).
- **A private CA.** The certificate setting is tested for what it reads and refuses. No test holds a TLS collector, and none holds that the bundle is the only trust.
- **Headers on the wire.** The e2e collector takes no header, and the record says so ([`otel-collector.yaml`](../../../../deploy/operator/tests/e2e/otel-collector.yaml)). That a collector received the operator's or the API's header from the Secret volume was not shown.
- **The upgrade of the headers key,** the rewrite from `name=value` to the value alone, on a cluster.
- **A flood of refused requests.** The API's spans are made before the guard, so refused requests are spans too, and a flood can push good ones out of the queue. That is why the sample above sets a small ratio. It is a design note in the README, not something that was tried.
