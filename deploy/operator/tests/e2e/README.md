# The kind end-to-ends of the operator: the coder (S9), the Platform API (D7b2), the whole chain (D13), run pods (D15b), the tool catalogue (K10), several watched namespaces (K6b), leader election (K7b) and the pod-minute meter (ANR-1447)

Ten tests, ten jobs of [`operator-image.yml`](../../../../.github/workflows/operator-image.yml), one kind cluster each.
First, [`cargo xtask cluster coder-e2e`](../../../../tools/xtask/src/cluster/e2e/coder.rs)
(the operator runs the real coder, [below](#the-kind-end-to-end-of-the-coder-s9)), [`cargo xtask cluster api-e2e`](../../../../tools/xtask/src/cluster/e2e/api.rs) (the Platform API creates an agent the
operator makes Ready, [further down](README.md)). Then [`cargo xtask cluster chain-e2e`](../../../../tools/xtask/src/cluster/e2e/chain.rs) (the API makes a coder with an
audience and the operator runs it. A pinned orchestrator lists it for the holder of the role and for nobody
else, [further down](README.md)). Then [`cargo xtask cluster run-pods-e2e`](../../../../tools/xtask/src/cluster/e2e/run_pods.rs) (a coder runs the commands of its runs in pods of their own, the operator having
set them up, [further down](README.md)). Then [`cargo xtask cluster k10-e2e`](../../../../tools/xtask/src/cluster/e2e/k10.rs) (a folder agent calls the catalogue's Kubernetes
tool server through a `ToolProvider` and the tool's answer reaches its model, [further down](README.md)).

Then [`cargo xtask cluster namespaces-e2e`](../../../../tools/xtask/src/cluster/e2e/namespaces.rs): one operator watches two namespaces, with one Role and RoleBinding in each.
It lists a service id the two share for neither of them ([further down](README.md)).
[`cargo xtask cluster leader-e2e`](../../../../tools/xtask/src/cluster/e2e/leader.rs): two replicas elect a leader. A killed one gets a successor after the Lease expires, and a stopped one
releases it at once. The survivor serves the registry throughout ([at the end](README.md)).
[`cargo xtask cluster meter-e2e`](../../../../tools/xtask/src/cluster/e2e/meter.rs): a run pod's minutes reach a stub broker and a stub collector ([further down](README.md)).

The ninth, [`cargo xtask cluster shared-kinds-e2e`](../../../../tools/xtask/src/cluster/e2e/shared_kinds.rs), checks the shared kinds. An agent that names an `AgentEnvironment`,
a `SecurityProfile`, a `ToolUniverse` and an `AccessPolicy` runs what they say. A deleted profile blocks the service but leaves its pod.
An `AgentRoute` makes an `Ingress`. The job's source says what it does not prove.

The tenth, [`cargo xtask cluster shared-postgres-e2e`](../../../../tools/xtask/src/cluster/e2e/shared_postgres.rs), checks the shared PostgreSQL cluster. Two agents each get a database, a role
and a Secret of their own on one server, from an administrator that is not a superuser. The server refuses each agent the other's database.

The four jobs that pull the coder image (the coder, run pods, sleep and the tool catalogue) start with the action
[`free-disk-space`](../../../../.github/actions/free-disk-space/action.yml). It deletes preinstalled toolchains only when the runner has
less than 30 GB free, so a runner with a large disk skips the one-minute delete.

## The kind end-to-end of the coder (S9)

The operator, installed from its chart, runs **the real adam-rs coder image** in a kind cluster. This is the job
`operator-coder-e2e` of [`.github/workflows/operator-image.yml`](../../../../.github/workflows/operator-image.yml); the script
[`cargo xtask cluster coder-e2e`](../../../../tools/xtask/src/cluster/e2e/coder.rs) is all of it and runs against any kind cluster that has the operator image:

```sh
docker build -t operator:smoke -f docker/operator/Dockerfile . && kind load docker-image operator:smoke --name <cluster>
cargo xtask cluster coder-e2e        # kubectl on that cluster; needs helm; pulls a 2.9 GB image
```

```mermaid
sequenceDiagram
    participant J as coder-e2e (xtask)
    participant K as kind (API server, kubelet)
    participant O as operator (the chart's image)
    participant C as coder pod (the real image)
    participant P as Postgres (postgres.yaml)

    J->>K: the CRDs (deploy/operator-crds, server-side), Postgres, Secrets with dummy values
    J->>K: helm upgrade --install deploy/operator (the image loaded into kind, pullPolicy Never)
    K-->>J: the operator is Ready, as 65532, and auth can-i as its service account says what its Role allows
    J->>K: coder.yaml: AgentConfig, then AgentService
    O->>K: watches both, adds the finalizer, server-side applies the StatefulSet, Service, ConfigMap, NetworkPolicy
    K->>C: the kubelet pulls the image and starts the GitHub MCP sidecar, then the coder
    C->>P: connects and migrates (DATABASE_URL from the Secret)
    O->>K: status.state Ready, endpoints, Listed
    J->>C: from a pod: the card (public), POST / with no token (401) and with the Secret's token
    J->>O: from a pod: the registry with the token (lists the coder) and without (401)
    J->>K: delete the AgentService
    O->>K: deletes the workload (Retain keeps the claim), removes the finalizer
    K-->>J: the AgentService is gone, the claim work-coder-0 stays with no owner
```

```mermaid
stateDiagram-v2
    [*] --> Installed: CRDs, Postgres, Secrets, the operator chart
    Installed --> Applied: kubectl apply coder.yaml
    Applied --> Ready: the pod pulled and started (status.state Ready, at most 25 minutes)
    Applied --> Failed: Blocked for 30 s, or the time is up
    Ready --> Asked: the card, the A2A endpoint's 401, the registry
    Asked --> Deleted: kubectl delete agentservice coder
    Deleted --> [*]: the finalizer completed, the claim stays (Retain)
    Failed --> [*]: the test prints what the cluster says
```

## The kind end-to-end of the CPU guard (Q179, S7)

[`cargo xtask cluster cpuguard-e2e`](../../../../tools/xtask/src/cluster/e2e/cpu_guard.rs) is the job `cpuguard-e2e`. It shows the half of the [CPU guard](../../../../docs/guides/deploy/run-pods/cpu-guard.md) that this repository owns, against a real metrics-server and the real RBAC of a real API server. It needs the operator image and the stand-in image (`aap-stub:ci`) loaded in kind, and [`cpuguard.values.yaml`](cpuguard.values.yaml) holds the guard's numbers.

```mermaid
flowchart LR
    A[Guard off] --> B[metrics-server]
    B --> C[Guard on]
    C --> D[Burner and sleeper]
    D --> E[Read as the coder's account]
```

```mermaid
sequenceDiagram
    participant J as cargo xtask cluster cpuguard-e2e
    participant K as kind (API server)
    participant M as metrics-server
    J->>K: install the chart, guard off
    J->>K: account of a coder bound to the Role of run pods
    K-->>J: no read of pod metrics, no cpuGuard in the file
    J->>M: install, wait for the metrics API
    J->>K: upgrade the chart, guard on
    K-->>J: one new rule, the nine numbers, read here and nowhere else
    J->>K: a pod that burns CPU and one that sleeps (limit 200m)
    J->>M: read both as the coder's account
    M-->>J: the burner is at or above highFraction of its limit
```

This job does not run the coder. The job `cpuguard-coder-e2e` ([`cargo xtask cluster cpuguard-coder-e2e`](../../../../tools/xtask/src/cluster/e2e/cpu_guard_coder.rs)) does: see [below](#the-cpu-guard-canary-with-the-real-coder-q213). adam-rs tests the stop. The parity case `coder-run-pods-cpuguard` tests the coder's variables.

## The CPU guard canary with the real coder (Q213)

The real coder holds two runs at once, each with a run pod and no tool in use for 420 s. The scripted model ([`run-pods-model.js`](run-pods-model.js)) holds its streamed answer that long and sends an SSE comment (`: keepalive`) every 15 s. The coder's model client gives up after 120 s of silence, and its parser ignores comments, so it waits. The `burn` run leaves four detached busy loops in its pod. The `calm` run leaves none. The chart uses the guard's smallest numbers: quiet 60 s, sustained 120 s, action `flag`. It also sets `runPods.idleSecs=0`. Otherwise the idle sweep would delete a quiet pod before the guard's window ends.

The test asserts that the coder logs `run_pod_flagged` (rule R1, action `flag`, source `metrics-api`) for the pod of `burn` while its run works. The coder flags no other pod and `run_pod_stopped` never appears. Both runs end `COMPLETED`. The model's journal shows that each held request lasted at least 180 s and had comments but no gap of 120 s. The coder asked for it once. The job is in the workflow's `gate` and does not gate the image push, as `run-pods-e2e` does not: it pulls the 3 GB coder. It does not prove the stop, a real miner or the OpenTelemetry counter.

## Files

| File | What |
|---|---|
| [`cargo xtask cluster coder-e2e`](../../../../tools/xtask/src/cluster/e2e/coder.rs) | the script: every step bounded, every assertion named, the cluster's state printed on a failure |
| [`coder.yaml`](coder.yaml) | [`examples/coder.yaml`](../../../../examples/coder.yaml) adapted: the real image by tag and digest (`0.41.0`, the adam-rs release `v0.41.0`, read on 2026-12-22 anonymously from ghcr.io; **it is also the chart's `defaultAgentImage`**, the operator's default for an agent that names no image (AD-029), and `cargo xtask chart render-checks` and `cargo test -p aap-operator --test e2e_fixture` fail when the two differ), the token variant with a dummy token, a Postgres by `secretRef`, no web search, a 1 GiB claim on kind's default storage class. Each difference is marked `# e2e:` |
| [`postgres.yaml`](postgres.yaml) | a throwaway Postgres 18.7 (Alpine 3.23, pinned by digest, from the public ECR mirror of Docker Hub) with no volume |
| [`operator.values.yaml`](operator.values.yaml) | the operator chart's values: an existing Secret for the registry's token, and only the pods labelled `aap-e2e/client` may read the registry |
| `../../../../bin/operator/tests/e2e_fixture.rs` | `cargo test`, no cluster: `coder.yaml` passes `aap_domain::resolve`, runs the pinned image with its sidecar on the token variant, and names the Secrets the script makes |

## What it proves

* The chart installs on a real cluster: the operator is Ready (`/readyz`), runs as 65532 on a read-only root filesystem, and its service
  account may do what its `Role` says and nothing else: no Secrets, no `agentservices/finalizers`, nothing cluster-wide, nothing in another
  namespace, and the shared kinds (`modelendpoints`, `toolproviders`) read, listed and watched and never written (`kubectl auth can-i`, as the service account).
  The Role's verbs on the shared kinds are asserted here and **nowhere else**: a bare API server run with `AlwaysAllow`, as `bin/operator/tests/cluster.rs` is run by hand, authorises everything.
* The operator makes a workload from `AgentConfig` and `AgentService` that **the real coder starts in**. It has the GitHub MCP
  server as a native sidecar of the same image, a Postgres it migrates, and the variables the operator derived. The coder exits 78
  on a configuration it does not accept. It exits 69 when a dependency is down. So a Ready pod means the startup checks of `adam-agent` passed.
* `status.state` is `Ready`, with `ConfigResolved`, `StoreReady`, `RuntimeReady` and `Ready` True and `Listed: Listed`, and
  `status.endpoints` are what the pod serves.
* The A2A card answers through the Service, from another pod, and names the Coder and its `coding-task` skill; the JSON-RPC
  endpoint is closed without the token and with a wrong one, and the token of the Secret is not refused (the Secret reached the pod).
* The registry, read from a pod with the token, lists the coder with its card URL, title and tags, and the card it lists is the card
  the pod serves; without the token it answers 401. A pod the registry's NetworkPolicy does not name is refused, when the cluster
  enforces NetworkPolicies (otherwise the job says so, in a warning, and does not fail: that is the CNI's, not the operator's).
* Deleting the `AgentService` completes its finalizer, removes the StatefulSet, the Service and the pod, **keeps the claim `work-coder-0` with
  no owner** (`deletionPolicy: Retain`) and the `AgentConfig`, and the registry lists nothing.

## What it does not prove

* **No model.** `MODEL_BASE_URL` is `http://model.invalid/v1`: the coder opens no connection to its model at startup (*verified by reading only, 2026-10-05*: a search of `bin/adam-coder/src`, `crates/adam-service/src` and the model crates
  of adam-rs at `588e9b5`, one commit past the `9a1fd4e` this pin replaced, finds no model call at startup), and no task is sent, so nothing ever asks it.
* **No GitHub.** `GITHUB_TOKEN` is a dummy and the GitHub App variant is not run (a real key would be a real credential): the GitHub MCP server
  of the pod is only asked for its tool list, which makes no request to GitHub (*verified 2026-10-03* by adam-rs). No clone, branch, push or pull request.
* **No run.** No A2A task reaches the coder: no journal, lease, worker or tool is exercised beyond startup. That the operator's variables make
  the coder *work* is the parity goldens' claim (`crates/domain/tests/golden`), not this job's.
* **Not the netcup coder**: one worker, 1 GiB of storage on kind's default class, no web search, no Context7, no CloudNativePG (a
  Postgres pod instead; CloudNativePG is `store-cnpg`'s job), the combined topology only (not `split`), and no cutover from the Helm chart (M3).
* The image of adam-rs is the one of `main` on 2026-10-05 and is not tracked: a bump of the pin is a deliberate change of `coder.yaml`,
  with the digest of the tag read from ghcr.io again (`adam-upgrade`, `bump-adam`).

*Unverified* until the job has run: all of the above has been checked here only as far as `shellcheck`, `actionlint`, `helm` and the
`cargo test` of `e2e_fixture.rs` can reach; no cluster, no docker daemon and no kubelet existed where the job was written. Where it
may need a fix: the size of the coder image on a runner's disk (the job frees about 25 GB first), the time of the first pull (25
minutes allowed), kindnet's handling of the operator's egress policy, whether a POST of `{}` to the JSON-RPC endpoint with the right
token is answered with something other than 401 or 403, and `busybox`-free tools: the script asks from `curlimages/curl`, pinned by digest.

## Kept in the context repository

These sections of this page moved on 2026-12-03 to the private context repository, with the long form of the
architecture:

- The kind end-to-end of the Platform API (D7b2)
- The kind end-to-end of the whole chain (D13)
- The kind end-to-end of run pods (D15b)
- The kind end-to-end of the pod-minute meter (ANR-1447)
- The kind end-to-end of the tool catalogue (K10)
- The kind end-to-end of several watched namespaces (K6b)
- The kind end-to-end of leader election (K7b)
- A run pod under gVisor's runsc, in k3d (ANR-404, K14c)
