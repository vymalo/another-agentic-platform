# aap-operator

The composition root of the operator (AD-020), binary `operator`. It names the types the libraries leave generic: the
Kubernetes runtime provider, the store provisioner and the controllers. Nothing else is in it.

```sh
cargo run -q -p aap-operator -- crdgen > deploy/crds/agents.vymalo.com.yaml   # regenerate the CRDs
cargo run -q -p aap-operator -- run --check --config config.example.yaml       # is the file one the operator can work with?
cargo run -q -p aap-operator -- run --config config.example.yaml               # the controllers, against KUBECONFIG or the cluster
cargo run -q -p aap-operator -- activator --check --config activator.config.example.yaml   # the same for the activator's file
cargo run -q -p aap-operator -- activator --config activator.config.example.yaml           # the activator, for one namespace
```

| Subcommand | What |
|---|---|
| `crdgen` | Prints the CRDs of [`aap-api`](../../crates/api/README.md) as multi-document YAML on standard output, behind a two-line header that says it is generated |
| `run` | Composes `KubernetesRuntime` ([`aap-runtime-kubernetes`](../../crates/runtime-kubernetes/README.md)), `CnpgStore` ([`aap-store-cnpg`](../../crates/store-cnpg/README.md), which also serves a referenced Secret; `SecretStore` ([`aap-store-secret`](../../crates/store-secret/README.md)) without the `store-cnpg` feature) and the [`Operator`](../../crates/controller/README.md), serves health and metrics, and runs until SIGTERM or SIGINT, then lets the passes in flight finish |
| `schema` | Prints the JSON Schema of the operator's file, as [`config.schema.json`](config.schema.json) holds it (a test fails when the two differ) |
| `activator` | The activator of AD-058 and AD-087 (same image and release as the operator): the router of [`aap-activator`](../../crates/activator/README.md) over the adapters of [`aap-activator-kubernetes`](../../crates/activator-kubernetes/README.md), for **one namespace**. `--config` (default `/etc/aap-activator/config.yaml`) and `--check` work as `run`'s, with the same exit codes (0, 78 for a file that is refused, 1 for one that cannot be read). See *The activator* |
| `activator-schema` | Prints the JSON Schema of the activator's file, as [`activator.config.schema.json`](activator.config.schema.json) holds it |

Libraries use `thiserror`; this binary uses `anyhow` (and has no error type of its own). **Leader election is off by
default** — §59a's one replica, and every pass writes. With it on (K7a, `leaderElection.enabled`) several replicas
may run: each keeps its caches, serves health, metrics and the registry, and only the holder of a
`coordination.k8s.io/v1` `Lease` writes (see *Leader election*).

## Traces (K5)

