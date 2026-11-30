# aap-runtime-kubernetes

`RuntimeProvider` on native Kubernetes ([§23](../../docs/architecture/05-runtime.md#23-native-kubernetes-runtime),
[§59a](../../docs/architecture/10-control-plane-and-crds.md#59a-operator-v0-adam-rs-agents), AD-020, AD-023). It
turns an [`aap_ports::RuntimeSpec`](../ports/README.md) into the objects of an agent, applies them by
**server-side apply**, and reads the pods back as a `RuntimeStatus`.

```rust
let runtime = KubernetesRuntime::try_default().await?;   // in-cluster, or KUBECONFIG
let status = runtime.ensure(&id, &spec).await?;           // a RuntimeSpec from aap_domain::resolve
```

**No Kubernetes type is in any signature the ports define.** `kube` and `k8s-openapi` types appear in this crate's own
constructors (`KubernetesRuntime::new(kube::Client)`) and in the pure modules [`render`](src/render.rs) and
[`status`](src/status.rs), which tests and tooling read. A secret is a `secretKeyRef` or a Secret volume and nothing
else: the provider has no right on Secrets, never reads one, and copies no kubelet message into an issue.

| Item | What |
|---|---|
| `KubernetesRuntime` | the provider. `new(client)`, `try_default()`, `watching_namespaces(ns…)` (and `watching_namespace(ns)` for one), `clearing_run_pods(bool)` (D15a, [below](#run-pods-d15a)) |
| `render(id, spec) -> Rendered` | the objects of a spec, pure; `Rendered::documents()` is what the golden files hold |
| `status::compute`, `pod_issues` | workloads and pods into `RuntimeStatus`, pure |
| `owner_handle(api_version, kind, name, uid)` | the encoding of the opaque `OwnerHandle` this provider understands |
| `names` | the labels, annotations and the field manager, as constants |
| `Error` | the provider's errors, each with a class (`aap_ports::Classify`); the trait returns `RuntimeError` |
| feature `testkit` | `impl RuntimeUnderTest for KubernetesRuntime`, to run the conformance suite against your own cluster |

## The objects

| Object | Name | When |
|---|---|---|
| `StatefulSet` | the workload's name (`<svc>`, `<svc>-front`) | `Workload::stable_identity`: a per-replica volume, or a pod name that is a worker's identity (`affinity`, `isolated`) |
| `Deployment` | the same | otherwise |
| `PodDisruptionBudget` | the workload's name | `Workload::min_available` is set (`aap-domain`: a front of more than one replica) |
| `Service` | `<svc>` | always: ClusterIP, port `http` to the named container port, selecting `Network::selects`; with `Network::activity` also port `activity` to the container port of that name (ANR-1030a) |
| `NetworkPolicy` | `<svc>` | `Network::allow_from` is not empty: ingress on the container port from those peers, **no egress rule**. An empty list makes no policy (and deletes one an earlier spec made), **unless `Network::activity` is set** (ANR-1030a): then a policy always, rule 1 as above (with no `from` when the list is empty), and rule 2 the activity port from one peer entry that holds both the operator's namespace and pod selectors. With `Network::activator` set (AD-058 P3a-2), a rule 1 that names peers also admits the activator's pods (same namespace), awake and asleep; it adds nothing to a rule with no `from`, and makes no policy by itself |
| `ConfigMap` | the `FileSet`'s name | one per file set. A path with `/` is a key by an injective encoding (`skills/review/SKILL.md` is `skills_sreview_sSKILL.md`) and is mounted at its path through `items` |
| `PersistentVolumeClaim` | `<svc>-<volume>` | a `Shared` persistent volume: one ReadWriteMany claim for every replica |
| `ServiceAccount` | the account `RunPods::service_account` names | `RuntimeSpec::run_pods` is set ([run pods](#run-pods-d15a)): `automountServiceAccountToken: false`; the workers' pods run as it and carry its token as a volume of the coder container alone ([the git sandbox](#the-git-sandbox-d15d)) |
| `ResourceQuota` | `<svc>-run-pods` | run pods: `pods` and `limits.memory`, scoped to the priority class |
| `NetworkPolicy` | `<svc>-run-pods` | run pods: the run pods of the service by label, **deny by default** (D15c): no ingress, egress to DNS, to the egress proxy's pods on its port and to the deployment's extra rules, and nothing else (no rule names an address range) |
| `Deployment`, `Service`, `ServiceAccount`, `PodDisruptionBudget`, `NetworkPolicy`, `ConfigMap` | `<svc>-egress` (the file: `<svc>-egress-allow`) | run pods, **the egress proxy** (D15c, [below](#the-egress-proxy-d15c)): the one way out of a run pod |
| `RoleBinding` | `<svc>-run-pods` | run pods: the account to the Role the deployment made (`RunPods::role`) |
| `ConfigMap` | `<svc>-run-pods-policy` | run pods: the parameters of the deployment's admission policy, labelled `agents.vymalo.com/run-pods-policy: "true"`. **With node types (ANR-660, AD-066) two more keys, `nodeTypeKey` and `nodeTypeAdmitted` (one value per line), only when `RunPods::node_type` is set; the chart's policy falls back to its own values when they are absent.**
| (the StatefulSet's `volumeClaimTemplates`) | `<volume>`, claims `<volume>-<workload>-<n>` | a `PerReplica` volume: ReadWriteOnce, one per replica |

**Apply order of the agent's policy (ANR-1030a).** The policy comes after the workloads, as it always did, **except when the spec has an activity listener or an activator (`Network::activator`, AD-058 P3a-2, so its forward through `<svc>-direct` is not dropped before the policy admits it) (`Rendered::policy_first`): then it is applied before the Service and the workloads**, so no pod serves the listener before the policy that keeps it to the operator exists (a policy that only admits peers is fail-closed before its pods are there; `tests/run_pods_api.rs` asserts both orders). **Removal waits for the rollout (ANR-1030b):** a policy `<svc>` that the spec no longer renders (an empty `allowFrom` and no listener any more) is deleted only once the workload is Ready or Suspended, as the superseded ConfigMaps are, because until then an old pod may still serve the listener and the policy is what keeps it to the operator (`tests/run_pods_api.rs` turns the listener off and asserts the policy is still there until the status is Ready). This applies to **every** removal of the agent's policy, including an `allowFrom` emptied while activity is off: a stale, more restrictive policy stays until the workload is Ready or Suspended, which is fail-closed. The run pods' policies are removed as before.

**The pod template** is the adam-rs chart's `statefulset.yaml`: no service-account token, `runAsNonRoot` with the ids of
`Security`, `seccompProfile: RuntimeDefault`, every container drops all capabilities and refuses privilege escalation,
the probes of the spec on the named port, `WORKER_ID` from the downward API, and the sidecars as **native sidecars**
(init containers with `restartPolicy: Always`). `tests/render.rs` states each of these, and the goldens in
[`tests/golden`](tests/golden) hold the whole of `examples/coder.yaml` (combined and split) and `examples/chat.yaml`, and `coder-activity.yaml` the coder with the activity listener (ANR-1030a).

### Labels, annotations, ownership

| Where | What |
|---|---|
| every object | `app.kubernetes.io/managed-by: aap-operator`, `app.kubernetes.io/instance: <svc>`, `app.kubernetes.io/name` (the workload's name on workloads and pods, `<svc>` elsewhere) |
| workloads and pods | `app.kubernetes.io/component`: `agent` (`Role::All`), `worker`, `front` (`Role::ControlPlane`). The pod selector is `name` and `instance`, which never changes |
| every claim | `agents.vymalo.com/volume: <volume>`, so a delete can say which volumes stay |
| every object but a `volumeClaimTemplate` | the annotation `agents.vymalo.com/config-digest: <RuntimeSpec::digest>`, and the same on the pod template, so a changed folder, file, image or variable is a rollout and nothing else is |
| workloads and shared claims | `agents.vymalo.com/deletion-policy: Retain \| Delete`, the policy of the last `ensure`, which `delete(id)` reads back |
| compute objects | an owner reference built from the `OwnerHandle` (`controller: true`, no `blockOwnerDeletion`) |
| data objects | **none**: not the claims, not the StatefulSet's (it is made with `persistentVolumeClaimRetentionPolicy: Retain` on both counts) |

The `OwnerHandle` is the JSON `{apiVersion, kind, name, uid}` that `owner_handle` writes; the controller reads those four
from the object it reconciles and never looks inside. A handle that is not this encoding (empty, or a test's) stands for
no owner: nothing is garbage collected on its account, and the finalizer's explicit `delete` remains what removes the
compute.

## Applying

Every apply is a server-side apply under the field manager **`aap-operator`** with `force`. §59a does not say where to
force; this provider forces **every** apply, because it is the one writer of the fields it sets and it also moves
`replicas` itself (`suspend`, a merge patch under the same manager name, is a different manager entry for the API
server): without `force` a wake after a suspend, or a `kubectl scale`, would stall the reconcile on a conflict with
nothing to resolve it. What protects objects that are not ours is the adoption guard below, which runs before any apply.

```mermaid
sequenceDiagram
    participant C as Controller
    participant P as KubernetesRuntime
    participant A as API server

    C->>P: ensure(id, spec)
    P->>P: RuntimeSpec::check, then render(id, spec)
    P->>A: GET every object it will apply
    alt an object has the name and is not ours
        P-->>C: RuntimeStatus with NameConflict, nothing written
    else every name is free or ours
        P->>A: apply ConfigMaps, claims, Service, workloads, budgets, policy
        P->>A: delete a workload, budget or policy the spec no longer has
        P->>A: list our workloads and pods
        P-->>C: RuntimeStatus
        opt the phase is Ready or Suspended
            P->>A: delete the ConfigMaps no spec names any more
        end
    end
```

* **Adoption guard.** An object of a name the spec needs that does not carry `managed-by: aap-operator` **and**
  `instance: <svc>` is not ours: `ensure` writes nothing and returns the status of what *is* ours with an issue
  `NameConflict` naming the object (`StatefulSet coder exists and is not managed by aap-operator for this service`).
  `status` says it too while nothing of ours runs. A Helm release's objects (`managed-by: Helm`) block the operator until
  they are pruned; our own label for *another* service blocks it too (`coder-front` the service and the front of `coder`
  would share a Deployment name). The guard reads before it writes; between its read and the apply there is a window
  of one round trip (see *What is not tested*).
* **File sets** are applied immutable, named by content. A superseded one is **not** deleted while pods of the old
  template may still mount it: an `ensure` that finds the phase `Ready` (or `Suspended`) deletes the ConfigMaps no spec
  names. The controller reconciles on a timer, so the next pass does it. A workload that changed kind (StatefulSet to
  Deployment), a budget and a policy the spec no longer has are deleted at once.
* **A StatefulSet's claim templates and selector cannot change**: Kubernetes refuses it (`422`), and that is
  `RuntimeError::InvalidSpec` with the API server's message. Nothing is deleted to make it work.
* **`suspend(id)`** is a JSON merge patch of `spec.replicas: 0` on every workload (a partial server-side apply would
  drop every other field the manager owns), and **keeps everything else, claims included**. `ensure` of a spec whose
  `suspend` is false wakes it; `ensure` of one whose `suspend` is true applies zero replicas.

## Run pods (D15a)

`RuntimeSpec::run_pods` makes five more objects (above) and, since D15c, the six of the egress proxy ([below](#the-egress-proxy-d15c)), nothing else, and **the policy and the Role are not among them**: they are cluster-scoped or a cluster administrator's, and the operator's chart makes them (`deploy/operator`, README "Run pods"). The provider holds `bind` on that one Role and no right to make a pod or `exec`.

* **Looking is a choice (`clearing_run_pods`, off by default).** Clearing reads `serviceaccounts`, `resourcequotas` and `rolebindings`, which an operator whose chart has run pods off has **no right on**: a provider that looked anyway would fail every `ensure` and every `delete` of every agent with `Forbidden`, and the fake API server enforces no RBAC, so `tests/run_pods_api.rs` holds it by asserting that a default provider makes not one request that names those kinds, nor deletes a pod. `operator run` turns it on when it has settings for run pods. A spec that **has** run pods is applied whatever the flag says; a service that made run pods under a provider that was not looking keeps their objects when it stops asking (they carry its owner reference, so they go with the service): **remove `coder.runPods` from the configs before turning `runPods.enabled` off**.
* **Order.** Applied: the parameters of the guard, the account, the quota, **the egress proxy** (its file, account, Deployment, Service, budget and policy), the run pods' network policy, **the binding last** (the right to make pods comes after the parameters the policy reads and the proxy the policy names, and before the workloads whose pods use it). Removed, when a spec has no run pods any more (`ensure`): **the binding first**, then the run pods found by the labels the parameters name (`app.kubernetes.io/managed-by`, `instance`, and the run label; with the parameters gone nothing can be found and nothing is deleted); then **the workloads are applied without the account** and freed of the name the server keeps (below); then the stale objects (the proxy's Deployment and budget, then the proxy's policy, **the run pods' policy last of the policies**: the one that denies stands while anything is left that it confines); and only then the quota, the proxy's Service and file, the parameters, the run pod template (a file set only the workers mounted) and, **last**, the accounts, the proxy's with the agent's (so a pass that is interrupted still finds one and comes back). On `delete` the same, with the template left to the deletion of every ConfigMap of the service. A service that never had run pods costs three reads (bindings, accounts, quotas by label) and nothing is deleted, **and none at all when the provider is not looking**. *Amended 2026-10-27:* the account used to go before the workloads were applied, and the template was left to a rollout that never finished (below).
* **The pod template's account has two names, and an apply releases only one.** `serviceAccountName` and the deprecated `serviceAccount` are one value on write: the API server fills the first from the second when the first is empty. A server-side apply that leaves `serviceAccountName` out releases the field the operator owned, the deprecated one was never owned, and the pod template **keeps naming the account** (a StatefulSet and a Deployment alike, *verified 2026-10-27* on a bare kube-apiserver v1.35.8; a JSON merge patch that nulls only `serviceAccountName` changes nothing, one that nulls both takes the name out, and a later apply keeps it out). A service that stopped asking for run pods and whose account was then deleted was left at 0 pods for good, its next pod refused with `serviceaccount "<name>" not found` (found by `run-pods-e2e`'s first full run, run 40432460348). So an apply of a workload that answers with a template that names an account the render does not is followed by that merge patch, **only then**: a render without run pods, a pass over a workload that is already free, and a deployment that never had run pods send nothing, and a workload that an earlier operator left naming a deleted account is freed by the next pass. It does not depend on `clearing_run_pods`: the workload stops running as the account whatever the flag says (the account itself is left in place when the provider is not looking).
* **Only ours.** Each of the eleven is under the adoption guard: one of the name that is not ours is a `NameConflict` and nothing is written; a removal lists by label and deletes by name only what carries our labels, so a quota or a binding someone else made is never touched.
* **The token** is a projected volume `kube-api-access` (`VolumeSource::AccountToken`) of the workers' pods, mounted by the coder container alone at `/var/run/secrets/kubernetes.io/serviceaccount`; **no pod automounts one** (`automountServiceAccountToken: false` on every pod this provider makes, since D15d; until then it followed `Workload::service_account`, which put the token in every container of the pod).
* `tests/run_pods.rs` (22) states each object, the golden `tests/golden/coder-run-pods.yaml` holds all of them, `tests/run_pods_api.rs` (18) drives the order against the fake API server, which copies the one rule of the real server that matters here (the two names of the account: `tests/support`) and records an account deleted while a workload still names it, and `tests/run_pods_parity.rs` (9) compares them with what the coder chart renders ([`aap-domain`'s goldens](../domain/tests/golden/README.md)), the admission policy with the parameters substituted and the egress proxy object by object in all four cases.

### The egress proxy (D15c)

A run pod's network is deny by default and `adam-egress`, an HTTPS-only forward proxy of adam-rs (its ADR 0042, `bin/adam-egress`), is the one way out. For each service with run pods the provider makes, named and labelled as the coder chart's are for a release (the service's name in place of the release's): a `Deployment` `<svc>-egress` (the replicas, a rolling update that never takes the last pod, a `preStop` sleep and a grace period that cover the proxy's drain, uid 10001, non-root, a read-only root file system, no capability, no token, the probes on `/healthz`), a `Service` on 3128, a `ServiceAccount` with no token, a `ConfigMap` `<svc>-egress-allow` with the allow-list (a changed file rolls the pods through the annotation `checksum/egress-allow`, which holds the SHA-256 of the file), a `PodDisruptionBudget` (only with more than one replica) and a `NetworkPolicy` (ingress from the run pods on the proxy's port, egress to DNS and to `0.0.0.0/0` on the proxy's ports except the blocked and cluster ranges, no IPv6 range).

* **It is no workload of the service.** Its objects carry `app.kubernetes.io/component: egress-proxy`, which is no `Role`: the observation of the service (`status::observe_*`) reads the label and skips the Deployment, its pods carry **no** `managed-by` (the service's own ingress policy selects by it, and the listing of the service's pods too), and `remove_stale` knows the Deployment, the budget and the policies as wanted for as long as the spec has run pods. So a proxy that cannot start (an image older than adam-rs `ff10395` has no `adam-egress`) **does not make the service `Failed`**: the run pods then reach nothing (the policy denies the rest) and the commands that fetch fail, and `kubectl get pods` shows the proxy (§60a, D15c, decision 2).
* **Suspend** scales the proxy with the agent (`ensure` of a suspended spec applies zero replicas, `suspend` patches it with the others).
* **Rights**: none beyond the table below. Deployments, Services, ConfigMaps, NetworkPolicies and PodDisruptionBudgets are the provider's already, and ServiceAccounts came with run pods.
* **Parity**: `tests/run_pods_parity.rs` compares each object with the chart's in four cases (defaults; one replica and no budget; a split coder; extra hosts, names, ports, replicas and resources), and what differs on purpose is asserted to differ: the object labels (`managed-by: aap-operator`, none of the release's `version` and `helm.sh/chart`) and the value of the allow-list checksum.

### The git sandbox (D15d)

adam-rs runs the coder's local `git` in a native sidecar of the coder's pod (its ADR 0041, open decision 6, [#136](https://github.com/vymalo/another-adam-rs/pull/136) and [#137](https://github.com/vymalo/another-adam-rs/pull/137)), because git runs what a repository's configuration names and some repositories are the run's own. The provider changes **no object and no right** for it: the sidecar and the volumes are in the pod template of a StatefulSet it applied already, from the `RuntimeSpec` that `aap-domain` makes. What it renders from the neutral spec:

* **`VolumeSource::Scratch`** as an `emptyDir` (`medium: Memory` when `in_memory`, `sizeLimit` when there is one), and **`VolumeSource::AccountToken`** as the projected volume the kubelet would otherwise mount into every container: the service-account token (`expirationSeconds: 3607`, path `token`), the `ca.crt` of the ConfigMap `kube-root-ca.crt`, and the namespace by the downward API, `defaultMode: 420`.
* **`VolumeSource::AudienceToken`** (AD-063) as **one** projected service-account token for the audience the spec names: `serviceAccountToken: {audience, expirationSeconds, path: token}`, `defaultMode: 288` (`0o440`), and **no** certificate authority and **no** namespace beside it — the signer asks one broker, not the API server. `RuntimeSpec::check` holds the audience to 256 bytes with no white space at its ends, the lifetime to 600–86 400 s, the workload to an account of its own, and the mount to **exactly one** container (the one that signs: the agent in-process, the `run-signer` sidecar otherwise).
* **`Container::read_only_root_filesystem`** as `readOnlyRootFilesystem: true`, on top of the hardening every container has (no privilege escalation, every capability dropped; the pod's `RuntimeDefault` seccomp profile and non-root user apply to the sidecar too).
* **No pod automounts a token** (above).
* **`Mount::sub_path`** (AD-083) as the volume mount's `subPath`: one file of a ConfigMap at the mount path, for example `/etc/adam/adam.yaml`.

`tests/run_pods_parity.rs` holds the **real render** equal to the coder chart's, in all four cases of the goldens: the pod's token setting, the `git-sandbox` container field by field (command, variables, mounts, probes, resources, the read-only root), the three volumes (with the chart's projected sources, whole), the coder container's two mounts and `GIT_SANDBOX_SOCKET`, and that no container but the coder's mounts the credentials; a split front has none of it. `tests/run_pods.rs` states the sandbox rule by rule (no `envFrom`, no variable from a source, no volume that carries a credential, no process namespace shared) and that a coder without run pods has none of it. The one thing the chart does that the provider does not: it repeats the pod's seccomp profile on the sandbox container (same effect, §60a, *D15d built*). **That the sidecar starts, and holds nothing, on a kubelet is `run-pods-e2e.sh` step 4b** ([`deploy/operator/tests/e2e/README.md`](../../deploy/operator/tests/e2e/README.md)).

### The package cache (K1)

`VolumeSource::ExistingClaim { name }` is rendered as a `persistentVolumeClaim` volume of that name, with no `readOnly`: the user's claim, mounted as
it is (the shared package cache at `/cache`, adam-rs ADR 0040). No object of ours is made for it, it has no owner reference and no
label, and neither `Retain` nor `Delete` touches it. A claim that does not exist keeps the pod `Pending`. With run pods the policy's parameters (`<svc>-run-pods-policy`) gain `claims` (the work claim and the cache's, one per line; `claim` stays), which the operator chart's policy reads, and the template mounts it. Tests: `the_package_cache_is_the_users_claim_mounted_as_it_is`, `with_a_package_cache_the_policy_admits_its_claim_as_the_coder_charts_does` (against the chart's golden).

## Status

`status(id)` lists the workloads and pods that are ours (not those being deleted) and maps them:

```mermaid
stateDiagram-v2
    [*] --> Absent
    Absent --> Provisioning: ensure makes the workloads
    Provisioning --> Ready: every workload is rolled out and ready
    Provisioning --> Failed: not ready, and a pod shows an issue
    Failed --> Provisioning: the issue clears
    Ready --> Provisioning: a new digest or a scale rolls pods
    Provisioning --> Suspended: every workload is asked for zero replicas
    Ready --> Suspended: every workload is asked for zero replicas
    Failed --> Suspended: every workload is asked for zero replicas
    Suspended --> Provisioning: ensure with suspend false
    Provisioning --> Absent: delete
    Ready --> Absent: delete
    Failed --> Absent: delete
    Suspended --> Absent: delete
```

* **Rolled out.** A StatefulSet: the controller has seen the current generation, every replica is on the current
  revision and ready. A Deployment: seen, `updated == ready == replicas == desired` (so no pod of an old template is
  left). `replicas` of the status are the ready replicas of the workloads whose role steps runs (`Role::All`, `Worker`),
  never the front's; a suspended runtime reports 0 whatever is still stopping.
* **`Failed`** is "not rolled out, and a pod says why" (the table below). It is what §59a's `Degraded` is made of, with
  `Provisioning`: the controller does not distinguish them beyond the reason.

| Issue | Seen as (on a pod's containers, native sidecars included) |
|---|---|
| `ConfigRejected` | last exit code 78 in `CrashLoopBackOff`, or a container just exited with 78 |
| `DependencyUnavailable` | the same with 69 |
| `MissingSecret { name }` | `CreateContainerConfigError` whose message is about a Secret. The name is read from the message (`secret "x" not found`, `couldn't find key K in Secret ns/x`), or else from the container's own `secretKeyRef`s. The **name is in the reason; the message never holds it** |
| `ImagePull` | `ErrImagePull`, `ImagePullBackOff`, `InvalidImageName` and their kin |
| `CrashLoop` | `CrashLoopBackOff` after any other exit, or a container that has exited with a non-zero code other than 78 and 69 and has been restarted at least once: between two restarts the kubelet can keep reporting the last exit (`Terminated`, `Error`) and not `CrashLoopBackOff`. A first exit with no restart yet, and an exit with code 0, are no issue |
| `NameConflict` | the adoption guard, not a pod |

Issues are one per role and reason however many replicas show them, and a pod being deleted shows none. What this
mapping cannot see: a Secret or ConfigMap **volume** whose source is missing never produces a container status (the pod
stays `ContainerCreating`, and the kubelet's word is an Event); the pod is `Provisioning` without an issue. Reading Events
needs another right and is left to a later slice. A `CreateContainerConfigError` that is not about a Secret
(`runAsNonRoot` against an image that runs as root, say) is reported as `ConfigRejected`, the closest reason in the
closed set.

## Deleting

`delete(id)` removes the compute (workloads, Service, budgets, policy, ConfigMaps) by background deletion, so the objects
are gone at once and the pods are collected after. It reads the **policy remembered on the objects** (the annotation of the
last `ensure`; `Retain` when it finds none: data stays unless the policy clearly says otherwise).

| Policy | Claims | `DeleteOutcome::retained_volumes` |
|---|---|---|
| `Retain` | stay, with their labels, **and lose the owner references** that point at a StatefulSet, a Deployment or the custom resource, so nothing garbage-collects them. A service of the same name finds them again: the set that is made by the next `ensure` mounts `<volume>-<svc>-<n>` as before | the volume names (`work`), from the claims and the StatefulSet's templates, so a claim not made yet is named too |
| `Delete` | deleted **after** the compute, so nothing is left to make one again | empty |

What it never touches: Secrets (no right on them), the database (the `StoreProvisioner`'s), and objects that are not this
service's. A second delete finds nothing and says `existed: false`. A crash between deleting the workloads and the claims
loses the policy (it lived on the workloads), and a retry then keeps the data: the failure is on the side of keeping.

## `watch()`

Watches (reflectors, from `kube::runtime::watcher` with a back-off) on StatefulSets, Deployments and **Pods** filtered by
`app.kubernetes.io/managed-by=aap-operator`, in every namespace (no name given) or in exactly those named
(`watching_namespaces`, K6b: one namespaced watch of each kind per namespace, merged with `select_all`, and **never an
`Api::all`**; `watching_namespace` is the one-namespace shorthand, and `watched_namespaces` reads them back). A pod is
watched because a crash loop changes a pod and not its set. Each event yields `RuntimeId(namespace, instance)`. The
stream is lazy: it lists on its first poll and reports what it lists too, so a stream that is polled after a change still
hears of it. It is a hint, as the trait says: duplicates and other services' ids are normal, and the controller reads
`status`.

## Cluster rights

For the chart of S8. The provider needs, in the namespaces it serves (a `Role`, or a `ClusterRole` for `watch` over every
namespace):

| Resources | Verbs |
|---|---|
| `statefulsets`, `deployments` (apps) | `get list watch patch create delete` |
| `services`, `configmaps`, `persistentvolumeclaims` | `get list patch create delete` |
| `networkpolicies` (networking.k8s.io), `poddisruptionbudgets` (policy) | `get list patch create delete` |
| `pods` | `list watch` |
| with run pods: `serviceaccounts`, `resourcequotas`, `rolebindings` (rbac.authorization.k8s.io) | `get list patch create delete` |
| with run pods: `roles` (rbac.authorization.k8s.io), **`resourceNames` the deployment's Role of run pods** | `bind` |
| with run pods: `pods` | `delete` |

`patch` and `create` both: a server-side apply of an object that is not there creates it, and Kubernetes authorises that
with both verbs. **No right on Secrets**, and none on the custom resources: the controller's.

## Tests

```sh
cargo test -p aap-runtime-kubernetes                         # all but the cluster; the cluster tests skip
AAP_UPDATE_GOLDENS=1 cargo test -p aap-runtime-kubernetes --test render   # rewrite tests/golden, then read the diff
AAP_TEST_KUBECONFIG=$HOME/.kube/config cargo test -p aap-runtime-kubernetes --test cluster   # a throwaway cluster
```

| File | What |
|---|---|
| `src/*` unit tests | the key encoding, the error classes, the status mapping from crafted Pods (every row of the issue table, the phases, the rollout checks), the plain-text audit |
| `tests/render.rs` | golden YAML of `examples/coder.yaml` (combined and split), `examples/chat.yaml` and `coder-activity.yaml`, and each rule stated: labels, digest, owner (compute has one, data has none), the chart's pod template, the policy, the budget, shared claims, suspend, no Secret name in plain text, what is refused |
| `tests/run_pods.rs`, `tests/run_pods_api.rs`, `tests/run_pods_parity.rs` | run pods (D15a, D15c, D15d): the objects and their golden; the git sandbox and the account's credentials as the coder chart renders them; the requests, their order and the removals against the fake API server (the egress proxy applied before the policy that names it, cleared before the run pods' policy, never taken for stale, a foreign object of its names blocking); parity with the coder chart's quota, network policy, binding, account, Role, `PriorityClass`, admission policy and egress proxy |
| `tests/api.rs` | the provider against a **fake API server** (`tests/support`): the real requests of a real `kube::Client` against an in-memory store. The order of calls (reads before writes), `fieldManager` and `force`, the guard (no write at all), stale objects, `suspend`, both deletion policies and their order, status from seeded pods, endpoints, failures by class. It is not an API server: no controllers, no validation, no garbage collection |
| `tests/watch.rs` (K6b) | `watch()` against the same fake, on its list requests: one namespaced watch of each kind per namespace given and **no list of the whole cluster** (the `Api::all` a namespaced `Role` cannot allow), and no namespace named is one list per kind with no namespace in its path |
| `tests/cluster.rs` | against a real API server: `runtime_provider_conformance!` (14 cases) and the cases only a cluster shows (below), among them a service that stops asking for run pods (the workload names the account by neither of its names before the account goes: run on a bare kube-apiserver v1.35.8 on 2026-10-27, and it fails on the code before the fix) |

| Variable | Meaning |
|---|---|
| `AAP_TEST_KUBECONFIG` | the kubeconfig file of the cluster to test. **Unset: the cluster tests skip.** Never the default context |
| `AAP_TEST_REQUIRE_CLUSTER` | `1` or `true`: unset `AAP_TEST_KUBECONFIG` is a failure (CI) |
| `AAP_TEST_REQUIRE_BACKEND` | the same switch inside the `aap-ports` macros (a suite that is skipped fails); CI sets it too |
| `AAP_UPDATE_GOLDENS` | `1`: `tests/render.rs` rewrites its golden files |

The cluster tests create the namespace `aap-test` (the ids of `aap_ports::testkit` live there) and leave what a case does
not delete (the claims of `Retain`): use a cluster you can throw away. The suite's spec names an image that does not exist,
so the **harness** makes the containers runnable: the image becomes `busybox:1.37.0` from `mirror.gcr.io` (public ECR
answered `429` to kind on GitHub's runners, 2026-10-15), pinned by digest (`sha256:bdf57e52…`, *verified 2026-10-05*: the
same index on Docker Hub and on `public.ecr.aws`; *verified 2026-10-15* on `mirror.gcr.io`), the agent
serves `/healthz` with `httpd`, sidecars sleep, and the grace period is 1 s; it also creates the Secrets the spec
references, with a dummy value. Everything else (every object, label and field) is the provider's own.

The cases beyond the suite: a runtime gets `Ready`, its claims outlive a `Retain` delete **and are the same claims
(uids) when the service comes back**, and `Delete` removes them; a foreign StatefulSet is never written to (its spec and
generation are unchanged and no managed field belongs to `aap-operator`) and the runtime is made once its owner removes it; a missing Secret is `MissingSecret`
with the name in the reason and none in the message, and the pod recovers when the Secret appears; a pod that cannot pull,
exits 78, 69 and 1 is `ImagePull`, `ConfigRejected`, `DependencyUnavailable` and `CrashLoop`; an owner's deletion
collects the compute and not the claim; a changed claim template is refused as `Invalid`; a superseded file set is
deleted after the rollout; a Deployment becomes `Ready`; a service that stops asking for run pods stops naming its account before the account goes; and, with no cluster, a TLS client builds and a refused
connection is `Transient`.

### What is not tested

* **The cluster tests have not been run.** No cluster, kind or docker exists where this slice was written. They compile,
  their skip path was run, and the logic they check is covered by `tests/api.rs` against the fake; what the fake cannot say
  (the API server's refusals, the StatefulSet controller, the kubelet's words, the garbage collector, a watch) is theirs,
  and is *unverified* until the `runtime-kubernetes` job of `.github/workflows/operator.yml` has run them.
* **A race in the adoption guard**: the guard's read and the apply are two requests, so an object that appears between them
  is adopted (the apply would add our labels to it). Closing it needs an apply that fails if the object exists and is not
  ours; Kubernetes has no such precondition for a server-side apply.
* A Secret or ConfigMap volume whose source is missing, a cluster without the native sidecar feature (Kubernetes before
  1.29), and the `watch()` stream surviving an API server restart are not exercised.
