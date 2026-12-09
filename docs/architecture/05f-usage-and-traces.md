# 5f. Usage and traces

Two kinds of telemetry leave the operator and the Platform API. The usage side carries the pod-minute events that the
meter of the controller sends ([5e](05e-sleep-wake-and-meter.md)). The trace side carries spans. Each side is a seam with
a testkit and an adapter that speaks OTLP over HTTP. Back to [the building block view](05-building-block-view.md).

The meter asks an `AccountSource` which account a pod's minutes belong to. The operator routes by pod kind: a run pod goes
to `aap-usage-broker`, and an agent's own pod goes to `aap-usage-kubernetes`.

| Path | What |
|---|---|
| [`crates/usage`](../../crates/usage/README.md) | `aap-usage` (AD-069): the pod-minute event, the `UsageSink` seam (`send` never waits on a network) and the `AccountSource` seam (an opaque account id, never an e-mail), with a conformance testkit and in-memory fakes; the operator's meter sends to it, and its adapter [`crates/usage-otlp`](../../crates/usage-otlp/README.md) sends the events to the OpenTelemetry Collector as OTLP/HTTP JSON logs |
| [`crates/meter`](../../crates/meter/README.md) | `aap-meter` (AD-069): the pod-minute meter, moved out of the controller: the pure minute rules, the leader-gated loop over the pods with delivery tracking and tombstones, behind the `aap-usage` seams; it counts through a `Counters` seam, and the controller wires it (`Operator::with_meter`) |
| [`crates/usage-kubernetes`](../../crates/usage-kubernetes/README.md) | `aap-usage-kubernetes` (ANR-1100, AD-073): the `AccountSource` of an agent's own pod, reading `AgentService.spec.account` (a `get` the operator's `Role` already has); no Secret, no Node, nothing logged |
| [`crates/usage-broker`](../../crates/usage-broker/README.md) | `aap-usage-broker` (ANR-1103, AD-069): the `AccountSource` for a **run pod**. It asks the orchestrator's broker `GET <base>/internal/runs/<run>/account` with the meter's bearer and reads the person's opaque account id (never an e-mail). The run id is exactly one percent-encoded path segment, and no redirect or proxy is used. A `404 run_not_bound` or `422 account_not_opaque` means no account, so the minutes count as unattributed. Any other failure holds the minute until the next pass. An agent pod always gets no account here: that pod's account is `aap-usage-kubernetes`'s (AD-073), and `operator run` routes by pod kind. Nothing is logged |
| [`crates/usage-otlp`](../../crates/usage-otlp/README.md) | `aap-usage-otlp` (ANR-1102, AD-069): the `UsageSink` adapter. `send` never waits on the network: it queues the event, and one task batches the queue and posts OTLP/HTTP JSON logs to the OpenTelemetry Collector. It is written by hand on the workspace's `reqwest` with no SDK, and the operator composes it only with `metering.enabled` |
| [`crates/trace`](../../crates/trace/README.md) | `aap-trace` (K5, [§48a](README.md)): the closed span API (an attribute is a variant of one enum: no string key, no event, no link, no status message), the bounded pipeline (`Span::end` is a `try_send`, a failed export is dropped and counted), the `SpanExporter` seam and its testkit |
| [`crates/trace-otlp`](../../crates/trace-otlp/README.md) | `aap-trace-otlp` (K5): the OTLP/HTTP JSON exporter on reqwest 0.12 (no SDK, no tonic), the `OTEL_*` settings (headers from a file, never a variable), a test collector; off unless an endpoint is set |
