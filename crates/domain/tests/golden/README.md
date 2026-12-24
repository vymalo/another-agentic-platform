# Parity goldens

What the adam-rs chart [`deploy/coder`](https://github.com/vymalo/another-adam-rs/tree/aa03090746b593a212cf79ceed5b325458417d7e/deploy/coder)
renders, projected onto the shape `tests/parity.rs` reads, so that `aap-domain` can be held equal to it
(§59a, "Testing", and the risk "adam's env contract is copied into `aap-domain`").

| File | What | Values |
|---|---|---|
| `coder.json` | the netcup coder: topology combined, a GitHub App by owners, a per-replica `work` volume, two extra MCP servers, the sidecar | [`tools/adam-parity/cases/coder.yaml`](../../../../tools/adam-parity/cases/coder.yaml), equivalent to `examples/coder.yaml` |
| `coder-split.json` | the same, split: a control-plane front (2 replicas, with a budget) and 2 isolated workers | `cases/coder-split.yaml` |
| `coder-affinity-token.json` | two affinity workers on one shared ReadWriteMany claim, a GitHub token, `createRepoOwners`, a GitHub Enterprise sidecar on port 9090, a literal gateway URL, `extraEnv`, no extra MCP servers | `cases/coder-affinity-token.yaml` |
| `coder-run-pods.json` | the same coder with **run pods on** (D15a): the pod template, the quota, the priority class, the network policy, the account, the Role and its binding, and the admission policy with its binding, projected under `runPods`; the pods of the coder run as their own account, with its token. Since D15c also **the egress proxy**, under `runPods.egressProxy`: its Deployment, Service, ServiceAccount, allow-list, PodDisruptionBudget and NetworkPolicy, and the template carries the six proxy variables. Since D15d also **the git sandbox**: the `git-sandbox` native sidecar, the three volumes of the kinds the projection gained (`emptyDir` twice and the projected `kube-api-access`), `GIT_SANDBOX_SOCKET`, and `automountServiceAccountToken: false` | `cases/coder-run-pods.yaml` |
| `coder-run-pods-shared.json` | `coder-affinity-token` with run pods on: two `affinity` workers on one shared ReadWriteMany volume (a run pod mounts the shared claim and may go anywhere), a GitHub token, a GitHub Enterprise sidecar host, a literal gateway URL, `extraEnv` | `cases/coder-run-pods-shared.yaml` (the egress proxy at **one replica**: no PodDisruptionBudget) |
| `coder-run-pods-split.json` | `coder-split` with run pods on and the workers on one shared ReadWriteMany volume (the chart refuses run pods with several workers on per-replica volumes): the front makes no run pod and holds no token; the two workers do | `cases/coder-run-pods-split.yaml` |
| `coder-run-pods-tuned.json` | run pods with every setting moved off its default (image, quota, times, node selector, tolerations, affinity, the network policy's ranges and an extra rule, a second class, and the egress proxy: three replicas, two ports, more hosts (one written in upper case and one already on the list), names that bypass it, other resources, and, D15d, a git sandbox with other resources, a larger `/tmp` and fewer commands at once) | `cases/coder-run-pods-tuned.yaml` |
| `coder-run-pods-repository-images.json` | **#74:** `coder-run-pods` with `runPods.repositoryImages.allowedPrefixes` (two prefixes): `RUN_POD_REPOSITORY_IMAGES` after `RUN_POD_WAIT_SECS`, and the admission policy's images rule with the run container's alternative. **Written by editing `coder-run-pods.json` by hand from the chart's templates (`_runpods.tpl`, `run-pods-admission.yaml`, `statefulset.yaml` at the pinned revision), not rendered: no helm was at hand. Run `cargo xtask golden adam-parity --check` where helm 4 is, and without `--check` if it differs** | `cases/coder-run-pods-repository-images.yaml` |
| `coder-cache.json` | **K1:** `coder` with `cache.existingClaim: package-cache`: the claim mounted at `/cache` of the pod that runs workers | `cases/coder-cache.yaml` |
| `coder-tiers.json` | **K1:** `coder` with `accessTiers.max: edits`, `modelExtraBody`, `modelEchoReasoning` and `modelContextWindow` | `cases/coder-tiers.yaml` |
| `coder-worker-settings.json` | **#72:** `coder` with `maxParallelToolCalls`, `sessions` (`SESSION_*`), `modelPromptCacheKey`, `modelInputModalities` and `languageServers`. **Derived by hand from `coder.json` and the chart's templates at the revision below, not rendered (no helm 4 was at hand): run `cargo xtask golden adam-parity --check` and read the diff.** The chart at this revision does not render `MAX_PARALLEL_TOOL_CALLS` in the front of `split` and adam-rs `main` does: the operator follows `main`, so this case is combined | `cases/coder-worker-settings.yaml` |
| `coder-run-pods-cpuguard.json` | **Q179:** `coder-run-pods` with `runPods.cpuGuard` on (every number off its default, `action: flag`): the nine `RUN_POD_CPU_GUARD*` variables on the workers, and the `metrics.k8s.io` rule of the Role. Rendered by `cargo xtask golden adam-parity` | `cases/coder-run-pods-cpuguard.yaml` |
| `coder-a2a.json` | **#75:** `coder` with `a2a.push` (two entries, both timings) and `a2a.cardSigning` (a Secret, `kid`, `jku`): the six `A2A_*` variables, and the read-only `card-signing` volume and mount. **Derived by hand from `coder.json` and the chart's `_helpers.tpl` and `statefulset.yaml`, not rendered (no helm 4 at hand): run `cargo xtask golden adam-parity --check`** | `cases/coder-a2a.yaml` |
| `coder-uploads.json` | **adam-rs#274:** `coder` with `uploads.inlineMaxBytes: 1048576`: `UPLOADS_INLINE_MAX_BYTES`, on the one pod. **Derived by hand from `coder.json` and the chart's `statefulset.yaml` and `_helpers.tpl`, not rendered (no helm 4 was at hand): run `cargo xtask golden adam-parity --check`.** | `cases/coder-uploads.yaml` |
| `coder-run-pods-cache.json` | **K1:** `coder-run-pods` with the cache: the run pod template mounts it and the admission policy admits its claim as the second one | `cases/coder-run-pods-cache.yaml` |
| `chat-env.json` | `adam-agent` for `examples/chat.yaml`. **Written by hand, not rendered**: the chart renders `adam-coder` only. Derived from `bin/adam-agent/README.md` and `docker/coder/Dockerfile`; *verified 2026-10-05 by reading them, not by running the binary* | |

Each rendered file records where it came from (`source`: repository, full revision, chart, values file,
helm version). Revision: `aa03090746b593a212cf79ceed5b325458417d7e` (`aa03090`, the adam-rs release `v0.41.0`, 2026-12-22). The coder is the
`coder` profile of `adam-agent` (ADR 0109), so the chart writes `ADAM_PROFILE=coder` and the coder's environment has it. A run pod carries the label
`app.kubernetes.io/managed-by: adam-agent` (adam-rs#967). The chart renders no `TURN_SIGNING_*` or `RUN_CERT_*` for the coder (ADR 0104): the coder exits 78 on them.
*Verified 2026-12-22*: the script that is now `cargo xtask golden adam-parity` wrote all the goldens from the chart at this revision. That includes the cases the table calls derived by hand. They differ from the ones at `b6ff2ba` in two ways.
One is the revision. The other is the run pod's workspace image (`1.100.0-ad9df5b` became `1.100.0-e0ada7d`, in the pod template and in the admission policy's image rule).
*Verified 2026-12-16*: the goldens were at `b6ff2ba`, adam-rs `main` after v0.38.1. It has the CPU guard of run pods (#990) and `schedules/v1` pause and resume (#991).
They differed from the ones at `abdbd67` (adam-rs v0.37.0) in two ways. One is the revision. The other is the run pod's workspace image: `1.100.0-ff349ed` became `1.100.0-ad9df5b`, in the pod template and in the admission policy's image rule. The CPU guard (`runPods.cpuGuard`, adam-rs#990) is off in every case but `coder-run-pods-cpuguard`. So the chart renders none of its variables or its `metrics.k8s.io` rule elsewhere, and no other golden changed for it.
*Verified 2026-12-14*: at `abdbd67` the goldens differed from the ones at `b5d1c7e` in five ways. These were the revision, `ADAM_PROFILE`,
the run pod's workspace image (`1.100.0-ff349ed`), the managed-by label, and the settings in `adam.yaml`. The first bullet below says how.

Before it the goldens were at `4bc6742deca699a5e25fb07d892b5ce7d4a42e25` (`4bc6742`, adam-rs `main` on 2026-11-14, the last
commit of its history to touch `deploy/coder`, a bump of the image tag, after `3eca052`). The goldens were at `581aeed` (adam-rs `main` on 2026-10-27: the coder's local git runs
in a sidecar with no secret, adam-rs [#136](https://github.com/vymalo/another-adam-rs/pull/136) (the binaries) and
[#137](https://github.com/vymalo/another-adam-rs/pull/137) (the chart), its ADR 0041, open decision 6; `deploy/coder` did not change after it until the revision above, K1's), and
at `7598255` (run pods reach the internet only through the egress proxy,
[#134](https://github.com/vymalo/another-adam-rs/pull/134) and [#135](https://github.com/vymalo/another-adam-rs/pull/135), its ADR 0042) in slice D15c, at
`3f714d0` (the coder refuses to start with a GitHub App key file beside local commands unless it is accepted by name,
[#131](https://github.com/vymalo/another-adam-rs/pull/131)) from slice D15a to slice D15c, and at `0391809` (the revision §59a cites) before.
*Verified 2026-10-27*: the diff between the two sets of renders (`7598255` and `581aeed`) of the three cases without run pods is the revision
alone, **so the env contract of a coder with run pods off did not move, and neither did the pod of one**; the diff of the four cases with run pods
is the revision, `GIT_SANDBOX_SOCKET` (after `RUN_POD_WAIT_SECS`), two mounts of the coder container (`kube-api-access`, read-only, and
`git-sandbox`), the `git-sandbox` sidecar, three volumes (the projected `kube-api-access`, the `emptyDir` `git-sandbox` and the in-memory, sized
`git-sandbox-tmp`) and `automountServiceAccountToken` of the workers, which is `false` now (it was `true`: the token is a volume of the coder container
alone). (Earlier, *verified 2026-10-27*: between `3f714d0` and `7598255` the three cases without run pods differed by the revision alone, and the four
with them by the six proxy variables, the run pods' network policy and `runPods.egressProxy`; *verified 2026-10-26*: between `0391809` and `3f714d0` the
three first cases differed by the two keys the projection gained (`serviceAccount`, `automountServiceAccountToken` of each pod) and the revision.)

## What no golden holds (parity issues #73, #74, #76)

- **`when` and `files` of an extra MCP server (#73).** The coder chart renders two fixed servers, `mcp.websearch` and `mcp.context7`. It has no key for either field, at the pin or on `main`. `tests/references.rs` and `tests/validate.rs` hold them against adam's `mcp.json` schema (*verified 2026-12-05*).
- **`ADAM_REFERENCES_FILE` (#76).** The binary reads it at the pin. The chart renders it only from adam-rs [#283](https://github.com/vymalo/another-adam-rs/issues/283) on (`config.references`). The operator names a ConfigMap or Secret key of the deployment's instead, so a golden would say another thing. `tests/examples.rs` holds it. Moving the pin past that change is its own commit.
- **Settings in `adam.yaml` (ADR 0099).** The chart renders a deployment's settings into `adam.yaml`, mounted at `/etc/adam/adam.yaml`. It puts none of them in
  the pod's environment. The operator renders the environment, and adam reads the environment over the file. So `extract.py` reads the file. It turns each
  setting back into the variable that the schema names (`docs/reference/adam-coder.config.schema.json`, `x-adam-env`), and it drops the `config` volume and its mount.
  It skips a `${VAR}` reference: the pod already has that variable from a Secret.
- **The package cache.** Since adam-rs ADR 0040 (amended 2026-11-26) the chart mounts no cache: `cache.allowedClaims` only widens the admission policy. The operator
  still mounts the user's claim at `/cache` (K1). `tests/parity.rs` takes the cache's volume and mounts off the operator's side of the two cache cases, and the
  admission policy of `coder-run-pods-cache` must be equal.
- **`DEFAULT_MODEL_CONTEXT_WINDOW`.** The chart and the schema use it. `MODEL_CONTEXT_WINDOW` is its deprecated alias (ADR 0088), and the operator writes the new name.
- **Variables no case sets: `ADAM_AGENT_DIR`, `MODEL_ALIASES_FILE`, `GITHUB_APP_INSTALLATION_ID`, `ACTIVITY_*`.** `tests/examples.rs` and `tests/activity.rs` cover them.

## K1: the cache and the tiers

Slice K1 (2026-11-14) ported adam-rs's `model.extraBody`, `model.echoReasoning`, `model.contextWindow`, `coder.maxAccessTier` and
`environment.cache.existingClaim`, and holds them by three cases rendered from the chart (*rendered 2026-11-14*, helm v3.16.3; every golden was rendered again on 2026-11-27 under helm v4.3.2, AD-067, and differs from the first render by its `source.helm` field alone): `coder-cache` (the
coder with `cache.existingClaim`), `coder-tiers` (`MAX_ACCESS_TIER` from `accessTiers.max`, and the model's three variables) and
`coder-run-pods-cache` (run pods with the cache: the coder's mount and volume, the run pod template's, and the admission policy that admits a second claim).
The chart's own `cache.create` (it makes a claim for the release) is **not** ported: an `AgentConfig` names a claim it does not own, and
the operator makes none. *Verified 2026-11-14*: moving the revision from `581aeed` to `4bc6742` changed the seven existing goldens by the revision and the helm
version alone (whatever else changed in `deploy/coder` since `581aeed` is what the three new cases show: nothing of the seven moved), so **the env contract of the seven cases did not move**.

## Differences the operator makes on purpose in the run pods

The run pod comparison is exact except for these, each asserted and taken out in `tests/parity.rs` (`without_the_limits_of_ad_061`) or held apart in
`crates/runtime-kubernetes/tests/run_pods_parity.rs`, never loosened for the rest:

- **AD-061:** the run pod template's containers carry the CPU and ephemeral-storage limits the operator chart's admission policy requires, and the policy has a
  tenth rule, last, that asks for them.
- **ANR-660 (AD-066):** the template's metadata carries the annotation `agents.vymalo.com/size-weight` (`0.25` for `standard`: the larger of `requests.cpu` / 1 vCPU
  and `requests.memory` / 2 GiB, on the grid 0.25, 0.5, 1, 2, 4, 8); the coder chart's has none. With `runPods.nodeType` set the template also carries the required
  node affinity and the policy an eleventh rule, last (`!has(params.data.nodeTypeKey) || ...`), neither of which exists in the coder chart, and neither of which is in
  any golden here: nothing renders them while `nodeType` is empty.
- **ADR 0038, the pull-secret rule's words:** the expression is the coder chart's (`!has(object.spec.imagePullSecrets) || size(...) == 0`); the message says the
  operator's run pod template carries none, where the coder chart's names its own `imagePullSecrets` values (which are the run pods' there and the operator's and
  the API's pods' here). `run_pods_parity.rs` holds the expression equal and the words as ours.

## Regenerating them

By hand; they need `helm` 4 (AD-067), `python3` with PyYAML and a clone of adam-rs that contains the revision. No
cluster, and no network when the clone is there:

```sh
ADAM_RS_DIR=~/src/another-adam-rs cargo xtask golden adam-parity          # rewrite the goldens
ADAM_RS_DIR=~/src/another-adam-rs cargo xtask golden adam-parity --check  # fail if the checked-in ones are stale
```

[`cargo xtask golden adam-parity`](../../../../tools/xtask/src/golden/adam_parity.rs) renders the chart at the pinned
revision for each file in [`tools/adam-parity/cases`](../../../../tools/adam-parity/cases). It reads the revision with
`git archive`, so the clone's checkout does not matter. [`extract.py`](../../../../tools/adam-parity/extract.py) keeps only what
the operator promises (pods, env, mounts, probes, resources, volumes, claims, the MCP file, budgets, the Service selector).
**CI does not run it**: the chart lives in another repository and it needs helm. CI runs the tests against
the checked-in files, which need nothing from the network. To move the pin, change `ADAM_RS_REV` in
`adam_parity.rs` and the revision in `tests/parity.rs` (`the_goldens_say_where_they_came_from`). Then regenerate and read the
diff: **that diff is the change of the env contract**. Then fix `aap-domain` until `cargo test -p aap-domain`
passes, and say in the commit what changed.

The pin also sits in the operator's chart (`defaultAgentImage`), and its golden renders carry it (`deploy/operator/tests/golden/*.yaml`, `cpuguard.yaml` included). Rewrite them in the same change with `UPDATE_GOLDEN=1 sh deploy/operator/tests/render-check.sh`. A stale one fails `render-check.sh` in the `chart` job.

## Differences from §59a's table that the goldens revealed

None in the variable names, defaults or sources: every variable of the three renders is set by `resolve` with
the same source (literal, Secret reference or pod name) and, but for the two above, the same value. The
differences found are in §59a's *structure* and are listed in the READMEs of `aap-ports` and `aap-domain`
(a StatefulSet is needed by `affinity` too; the digest's scope), not in the contract.

## Kept in the context repository

These sections of this page moved on 2026-12-03 to the private context repository, with the long form of the
architecture:

- What differs on purpose
