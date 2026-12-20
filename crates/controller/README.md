# aap-controller

The reconcilers of the v0 operator ([§59a](../../docs/architecture/README.md),
AD-020): two kube-rs controllers, one for `AgentService` and one for `AgentConfig`, generic over
`<R: RuntimeProvider, S: StoreProvisioner>` from [`aap-ports`](../ports/README.md). The binary
([`bin/operator`](../../bin/operator/README.md)) is what names the provider types.

```rust
let operator = Operator::new(client, runtime, store, owner_of, Options::default());
let (ready, metrics, directory) = (operator.readiness(), operator.metrics(), operator.directory());
operator.run(shutdown_signal).await;      // until `shutdown_signal` resolves, then the passes in flight finish
```

**No Kubernetes type is in a port's signature.** `kube` appears here, in the controller, which is its job: it reads the
two custom resources of [`aap-api`](../api/README.md) and writes their status. A provider's own notion of ownership
travels as the opaque `OwnerHandle` that the composition root's `OwnerOf` function makes from the object (see
*Deviations*).

| Item | What |
|---|---|
| `Operator::new(client, runtime, store, owner, options)` | wires the controllers of each shard to their triggers; nothing runs until `run`. `R` and `S` must be `Clone`: the `Arc<T>` impls in `aap-ports` are the escape for a provider or a store that is not |
| `Operator::with_leader(Arc<dyn LeaderElection>)`, `Operator::leader()`, `FOLLOWER_RECHECK` | **K7a**: the election this replica is a candidate of (`aap-ports`). The default is `AlwaysLeader` (one replica, every pass writes). A pass that finds this replica is not the leader returns `Ok(Action::requeue(FOLLOWER_RECHECK))` — 30 s — and **writes nothing**, for each of the four controllers; see *Leader election* |
| `Operator::run(shutdown)` | runs the controllers of **every** shard (K6b); returns after `shutdown` resolves and the passes in flight finish |
| `Operator::directory()` | a `ReflectorDirectory`: the `AgentDirectory` over the services controllers' caches, **one cache per namespace watched** (K6b), as their union |
| `resolve_audience(inline, policy_ref, policy)` | The audience a service publishes (AD-091): its own `access.audience`, or the `AccessPolicy` it names. Pure. A missing policy, or a policy beside an inline audience, gives an empty audience (administrators only) and a `fault` that names it. `ReflectorDirectory::with_policies` (the operator's `directory()` does) calls it with the cache of `AccessPolicy`s, so the registry lists the policy's audience; the policies are not part of `is_synced`, and a policy not listed yet is an empty audience. `services_of_access_policy` maps an edit or deletion to the services that name it; `Shared for AccessPolicy` writes its status (`validate_access_policy`, users are the services that name it, `Shared::named_by_service`) |
| `Operator::readiness()`, `metrics()` | a `Readiness` handle (**every** cache of **every** namespace has listed what it watches) and the `Metrics` counters, for `/readyz` and `/metrics`. Once true it stays true: a `RoleBinding` deleted later leaves the last listing in the store while the watches retry and log (a known limit) |
| `reconcile_service`, `service_error_policy`, `reconcile_config`, `config_error_policy` | one pass of each reconciler, public so a test can drive it |
| `services_of_endpoint(services, configs, &ModelEndpoint)`, `services_of_provider(services, configs, &ToolProvider)`, `services_of_tool_universe(services, configs, universes, &ToolUniverse)`, `services_of_security_profile(services, configs, &SecurityProfile)`, `services_of_environment(services, configs, &AgentEnvironment)` | the services a changed or deleted `ModelEndpoint`, `ToolProvider`, `ToolUniverse`, `SecurityProfile` or `AgentEnvironment` concerns (a universe: also through the universes that extend it, from a cache of them) (slice D2): through the caches of the configs and the services, the configs of the namespace that reference it, then the services that run them. What the two extra watches of `Operator::run` map with |
| `reconcile_endpoint`, `reconcile_provider` (and `ToolUniverse`, `Shared for ToolUniverse`: `validate_tool_universe`, no probe; its users are found through the universes that extend it, `SharedContext::with_universes`; and `SecurityProfile`, `Shared for SecurityProfile`: `validate_security_profile`, no probe; and `AgentEnvironment`, `Shared for AgentEnvironment`: `validate_environment`, no probe), `endpoint_error_policy`, `provider_error_policy`, `SharedContext`, `SharedContext::with_probe`, `RESYNC` | K2 (§60a): the status of the shared kinds, `SharedStatus` of `aap-api`. A pass judges the object alone (`aap_domain::validate_endpoint`, `validate_provider`), finds its users (the services that run a config naming it, by the same two hops as `services_of_endpoint`, from the caches), and writes the status by server-side apply **only when it differs** from the object's (`status_not_patched_when_unchanged`). `usedBy` is sorted and at most 64, the rest in `usedByMore`; `AgentsReady` counts `Ready` and `Suspended` as healthy, and is `Unknown` (`NoAgents`) with no user. `Operator::run` makes the two controllers with **one reflector of `AgentConfig` and one of `AgentService` for both**, each fed by one watch whose changes (`Fan`) go to each shared controller after the cache has them (`shared_controller` makes one; a kind is one line of `run_shard`) (a trigger from a second watcher could reach a pass before its cache had the change; what that costs beyond the services' own watches is those two watches and caches, and the two of the shared kinds themselves), maps a changed or deleted config or service to the objects its config names **and** those whose `usedBy` lists it (so a config that stops naming an endpoint updates the endpoint it left), and re-looks every ten minutes. The **services' watches of the shared kinds ignore a change that is only the status** (`generation_changes`: a changed `generation` or a deletion passes, an object with no generation passes), so the operator's own write reconciles no service (`a_status_write_on_a_shared_object_reconciles_no_service_and_a_spec_change_does`). **A service being deleted still counts as a user** (`a_service_being_deleted_still_counts_as_a_user`). A 404 on the status write is `Error::StatusNotServed` (class `Internal`: 30 s doubling to 10 minutes, a warning each time that says to install `deploy/operator-crds` first), `a_status_subresource_the_api_server_does_not_serve_is_backed_off_and_says_what_to_do`. They gate nothing: `/readyz` does not wait for them. A kind whose CRD is not installed neither stops the operator nor holds its shutdown (`until_stopped`: kube's `Controller::run` does not read its shutdown trigger before the cache of its own kind has listed the cluster, *seen 2026-11-14*; after a grace of five seconds the controller is dropped **with a warning that names it**, because the grace would also hide any other reason why it did not stop, and two tests hold that the warning is logged for a controller that does not stop and not for one that does). **K3b:** with `SharedContext::with_probe` (the operator file's `toolProbe.enabled` and `toolProbe.timeoutSecs`, off by default), a `ToolProvider` pass probes its MCP server after judging it — an invalid object is not probed, and one that names a header is `Reachable: Unknown`, reason `NeedsHeader`, with no request (AD-024) — and writes the `Reachable` condition (`aap-tool-probe`) and `probe.tools`; the status is still written only when it changes, and a model endpoint never has either. |
| `Operator::with_routes(RouteProviders)`, `RouteProviders::{new, with, is_empty, names}`, `reconcile_route`, `route_error_policy`, `RouteContext`, `ROUTE_RESYNC` | **AD-090:** the third controller. **Off without providers**: no route is watched and no route cache exists. A pass judges an `AgentRoute` (`providerRef` is a key of `RouteProviders`, the agent is in the services' cache and serves A2A with a bearer), calls the provider's `ensure`, and writes `Accepted` and `Programmed` by server-side apply only when they differ; the provider's refusals are the reasons `HostnameClaimed` and `PublicNotAllowed`, and a backend that cannot be reached is `Error::Route` (class `Transient`). It writes nothing of the agent: **adding a route rolls no pod** (`adding_a_route_rolls_no_pod`). A route's changes (its generation, not its status) and the agent's wake it, with a timer of 5 minutes. The service controller lists the routes that name it in `status.routes` (`Context::with_routes`, sorted, at most 64), so `AgentService` stays the one writer of its own status. The metric label is `controller=agentroute` |
| `derive::{derive, Observed, ConfigOutcome, StoreOutcome}` | the pure part: what a pass saw, as conditions and a state |
| `Options { watch_namespaces, registry, registry_full, resync, concurrency, pass_timeout, instance, default_agent_image }` | the settings; `watch_namespaces` the namespaces to watch (K6b): `Some(list)` is one **shard** each — its own controllers, caches and `Api::namespaced` — and `None` is every namespace, one `Api::all` for an administrator; `Some(empty)` is no shard (never every namespace: it reconciles nothing and is never ready, and the composition root refuses one, and a duplicate); `RegistryMode::{Disabled, Enabled}`, `registry_full` an `Arc<AtomicBool>` the composition root shares with the registry (the controller depends on no registry crate), `Resync { settled, pending, not_installed }`, `pass_timeout` the longest one pass may take (60 s; *A pass that hangs*), `default_agent_image` the image of a config that names none (the file key `defaults.agentImage`, was `--default-agent-image`; `None`: no default, and such a config is `ConfigInvalid`), `run_pods` the deployment's settings for run pods (the file's `runPods`, slice D15a; `None`: the operator has none, and a config that asks is `ConfigInvalid`; the pass hands them to `validate` and `resolve` with the other `Externals`, and nothing else of the controller knows run pods) |
| `Context`, `ConfigContext` | what a reconciler is given; `with_clock`, `with_metrics`, and for the config `with_pass_timeout` |
| `FINALIZER`, `FIELD_MANAGER` | `agents.vymalo.com/runtime` and `aap-operator` |
| `Error` | each variant has a class (`aap_ports::Classify`); the error policy decides from the class. `Error::TimedOut(limit)` is a pass cut short by `Options::pass_timeout`, `Transient` |
| `backoff(class, attempt)` | the wait after a failed pass |

