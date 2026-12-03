# aap-operator

The composition root of the operator (AD-020), binary `operator`. It names the types the libraries leave generic: the
Kubernetes runtime provider, the store provisioner and the controllers. Nothing else is in it.

```sh
cargo run -q -p aap-operator -- crdgen > deploy/crds/agents.vymalo.com.yaml   # regenerate the CRDs
cargo run -q -p aap-operator -- run --check --config config.example.yaml       # is the file one the operator can work with?
cargo run -q -p aap-operator -- run --config config.example.yaml               # the controllers, against KUBECONFIG or the cluster
```

| Subcommand | What |
|---|---|
| `crdgen` | Prints the CRDs of [`aap-api`](../../crates/api/README.md) as multi-document YAML on standard output, behind a two-line header that says it is generated |
| `run` | Composes `KubernetesRuntime` ([`aap-runtime-kubernetes`](../../crates/runtime-kubernetes/README.md)), `CnpgStore` ([`aap-store-cnpg`](../../crates/store-cnpg/README.md), which also serves a referenced Secret; `SecretStore` ([`aap-store-secret`](../../crates/store-secret/README.md)) without the `store-cnpg` feature) and the [`Operator`](../../crates/controller/README.md), serves health and metrics, and runs until SIGTERM or SIGINT, then lets the passes in flight finish |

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

## Cluster rights

Everything `run` does to the API, for the chart of S8 (a namespaced `Role`, §59a): the
[controller's](../../crates/controller/README.md) plus the
[provider's](../../crates/runtime-kubernetes/README.md), and with `store-cnpg` the
[store's](../../crates/store-cnpg/README.md#cluster-rights). **No right on Secrets**, and the shared kinds of the dashboard (`modelendpoints`, `toolproviders`) are read and watched, never written. With `runPods` the chart adds the run pods rows of the provider's table (`serviceaccounts`, `resourcequotas`, `rolebindings`, `bind` on one named Role, `delete` on pods): it makes the Role and the admission policy itself, and the operator has no `ClusterRole`. The provider looks for run pod objects to clear (`KubernetesRuntime::clearing_run_pods`) only with the settings: without them the operator has no right on those kinds, and looking would fail every reconcile.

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