Traces are **off** unless the file's `telemetry.otlp.endpoint` is set, and then no task, queue or series exists. The section
is the same settings as the standard `OTEL_*` variables, read by `aap-trace-otlp`
([README](../../crates/trace-otlp/README.md)): the endpoint is used as written, `sampler` is `always_on`, `always_off` or
`traceidratio` (with `samplerRatio`), `headers` is a map of header name to a reference (a mounted file, or a variable) and
`certificate` is the exporter's only trust. A header needs an `https` endpoint (a token in clear is a token given away). A
section the exporter cannot use is **refused with the file** (exit 78, naming `telemetry.otlp.<key>`), which is what `--check`
catches. A **file** the section names that cannot be read never stops the operator: one `warn` line (`tracing is off`, the
setting and a fixed reason, never the value) and it runs with tracing off. `run` starts tracing at its top, **before** it asks
the cluster anything, and flushes the spans still queued (at most 3 s) on every way out that returns, an error included (not when
the main future panics), inside the 30 s of `terminationGracePeriodSeconds`. `POD_NAME` and `POD_NAMESPACE` (the chart sets them
from the downward API when tracing is on) name the resource. When on, `/metrics` also has `aap_trace_spans_exported_total` and
`aap_trace_spans_dropped_total{reason}` after the controllers' series, with `aap_trace_enabled 1`; with a trace section set and
tracing off it has `aap_trace_enabled 0` alone; with none the text is what it was. The spans are the controllers'
([README](../../crates/controller/README.md)); §48a has the rest. `tests/trace_env.rs` runs the built binary with a section it
refuses and with references it cannot read: the first exits 78, the second warns once, never prints the value, and goes on to the
cluster; the `OTEL_*` variables of the environment (BuildKit's) change nothing.

## Leader election (K7a)

Off by default. On, the binary is one candidate of an election whose lease is `leaderElection.namespace` /
`leaderElection.name`, through [`aap-leader-kubernetes`](../../crates/leader-kubernetes/README.md)
(`LeaseElection`); off, it is an `AlwaysLeader`, which asks nothing of the cluster.

What the replica does, whatever the election says: it connects, lists and watches every namespace it was told to
watch, serves `/healthz` and `/readyz` (200 once its caches have listed — **a follower is ready**), `/metrics`, and
the registry on its 15 s refresh. What only the holder does is **write**: every reconcile pass of the four
controllers asks `is_leader()` first, and a follower returns `Ok(Action::requeue(30 s))` with no request that
changes anything ([the controller's README](../../crates/controller/README.md#leader-election-k7a)).

The campaign is a task beside the controllers, on the same SIGTERM/SIGINT: the signal is read **once**, in a task
that logs `shutting down`, sets the flag the exit code is decided from and sends the stop that the controllers,
the two servers, the registry and the campaign all listen to. On the way out the holder **releases the lease**
(clears `holderIdentity`, best effort within two seconds), so the next replica does not wait for it to expire; the
binary then waits up to five seconds for that release, and then gives the controllers up to ten seconds to finish
the passes in flight (the campaign's `run` ends with the stop, so it is the arm that wins the shutdown and the
drain is what keeps a SIGTERM from dropping a pass).

The candidate's identity is `POD_NAME` (the chart sets it from the downward API), else `HOSTNAME`, else a refusal:
a `holderIdentity` of `""` would make two replicas look like one, and they would renew each other's lease.

The timings must satisfy `retry < renew < lease`, each at least a second, or `run` refuses to start naming the
three keys. **The pass limit and the lease margin**: with the election on, the chart caps
`reconcile.timeoutSecs` at 4 s, below `lease - renew` (5 s with the defaults), so a pass that started before
the loss is bounded; a longer pass needs a longer lease (K7a). A deployment that turns the election on without the
chart's cap makes that choice itself: the binary's own default is 60 s, longer than the 15 s lease.

## The activator

`operator activator` reads one file, as `run` does (AD-064). [`activator.config.example.yaml`](activator.config.example.yaml) shows every key
with its default. An unknown key is refused at every level, and the file holds no secret. `namespace` is the only key with no default.

* **Ports.** `listen.port` (8080) serves the agents' traffic: every path and method. `listen.metricsPort` (9090) serves `/metrics` (the
  router's counters), `/healthz`, and `/readyz`, which turns true once the cards of the namespace have been listed. Both listen on every address.
* **Stop.** SIGTERM or SIGINT stops it. Connections still open get at most 25 s.
* **Names.** `hosts.hostSuffix` (`.svc`) is what a request's `Host` must end in after `<name>.<namespace>`. An agent is forwarded to
  `<name>-direct.<namespace><hosts.clusterSuffix>:<hosts.a2aPort>` (`.svc` and 8080).
* **Limits.** The `router` and `cards` sections hold the router's provisional limits.
* **No authentication.** AD-058 gives the activator none. Put it behind a NetworkPolicy that admits only the callers that may reach the agents.

The operator's own file gains an `activator` section. `activator.labels` names the labels that every one of the activator's pods carries. They
become the selector of an agent's Service while the agent sleeps, and the peer that its NetworkPolicy admits to `<name>-direct`. Labels are never
empty.

**`activity.enabled` without `activator` stops the operator at start.** The exit code is 78, and `run --check` says the same. So no agent sleeps
without something to wake it. With the section set, every agent that can sleep also gets its `<name>-direct` Service (the controller's
`Options::activator`).

## Cluster rights

The activator's own rights are its chart's, not this table's. It needs `get`, `list`, `watch` and `patch` on `agentservices` in its namespace, and the chart adds `get` on `agentservices/status`; nothing else ([`aap-activator-kubernetes`](../../crates/activator-kubernetes/README.md#what-the-cluster-must-grant)).

Everything `run` does to the API, for the chart of S8 (a namespaced `Role`, §59a): the
[controller's](../../crates/controller/README.md) plus the
[provider's](../../crates/runtime-kubernetes/README.md), and with `store-cnpg` the
[store's](../../crates/store-cnpg/README.md#cluster-rights). **No right on Secrets**, and the shared kinds of the dashboard (`modelendpoints`, `toolproviders`) are read and watched, never written. With `runPods` the chart adds the run pods rows of the provider's table (`serviceaccounts`, `resourcequotas`, `rolebindings`, `bind` on one named Role, `delete` on pods): it makes the Role and the admission policy itself, and the operator has no `ClusterRole`. The provider looks for run pod objects to clear (`KubernetesRuntime::clearing_run_pods`) only with the settings: without them the operator has no right on those kinds, and looking would fail every reconcile.

A route provider of kind `ingress` (the file's `routes.providers`, AD-090) adds `get`, `list`, `patch`, `create` and `delete` on `ingresses` ([the provider's](../../crates/route-ingress/README.md#what-the-cluster-must-grant)). The rights on `agentroutes` are the controller's. With no provider the operator watches no route.

One exception: the chart's `sharedPostgres.enabled` adds `create` and `delete` on Secrets, and never `get`, `list` or `watch` (AD-024, amended). [Details](../../deploy/operator/docs/shared-postgres.md).

## The CRDs are a checked-in file

[`deploy/crds/agents.vymalo.com.yaml`](../../deploy/crds/agents.vymalo.com.yaml) is the output of
`crdgen`, byte for byte. Change a type in `aap-api`, regenerate, commit both. Two checks hold it:
`cargo test -p aap-operator` (`tests/cli.rs`) and the `crds-drift` job of
[`.github/workflows/operator.yml`](../../.github/workflows/operator.yml).

## Kept in the context repository

These sections of this page moved on 2026-12-03 to the private context repository, with the long form of the
architecture:

- `run`: the configuration file
- Tests