## Leader election (K7a)

Two replicas of the operator may run: both keep every cache, both serve `/healthz`, `/readyz`, `/metrics` and the
registry, and **only the one that holds the election writes**. The seam is `aap_ports::LeaderElection`
(`is_leader`, `run`, `following`), the Kubernetes implementation is
[`aap-leader-kubernetes`](../leader-kubernetes/README.md) (a `coordination.k8s.io/v1` `Lease`), and the operator
is told which one it is a candidate of:

```rust
let operator = Operator::new(client, runtime, store, owner, options)
    .with_leader(Arc::new(LeaseElection::new(client.clone(), "agents", "aap-operator", CandidateId::new(pod))));
```

`Operator::run` does **not** run the campaign: the composition root does (`bin/operator` runs it beside `run`, as
one arm of its `select!`), because the campaign must stop on the same signal and release the lease before the
process goes. What `Operator::run` does is gate every pass:

| Pass | A follower's answer |
|---|---|
| `reconcile_service` | `Ok(Action::requeue(FOLLOWER_RECHECK))`, no write |
| `reconcile_config` | the same |
| `reconcile_endpoint` | the same |
| `reconcile_provider` | the same |

`FOLLOWER_RECHECK` is 30 s. The election's own changes are a stream (`LeaderElection::following`), but a
controller's passes are woken by the cluster's objects: a replica that becomes the holder must start writing
without waiting for an object to change, and one that stops being it must stop, so both look again within half a
minute. A pass that is a follower still returns `Ok`, so nothing backs off and nothing is logged as an error.

