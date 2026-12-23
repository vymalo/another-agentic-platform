# Find why an agent is not Ready

An agent is an `AgentService` and an `AgentConfig`. The operator writes what it saw into the service's `status`. This page reads that status, then the Events, to find out why an agent is not `Ready`. Read in this order: the conditions, then the Events, then the operator's log. The names `badimage` and `hello` below are examples: use your own agent's name.

The states and the moves between them are drawn in [Get started](../../get-started.md), and the run pods' own states in [Turn on run pods](../deploy/run-pods.md). They are not repeated here.

## Read the conditions

```sh
kubectl -n agents get agentservice
kubectl -n agents get agentservice badimage -o jsonpath='{range .status.conditions[*]}{.type}={.status} {.reason}: {.message}{"\n"}{end}'
```

The first line lists the agents with their `STATE`: `Ready`, `Degraded`, `Suspended` or `Blocked`. The second prints the five conditions. An excerpt of a real answer, read on 2026-11-27 (the list has seven agents here, the conditions are those of the agent whose image does not exist):

```text
NAME       STATE       CONFIG           REPLICAS   AGE
badimage   Degraded    badimage         0          30s
hello      Ready       hello            1          2m15s
nostore    Blocked     nostore          0          30s
paused     Suspended   paused           0          29s

ConfigResolved=True Resolved: the AgentConfig exists and resolved
StoreReady=True SecretReferenced: a Secret key holds the connection string; the operator does not read Secrets, so the kubelet tells whether it exists
RuntimeReady=False ImagePull: the image of container agent cannot be pulled
Listed=True Listed: listed in the agent registry
Ready=False ImagePull: the image of container agent cannot be pulled
```

Read them in this order:

| Condition | `True` when | `Unknown` means |
|---|---|---|
| `ConfigResolved` | The `AgentConfig` exists and the operator made a runtime from it | |
| `StoreReady` | The store is a referenced Secret, or its CloudNativePG cluster is ready | `ConfigNotResolved`: the store is looked at once the config resolves |
| `RuntimeReady` | The workload's pods are ready | `NotObserved`: the provider was not asked yet. `NotCreated`: no workload exists |
| `Listed` | The agent is in the registry | `NoEndpoint`: the runtime has no card URL yet |
| `Ready` | The first three are all `True` | The same reason as the first of them that is not |

`Ready` takes the status, reason and message of the first of `ConfigResolved`, `StoreReady` and `RuntimeReady` that is not `True`. So the reason on `Ready` is the one to start from. `Listed` never decides `Ready`: in the answer above the agent is listed and not ready.

`Blocked` means the operator did **not** apply the desired state and left what runs untouched, unless `spec.suspend` is `true`. It happens when `ConfigResolved` or `StoreReady` is not `True`, or when an object the runtime needs is not the operator's (`NameConflict`). `Blocked` wins over `Suspended`.

**Suspend still stops a blocked agent.** With `spec.suspend: true`, the operator scales every workload of the agent to zero.
That includes each revision's, draining ones too. It applies, creates and deletes nothing else. The state stays `Blocked`,
and `RuntimeReady` says `Suspended`. Turning `suspend` off does not start it again: fix the settings first.

::: in-depth Symptom, reason, what to check

Every reason below is in `crates/controller/src/derive.rs` or in the provider's status code. The last column says where it was seen. *yes* is the walk of 2026-11-27 (a kind cluster, the operator at `sha-2c16326`). *cluster test* is a CI job that asserts the reason against a real cluster: `operator-e2e` for `NameConflict` and `RegistryDisabled`, `runtime-kubernetes` for the three exit codes. *no* is read from the code only.

