# aap-runtime-kubernetes

`RuntimeProvider` on native Kubernetes ([§23](../../docs/architecture/README.md),
[§59a](../../docs/architecture/README.md), AD-020, AD-023). It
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
| `KubernetesRuntime` | the provider. `new(client)`, `try_default()`, `watching_namespaces(ns…)` (and `watching_namespace(ns)` for one), `clearing_run_pods(bool)` (D15a, [below](README.md)) |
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
| `PodDisruptionBudget` | the workload's name | `Workload::min_available` is set (`aap-domain`: a front of more than one replica), or the workload is a `Deployment` of more than one replica (`minAvailable: 1`; its pods also carry a hard `topologySpreadConstraint` on `kubernetes.io/hostname`) |
| `Service` | `<svc>` | always: ClusterIP, port `http` to the named container port, selecting `Network::selects`; with `Network::activity` also port `activity` to the container port of that name (ANR-1030a) |
| `NetworkPolicy` | `<svc>` | `Network::allow_from` is not empty: ingress on the container port from those peers, **no egress rule**. An empty list makes no policy (and deletes one an earlier spec made), **unless `Network::activity` is set** (ANR-1030a): then a policy always, rule 1 as above (with no `from` when the list is empty), and rule 2 the activity port from one peer entry that holds both the operator's namespace and pod selectors. With `Network::activator` set (AD-058 P3a-2), a rule 1 that names peers also admits the activator's pods (same namespace), awake and asleep; it adds nothing to a rule with no `from`, and makes no policy by itself |
| `ConfigMap` | the `FileSet`'s name | one per file set. A path with `/` is a key by an injective encoding (`skills/review/SKILL.md` is `skills_sreview_sSKILL.md`) and is mounted at its path through `items` |
| `PersistentVolumeClaim` | `<svc>-<volume>` | a `Shared` persistent volume: one ReadWriteMany claim for every replica |
| `ServiceAccount` | the account `RunPods::service_account` names | `RuntimeSpec::run_pods` is set ([run pods](README.md)): `automountServiceAccountToken: false`; the workers' pods run as it and carry its token as a volume of the coder container alone ([the git sandbox](README.md)) |
| `ResourceQuota` | `<svc>-run-pods` | run pods: `pods` and `limits.memory`, scoped to the priority class |
| `NetworkPolicy` | `<svc>-run-pods` | run pods: the run pods of the service by label, **deny by default** (D15c): no ingress, egress to DNS, to the egress proxy's pods on its port and to the deployment's extra rules, and nothing else (no rule names an address range) |
| `Deployment`, `Service`, `ServiceAccount`, `PodDisruptionBudget`, `NetworkPolicy`, `ConfigMap` | `<svc>-egress` (the file: `<svc>-egress-allow`) | run pods, **the egress proxy** (D15c, [below](README.md)): the one way out of a run pod |
| `RoleBinding` | `<svc>-run-pods` | run pods: the account to the Role the deployment made (`RunPods::role`) |
| `ConfigMap` | `<svc>-run-pods-policy` | run pods: the parameters of the deployment's admission policy, labelled `agents.vymalo.com/run-pods-policy: "true"`. **With node types (ANR-660, AD-066) two more keys, `nodeTypeKey` and `nodeTypeAdmitted` (one value per line), only when `RunPods::node_type` is set; the chart's policy falls back to its own values when they are absent.**
| (the StatefulSet's `volumeClaimTemplates`) | `<volume>`, claims `<volume>-<workload>-<n>` | a `PerReplica` volume: ReadWriteOnce, one per replica |

**The front of a service (`Network::front`, AD-059).** A workload whose spec names a `front` also renders a Service of that name. It has the same ports and selector as the workload's own `<id>` Service, and it follows `route_to` while that is set. The revision's own Service never follows `route_to` when it fronts. The front carries the labels of the service (`instance=<service>`), not of the revision. So it is one object whichever revision fronts it. A revision that stops fronting does not prune it, and the next one adopts it. A foreign Service of that name is a `NameConflict`. The default channel's revision sets it, with `route_to` pointing at the activator for good while one is configured.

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
| workload pod templates | `agents.vymalo.com/size-weight` (AD-087): the larger of the agent container's `requests.cpu` / 1 vCPU and `requests.memory` / 2 GiB, **rounded up** to the grid 0.25, 0.5, 1, 2, 4, 8 (`aap_domain::SizeWeight::rounded_up`: integer quarter-units, checked, no float); absent without requests or above 8. A run pod's weight is not rounded (`SizeWeight::of` refuses an off-grid class), and its golden is unchanged |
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

## Kept in the context repository

These sections of this page moved on 2026-12-03 to the private context repository, with the long form of the
architecture:

- Run pods (D15a)
- Status
- Deleting
- `watch()`
- Cluster rights
- Tests