**`/readyz` does not follow the election**: a follower whose caches have listed what it watches is ready, which
is what keeps it in its `Service` and makes it the one that takes over. `Readiness` is one-way, as it was.

**What is not covered.** A pass reads `is_leader()` once, at its start, and then writes for the length of the pass
(a few requests, bounded by `Options::pass_timeout`). The lease's margin is what keeps that from being two
writers: a holder that has not renewed for `renew` demotes itself at the renew deadline, and no other candidate may
take the lease over before `lease`, so a pass that outlives the margin is the one case the design does not exclude.
With the election on the chart caps `reconcile.timeoutSecs` (was `AAP_RECONCILE_TIMEOUT_SECS`) at 4 s, below `lease - renew` (5 s with the
defaults); a longer pass needs a longer lease (K7a).

`two_replicas_one_leader` in `tests/operator.rs` holds the wiring: two operators on one fake API server and one
`MemoryElection`, one agent; the second replica writes nothing while the first holds, is `Ready`, and its directory
lists the agent from its own cache (a failover does not blank the registry), and after the first is killed the second
writes the next change. `a_follower_replica_writes_nothing` holds the other half: a replica whose campaign never runs
writes nothing at all (no finalizer, no status, for each of the four controllers) while being `Ready`, and writes the
moment its campaign holds the election.

## Release channels (AD-059)

A service with `spec.release` gets one workload per live revision, `<service>-r<n>`, and **no workload of its own**. The default channel's revision is its workload and fronts the name `<service>` (`Network::front`). The controller writes `status.revisions` and `status.channels`, and the drain controller retires a revision that has drained. The steps, the two diagrams and the rules: [release channels](docs/release-channels.md). The drain: [draining revisions](docs/draining-revisions.md).