| You see | Condition and reason | What to check | Seen |
|---|---|---|---|
| An empty `STATE`, or no `.status` at all | The operator has not written anything for this agent | The operator is not running; or it is not the leader yet (with `replicas` above 1, only the leader writes); or the agent's namespace is not in `watchNamespaces` (a typo is silent: the namespace is read as empty); or the operator's `Role` is missing there. Check `kubectl -n aap-system get pod`, then `kubectl -n <primary namespace> get lease aap-operator` (the `Lease` is in the **primary** namespace, the first of `watchNamespaces`), then the operator's log: `kubectl -n aap-system logs deploy/aap-operator`. [Install](../deploy/install.md#watchnamespaces) has `watchNamespaces`; a missing `Role` makes `/readyz` fail, and the operator names the namespaces still waiting every 30 s | no |
| `Blocked`, `the AgentConfig "x" does not exist in this namespace` | `ConfigResolved=False` `ConfigNotFound` | `spec.configRef.name` of the service, and that the config is in the **same namespace** | yes |
| `Blocked`, a field named in the message | `ConfigResolved=False` `ConfigInvalid` | The message names the field (`AgentService spec.interfaces.a2a.enabled: false: ...`), or the provider refused the spec. Run `aapctl validate -f` on the files to see every issue offline. Waiting does not fix this one | yes (A2A off) |
| `Blocked`, `ModelEndpoint "gateway" ... cannot be read` or `ToolProvider "x" ... was not found` | `ConfigResolved=False` `ConfigReferentMissing` | The config names a shared object, or a kind, that is not there yet (ANR-1159). The operator looks again in 15 s and the service unblocks by itself once it is applied: apply the `ModelEndpoint` or `ToolProvider` first, or the CRDs chart if the whole kind is missing. **Wait, do not re-create the agent** | yes (a deleted endpoint) |
| `Blocked`, `CloudNativePG is not installed in this cluster` | `StoreReady=False` `CNPGNotInstalled` | The agent asked for `store.postgres.cnpg`. Install CloudNativePG, or use `store.postgres.secretRef`. An operator built without the store feature gives the same reason | yes |
| `Blocked`, `the CloudNativePG cluster exists and is not ready yet` | `StoreReady=False` `ClusterNotReady` | `kubectl -n <ns> get clusters.postgresql.cnpg.io <agent>-db` and that cluster's own events | no |
| `Blocked`, `... exists and is not managed by ... nothing was changed` | `RuntimeReady=False` `NameConflict` | An object the runtime needs has the agent's name and is not the operator's. The message names it. The operator never adopts it: rename the object or the agent | cluster test |
| `Degraded`, `the Secret "x", or a key of it, ... does not exist` | `RuntimeReady=False` `MissingSecret` | The Secret and key the pod references (`kubectl -n <ns> get secret x`). The operator never reads a Secret, so only the kubelet knows: the pod says `CreateContainerConfigError` | yes |
| `Degraded`, `the image of container agent cannot be pulled` | `RuntimeReady=False` `ImagePull` | The image reference, the registry's name and the pull secret. `kubectl -n <ns> describe pod` has the registry's own answer | yes |
| `Degraded`, `container X keeps exiting` | `RuntimeReady=False` `CrashLoop` | `kubectl -n <ns> logs <pod> --previous` | cluster test |
| `Degraded`, `container X exited with code 78: the agent refused its configuration` | `RuntimeReady=False` `ConfigRejected` | The agent's own log says which setting. The same reason covers a container the kubelet could not build from its configuration | cluster test |
| `Degraded`, `container X exited with code 69: a dependency of the agent is unreachable` | `RuntimeReady=False` `DependencyUnavailable` | The agent's log says which dependency | cluster test |
| `Degraded`, `a rollout is in progress` | `RuntimeReady=False` `Provisioning` | Wait, then look at the pod ([find the pod](#find-the-pod)). Look for a pod that stays `Pending`, a `FailedScheduling` event, a volume claim that does not bind, or a quota that refuses the pod. The same reason is used when the runtime cannot get ready and the provider gave no reason | seen in the Events |
| `Suspended`, `scaled to zero on purpose (spec.suspend)` | `RuntimeReady=False` `Suspended` | `spec.suspend` is `true`. `Ready` is `False` for it, and the state is healthy | yes |
| `Suspended`, `scaled to zero because the agent reported no work` | `RuntimeReady=False` `Sleeping` | The idle timeout (`scaling.idleTimeout`) scaled it to zero. An `a2a`-harness agent never sleeps (an Event `NeverSleeps` says so once), and an adam agent sleeps only when the operator's `activity` is on and its image serves the listener. `status.sleep` says since when and what wakes it (`wakeAtSeen`, `nextDueAt`). A request to the agent wakes it: the activator (the operator's `activator` command) takes the request, writes the `agents.vymalo.com/wake-at` annotation and forwards it once the agent is `Ready`. A card request for a sleeping agent whose card the activator has never seen takes the same path; a card it has seen is answered with no wake (AD-087) | no |
| `Degraded`, `woken, and scaling back up` | `RuntimeReady=False` `Waking` | The agent was woken (`status.sleep.waking.cause`: `Request` for the `agents.vymalo.com/wake-at` annotation, `Schedule` for a due schedule) and its runtime is not `Ready` yet. Wait, then look at the pod as for `Provisioning` | no |
| `Degraded`, `woken, and not ready within scaling.wakeTimeout; still waking` | `RuntimeReady=False` `WakeTimedOut` | The wake has lasted past `scaling.wakeTimeout` (60 s when absent). The operator keeps waking and never puts the agent back to sleep for it: look at the pod as for `Provisioning` | no |
| Ready, but `Listed=False` `RegistryDisabled` | `Listed=False` | The operator serves no registry: no registry token is set. See [Install](../deploy/install.md#the-registry-token) | cluster test |
| `Blocked`, `spec.interfaces.a2a.enabled: false` | `ConfigResolved=False` `ConfigInvalid`, and at the same time `Listed=False` `A2ADisabled` | `a2a.enabled: false` is a validation error: v0 serves A2A and nothing else. Set it to `true`. `Ready` says `ConfigInvalid`; `Listed` says `A2ADisabled`, and only while the registry is on: with no registry token `Listed` is `RegistryDisabled` | yes |
| `Listed=False` `ServiceBlocked` | `Listed=False` | The service is `Blocked`: fix that first | yes |
| `Listed=False` `RegistryFull` | `Listed=False` | The registry would pass 500 items or 1 MiB and lists nothing rather than truncate | no |

### Find the pod

An agent's pods carry the label `app.kubernetes.io/instance=<agent>` (the provider's golden output has it on the pod template):

```sh
kubectl -n agents get pod -l app.kubernetes.io/instance=hello
kubectl -n agents describe pod -l app.kubernetes.io/instance=hello
```

:::
## What proves it

| Check | Where | What it holds |
|---|---|---|
| `cargo nextest run --workspace` | [`operator.yml`](../../../.github/workflows/operator.yml), job `test` | `crates/controller/tests/pure.rs` on fixed observations: each condition, each reason, the state, the `Ready` rule |
| `operator-e2e` | `operator.yml` | The operator binary against a kind cluster with real pods: a folder agent reaches `Ready`; a missing Secret is a condition until the Secret exists; a missing or invalid config blocks and a fixed one unblocks; `suspend` scales to zero; an object that is not ours with the agent's name is a conflict that changes nothing; a store of `cnpg` without CloudNativePG is `CNPGNotInstalled` |
| `runtime-kubernetes` | `operator.yml` | The provider against kind: a container that exits 78, 69 or 1 is `ConfigRejected`, `DependencyUnavailable` or `CrashLoop` |
| `api-e2e` | [`operator-image.yml`](../../../.github/workflows/operator-image.yml) | The deployed API: the Events of the agent's objects are an array, newest first, each about this agent. A `403` names `platform:agents.read`, and another name is a `404` |

*The run this page was checked against, with its ids, is recorded in [the agent page](../../../.agents/docs/guides/operate/not-ready.md).*

### What was walked

On 2026-11-27, on a kind cluster (Kubernetes v1.35.8), the operator at `sha-2c16326` reconciled seven agents. One was healthy. The others were broken on purpose: a store of `cnpg` on a cluster without CloudNativePG, an image that does not resolve, a Secret that does not exist, `suspend: true`, `a2a.enabled: false`, and a `configRef` to a config that is not there. Every row of the table marked *yes* was read from that cluster, with the reason and the message as printed above. Then the cluster was deleted.

### What is unverified

- **The rows marked *no*.** They are read from the code, and the unit tests of `derive.rs` (`crates/controller/tests/pure.rs`) hold them. No cluster showed `ClusterNotReady`, `Sleeping` or `RegistryFull`. I found no test that names `NoEndpoint`.
- **The rows marked *cluster test*** were not reproduced on the walk.
- **The Events route on the walk.** It was not called: no issuer ran there. `api-e2e` calls it with the testkit's issuer.
- **The Events route's names against a real CloudNativePG.** The names of its `Cluster`, pods and jobs are from its documentation and not from a run ([§60a](../../architecture/README.md), *Events and the OpenAPI document*).
- **`aapctl get` against a real Keycloak.** The CLI is tested against the real router over in-memory ports, and `api-e2e` drives it against the deployed API with the testkit's issuer.

## Further sections

These sections are on pages of their own:

- [Read the Events](not-ready/read-the-events.md#read-the-events)
