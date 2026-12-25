# aap-operator (the chart): Tests

This page is part of [aap-operator (the chart)](../README.md).

## Tests

```sh
helm lint deploy/operator && helm lint deploy/operator-crds
# the guarantees of the chart; needs helm (cargo build -p aap-operator first); --update rewrites tests/golden
AAP_OPERATOR_BIN=target/debug/operator cargo xtask chart render-checks
cargo test --manifest-path tools/xtask/Cargo.toml --locked   # the image pins
# the configuration the chart renders for the API in each of its shapes (tools/xtask/src/chart/api_config.rs lists them), read by the binary (cargo build -p aap-api-server first)
cargo xtask chart api-shapes /tmp/api-config && for f in /tmp/api-config/*.yaml; do target/debug/api --config "$f" --check; done
```

| File | What |
|---|---|
| [`tools/xtask/src/chart/render/`](../../../tools/xtask/src/chart/render.rs) | `cargo xtask chart render-checks`: the guarantees of the chart, one module per component. Each check prints its name, and each was broken once on purpose. The modules hold the golden renders (`tests/golden/`), the file `operator run --check` reads, the objects and the `Role` of each component, and what `_validate.tpl` refuses. They also hold the CRDs chart, the packages and the values of the end-to-end tests |
| [`tools/xtask/src/chart/bump_tag.rs`](../../../tools/xtask/src/chart/bump_tag.rs) | `cargo xtask chart bump-tag` edits only `image.tag` (a `defaultAgentImage` line beside it is left alone) or, with `api`, only `api.image.tag` (each leaves the other, and keys that only look like it, alone), is idempotent, refuses a malformed tag and an unknown component (the test of adam-rs's `deploy/coder`, with this chart's values) |
| `tests/runpods.values.yaml`, `tests/golden/runpods.yaml`, `cargo xtask cluster run-pods-admission`, `cargo xtask cluster limits-canary` (run by a person on a cluster before a class is named: it is not part of CI) | run pods on beside the Platform API (two classes, a cluster CIDR, one extra egress rule, a toleration), its golden render, which `aap-domain` reads as the operator would (`RunPodSettings`, validated) and `aap-runtime-kubernetes` compares with the coder chart's policy and Role, and the admission test for a real cluster ([above](run-pods-what-a-person-must-know.md#checking-a-cluster)) |
| `tests/api.values.yaml`, `tests/api-secretref.values.yaml`, `tests/api-full.values.yaml`, `cargo xtask chart api-shapes`, `cargo xtask chart api-config` | the shapes of the API component: the golden one, a Secret per agent, and **one that sets every value the chart exposes** (ports, `apiServer.cidrs`, `issuer.to`, every key of `defaults`, the Ingress, the scheduling), and the jobs that render a shape and write the ConfigMap's `config.yaml` to a file (`api-shapes` writes `golden`, `secretref`, `minimal` and `full`), which CI hands to the image's `api --check` |
| `tests/otel.values.yaml`, `tests/golden/otel.yaml` | K5: traces of both on (every value, a different one for each block) and its golden render; the API's section is checked by `api --check` through `cargo xtask chart api-shapes` (`otel`, `otel-ratio`) |
| `tests/schemas/` | the `ExternalSecret` schema for kubeconform ([its README](../tests/schemas/README.md)) |
| `tests/e2e/` | the kind end-to-ends: of the coder (S9, `coder-e2e.sh`), of the Platform API (D7b2, `api-e2e.sh` with `api.values.yaml` and `api-offer.yaml`), of the whole chain (D13, `chain-e2e.sh` with `chain.values.yaml`, `chain-orchestrator.yaml`, which holds the pin of the system's orchestrator image, and `chain-offer.yaml`) of run pods (D15b, `run-pods-e2e.sh` with `run-pods.yaml`, which holds the pin of the coder it runs, `run-pods.values.yaml`, `run-pods-support.yaml` and the scripted model `run-pods-model.js`) of several namespaces (K6b, `cargo xtask cluster namespaces-e2e` with `namespaces.values.yaml`) and of the leader election (K7b, `cargo xtask cluster leader-e2e` with `leader.values.yaml`); `cargo xtask chart render-checks` renders the values they install and asserts what the scripts depend on: [`tests/e2e/README.md`](../tests/e2e/README.md) |

CI also runs kubeconform in strict mode over ten renders (the defaults, netcup, `secret.values.yaml`, the three API shapes, run pods on, the metrics, the traces, and the CRDs chart with the
`CustomResourceDefinition` kind skipped, because the schema set has none: the `kind` job of `operator.yml` applies them to a real API server).

## Known limitations

* **The API listens on IPv4 only.** The chart writes `listen` and `healthListen` as `0.0.0.0:<port>`, and the binary's own defaults are `0.0.0.0` too. On an
  IPv6-only cluster the pod's address is IPv6, so the kubelet's probes and the Service cannot reach a socket bound to `0.0.0.0` (a dual-stack cluster gives the
  pod an IPv4 address as well, and is fine). The address would have to be `[::]`; the chart does not offer it (it owns `listen`, and `API_LISTEN_ADDR` and
  `HEALTH_ADDR` are refused in `api.extraEnv` because the binary reads none of them since ANR-970), so supporting it is a change to the chart, not a value. *Not
  tried*: no IPv6 cluster was available.
* **The chart's own `version` (`0.1.0`) is moved by nothing.** The chart is installed from this repository's path (an Argo CD Application tracks it; nothing runs
  `helm package` or publishes it). The versions that move are the images' `sha-<7>` tags, which `cargo xtask chart bump-tag` writes. The git history of `Chart.yaml` has two
  commits: the chart's creation, and the description that now names the API. Neither changed `version`. D7b1 changed the chart's content and left it at
  `0.1.0`, as the convention is. The `helm.sh/chart` label therefore does not change with a release.

## What is not proven

* **Run pods, the egress proxy and the git sandbox have run on a kubelet.** The chart renders, lints and passes kubeconform (strict, Kubernetes 1.37.0 schemas since AD-067; 1.31 before).
  * **The policy** ran against a **bare kube-apiserver v1.35.8** with the script that is now `cargo xtask cluster run-pods-admission`. It gave 44 refusals in the shape the end-to-end installs, with node types named and no runtime class. Each answered with its rule's message.
  * **The job `run-pods-e2e`** has run green in CI. D15b: run 40435825771 at `0b5a67f`. D15c: run 40484065490, job 122121514621, *verified 2026-10-27* with `gh run view`. Step 7, the network checks, passed there after a fix to step 5's mount expectation.
  * **What it showed:** a real kubelet started the run pod, the quota counted it, and the `exec` worked with this Role on 1.35. Step 7 asserts that the proxy starts from the pin, and that `curl` and `npm` go through it. It also asserts that kindnet refuses a run pod a private address, a public one, the API server and another pod.
  * **D15d** (the git sandbox: [§60a, *D15d built*](../../../docs/architecture/README.md)) changed the coder's pod, the script and the pin (`sha-581aeed`). In the script it changed step 4b and a few lines in steps 2, 8, 9 and 11. The job has run green with its checks: run 40520862547, job `run-pods-e2e` 122249371008, at `b8290bf`, *verified 2026-10-27* in its log.
  * **What D15d showed of the sidecar:** a kubelet starts it from the pinned image, and the coder container after it. It holds no token, key, Secret or secret variable, and it sees none of the coder's processes.
  * **What D15d showed of git:** a commit through the socket works. A filter and an fsmonitor run in the sandbox and read none of the five secrets (the control reads all five). The coder's own git for a run (a worktree) goes through it. Nothing about run C's mirror and worktree broke with git in another container.
  * **Also unproven:**
    * a Kubernetes older than 1.35 (`params` in a match condition)
    * Pod Security admission
    * git, cargo, pip and go through the proxy
    * a filter in the sandbox that reads the whole work volume (it can)
    * an agent whose image has no `adam-egress` or no `adam-git-sandbox` (`defaultAgentImage` has both since `sha-b5d1c7e`)

* **The Platform API component has not run on a cluster where it was written.** It is rendered, linted, checked with kubeconform, and its file is read by the binary (`api --check`,
  here and in CI); the image is built by CI (not here: no container daemon runs where this was written). **D7b2 is the job that runs it**, `api-e2e`
  ([`tests/e2e/README.md`](../tests/e2e/README.md)), and it passed (*verified 2026-10-16* by its first run, run 38896792093 at `ef0b86f`, and *2026-10-17* by run 38970194294 on `main` at `2ca4454`, job 117207892113, with the script as the review of 2026-10-16 left it, in the jobs' logs):
  the pod starts with a read-only root file system, the `Role` is enough under real RBAC (`/readyz` says so when it is not), the NetworkPolicy's egress reaches an issuer, and the whole chain works: a folder agent created through the
  API, `Ready` and listed, replaced and deleted. (The hardening of its logs and diagnostics that D13's review gave `chain-e2e.sh` was then ported to the script: *unverified* until CI has run it.) **Still not proven now that it has**: a real Keycloak (the issuer is the testkit's), the edge (TLS, a JWT check, rate limits), that `preStop.sleep` and the grace period do what is described under a rolling update (the pod has the hook; nothing measures it, and what 1.29 does without its
  gate is not tried), two replicas, and a coder or a tool server made through the API.

* The chart has been rendered, linted and checked with kubeconform; **it is installed by the kind jobs** (`operator-coder-e2e`,
  `api-e2e`, `chain-e2e`, `run-pods-e2e`, `namespaces-e2e`, `leader-e2e` and `k10-e2e` of `operator-image.yml`), green on `main` at
  `36ca2e0` (run 45973874969, *verified* 2026-11-27 in the jobs' logs), which install it into kind and run the real coder and the
  Platform API under it. **Not proven by them:** that a person's own `helm install` on a production cluster behaves the same, and
  an Argo CD sync (below). The read-only root filesystem, the NetworkPolicy's egress on a cluster that enforces it (kind's does) and
  the `list`-without-`watch` rights of the provider are exercised there and by the provider's cluster suite.
* That Argo CD syncs the CRDs of `deploy/operator-crds` and this chart in that order (its sync waves, or two Applications) and leaves
  an agent's objects alone while it does. The order is the one rule of [Upgrading](../README.md#upgrading); what an operator does when it is not
  kept (the watches of the shared kinds fail, and an agent that references them says so) is proven against the fake API server, and
  by hand against a bare kube-apiserver (`bin/operator/tests/cluster.rs`), not on a cluster with Argo CD.