### Revision snapshots (AD-088)

After each pass that resolves a release, `revision_snapshot.rs` makes one `AgentRevision` for each live revision that has none. It creates the object and never patches its spec, which is immutable; the service owns it. It then deletes the snapshots past `Options::revisions_keep` (the file's `revisions.keep`, default 20). It never deletes one that is live, named by a channel or `Draining`. It writes the `Reproducible` condition: whether the recorded config resolves, now, to the recorded digest. The step is best effort. A cluster without the CRD, or an API error, is a warning, and the service runs. The Role gains `create` and `delete` on `agentrevisions`, and `patch` on their status.

## Retention sweep (ANR-770)

A deleted `AgentService` with `deletionPolicy: Retain` leaves its CloudNativePG `Cluster` and its volume claims. `release` and `delete`
stamp them with `agents.vymalo.com/retained-at` (Unix seconds); `ensure` removes the stamp, so a running agent's data never carries it.
The sweep (`retention.rs`, `Operator::run`, leader-gated, hourly) asks `StoreProvisioner::retained` and `RuntimeProvider::retained_volumes`
and deletes what is older than `Options::retention` (default 90 days; the file's `retention.afterDeleteDays`, was `RETENTION_AFTER_DELETE_DAYS`; `0` turns it off) through `purge` and
`purge_volumes`, which refuse anything that is not marked or has a workload. `sweep(runtime, store, scope, now, period)` is pure over a
given time: `retained_store_is_purged_only_after_the_period` and `running_agent_store_is_never_purged` drive it with `MemoryStore::set_now`.
The four new port methods have defaults (nothing retained), so no implementer breaks. Counter: `aap_retention_purged_total`.

The same loop then calls `StoreProvisioner::clean_up(scope, now)`, also when the retention is off (`0`): it deletes no data. For a `cnpgRef`
agent it removes the `ensure: absent` role entry the operator left in the Cluster once CloudNativePG has dropped the role
([09a](../../docs/architecture/09a-cnpg-ref.md)). The default does nothing, so no implementer breaks. A failure is logged and tried again at the next sweep.

## The pod-minute meter

It moved to [`aap-meter`](../meter/README.md). `Operator::with_meter` and `with_meter_tombstones` wire it, `Metrics`
implements its `Counters` seam, and `aap_controller::{Meter, MeterConfig, metering, …}` are re-exports of its paths.
`KubeTombstones` (the `ConfigMap` adapter of `aap_usage::TombstoneStore`) stays here, as does `tests/meter.rs`, which runs the
meter through the operator against the fake API server.

## Modules of the idle loop

`src/idle/` holds `sleep` (the decision), `sleeper` (the loop) and `wake`. `aap_controller::sleep` and `aap_controller::wake`
are where they were.

## Metrics

`Metrics` is a few counters in Prometheus text (no client library). **Fifteen series**, each absent until its first event:

- **reconcile:** `aap_reconcile_total{controller,result}`, `aap_reconcile_errors_total{controller,class}`,
  `aap_reconcile_timeouts_total{controller}`, `aap_status_patches_total{controller}`;
- **services:** `aap_service_state_changes_total{state}`, `aap_runtime_signals_total`, `aap_services_deleted_total`;
- **retention and sleep:** `aap_retention_purged_total`, `aap_agent_sleeps_total`;
- **the pod-minute meter** (ANR-673, AD-069): `aap_meter_events_total`, `aap_meter_unattributed_total{reason}`,
  `aap_meter_backfill_skipped_total`, `aap_meter_send_failures_total`, `aap_meter_invalid_total`,
  `aap_meter_account_failures_total`.
  An agent's own pod makes lines once its pod template carries `agents.vymalo.com/size-weight` (AD-087).
  `aap-runtime-kubernetes` writes it from the agent container's requests. A sleeping agent has no pod and makes no line.

## Kept in the context repository

These sections of this page moved on 2026-12-03 to the private context repository, with the long form of the
architecture:

- One pass over an `AgentService`
- `ReflectorDirectory`
- Traces (K5)
- Deviations from §59a
- Cluster rights
- Tests
- The idle decision (AD-058, P2a)
- Idle loop (ANR-851, AD-058 P2b)
- The pod-minute meter (ANR-673, AD-069)
