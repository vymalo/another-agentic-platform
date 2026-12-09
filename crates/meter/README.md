# aap-meter

The pod-minute meter of the operator (ANR-673, AD-069), apart from the reconcilers. Every period the leader lists the run
pods and the operator's own pods. It works out the whole minutes each ran that it has not sent yet. It hands one
`PodMinuteEvent` per minute to a `UsageSink`, for the account an `AccountSource` names. It moved here from
[`aap-controller`](../controller/README.md); the operator wires it in (`Operator::with_meter`), and **this crate does not
depend on `aap-controller`**. It depends on [`aap-usage`](../usage/README.md) (the sink, the account source and the
tombstone store it works against) and [`aap-ports`](../ports/README.md) (`LeaderElection`).

| Item | What |
|---|---|
| `metering` | the pure part: `PodFacts` in, the minutes due and the reasons a minute makes no line (`Unattributed`) out. No clock, no client, no I/O. `aap_controller::metering` is the same module |
| `Meter::new(sink, accounts, config, counters)` | the cursors and what the meter sends to and asks. `with_outcomes` (the collector's acknowledgements, ANR-1151), `with_tombstones` (the facts of vanished pods, ANR-1198), `with_owners` (an agent pod's owner chain, ANR-1327), `with_continue`. `pass`, `close_vanished`, `restore`, `replay` and `settle` are what one look at the pods calls |
| `MeterConfig`, `DEFAULT_PERIOD`, `DEFAULT_SKEW_SECS`, `DEFAULT_PASS_DEADLINE`, `MAX_EVENTS_PER_PASS`, `MAX_OWNER_DEPTH` | the settings and their defaults |
| `run(MeterLoop, period, stop)` | the loop: a follower lists nothing and sends nothing; a leader reads the tombstones, then lists and sends |
| `SinkFn`, `AccountFn`, `OutcomesFn`, `OwnerFn`, `TombstonesFn`, `erase_sink`, `erase_sink_with_outcomes`, `erase_accounts`, `erase_tombstones`, `kube_owners`, `facts_of` | the seams behind pointers, so the operator is not generic over them, and the Kubernetes owner lookup and pod reader |
| `Counters` | the seam the meter counts through (`inc`, `add`). `aap-controller`'s `Metrics` implements it, so the series are in the operator's scrape |
| `metric` | the names of the `aap_meter_*` series. `aap_controller::metric` re-exports them; the dashboards check reads them here |

The cursors and the last facts of each pod are **in memory**. The API server no longer remembers a pod that vanished,
so its facts go to the `TombstoneStore` first. The `ConfigMap` adapter is `aap_controller::KubeTombstones`.
The rules (minutes, backfill bound, skew, owner chain, tombstones) are in the module docs of `meter.rs` and `metering.rs`.

## Features

| Feature | What |
|---|---|
| `testkit` | `MemoryCounters`, `Counters` in memory with a `get`, for a test that drives a `Meter`. Off by default |

## Tests

`cargo test -p aap-meter`:

* `src/metering/tests.rs` (17 cases): the minute rules, as pure functions.
* `src/meter/tests.rs` (16 cases): the pod reader (`facts_of`), the owner chain and the agent pod's attribution.
* `tests/direct.rs` (33 cases): each case drives the meter directly, at times it chooses. It runs over `MemoryUsageSink`,
  `MemoryAccounts` and `MemoryTombstones`. It covers vanished pods, the period's cap, acknowledgements and restarts,
  and the tombstones (crash, failover, a full or forbidden store).

The cases that run the meter through `Operator::with_meter` against a fake API server, including the `ConfigMap`
tombstones, are `crates/controller/tests/meter.rs`.
