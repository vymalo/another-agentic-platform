# aap-operator (the chart): Leader election (K7)

This page is part of [aap-operator (the chart)](../README.md).

## Leader election (K7)

With `replicas: 1` (the default) the chart renders what it always did: one replica, `Recreate`, no leader election. With more than
one, the replicas campaign for a `coordination.k8s.io/v1` `Lease` in the primary namespace (`<fullname>`, the one the `Role` is made
in), and **only its holder reconciles**: the others keep every watcher and cache, are `Ready` (`/readyz` still means "the caches have
listed"), and serve the registry from their own caches, so a failover does not blank the registry. A follower's passes return a 30 s
requeue and write nothing. The holder releases the lease on `SIGTERM`, so the next replica takes it without waiting for it to expire.
The timers are `leaderElection.{leaseSecs,renewSecs,retrySecs}` (15/10/2, the client-go defaults; refused unless
`retry < renew < lease`), the pod's name is the candidate, and the `Role` gains `get` and `update` on the named lease and
`create` on `leases` (no `delete`: a released lease stays, with its holder cleared), **in the primary namespace only**. A pass
is capped at `tuning.reconcileTimeoutSecs` (4 s by default with the election on, and it must be below `lease - renew`, the
margin between the renew deadline and the earliest takeover): a pass that started before the loss can still write until it
ends, so the window is bounded, not zero. The MCP probe keeps 5 s of the pass for its other steps: with the election on,
`toolProbe.timeoutSecs` needs `tuning.reconcileTimeoutSecs` of at least `timeoutSecs + 5`, or the controller would give the probe `min(probe, max(pass - 5, 1))` seconds;
the chart refuses the pair (`toolProbe.timeoutSecs (...) does not fit the pass`) and names the minimum pass, the minimum
`leaderElection.leaseSecs` (`renewSecs + pass + 1`) and one block that fits. **The defaults cannot satisfy it** (a pass of 4 s; the lease
rule holds at 15 s, 4 < 15 - 10): for the default 5 s probe use `leaseSecs: 21`, `renewSecs: 10`, `tuning.reconcileTimeoutSecs: 10`, or lower the probe
(`toolProbe.timeoutSecs: 1` with `reconcileTimeoutSecs: 6` and `leaseSecs: 17`). A `PodDisruptionBudget` of `maxUnavailable: 1` keeps one replica through
a drain. **The status shows `2/2` ready while one writes**: readiness is about the caches, and the lease is the one-writer proof; do
not gate readiness on leadership (the budget would then never allow a drain, and the registry `Service` would drop a replica that
could serve).

## The image

Two images, one workflow, one commit. [`operator-image.yml`](../../../.github/workflows/operator-image.yml) builds both from the same commit:
`ghcr.io/vymalo/another-agentic-platform/operator` from [`docker/operator/Dockerfile`](../../../docker/operator/Dockerfile) and
`ghcr.io/vymalo/another-agentic-platform/api` (the Platform API) from [`docker/api/Dockerfile`](../../../docker/api/Dockerfile).

On a pull request it builds and smoke-tests each. The API's smoke test also runs `api --check` on the configuration this chart renders.
It also runs the kind end-to-ends, among them:

- of the coder and of the leader election;
- of the API (`api-e2e`, D7b2): this chart with the API on, and a folder agent made through it;
- of several watched namespaces (K6b, `namespaces-e2e`), which **is** among the jobs `push` waits for;
- of the whole chain (`chain-e2e`, D13), which is **not** among them. The API makes a coder with an audience. This chart's registry lists it, and a
  pinned orchestrator of the system lists it by audience.

On `main`, after all of those pass, it pushes the images **that passed** as `sha-<7>`, the same tag for both. It pushes them as `latest` too,
unless main has moved on to a newer build (image jobs can finish out of order). A last job runs `cargo xtask chart bump-tag` for each
(`image.tag`, then `api.image.tag`). It pushes **one** commit, `chore(deploy): bump operator and api to sha-<7>`, to `main` as
`github-actions[bot]` (§93 allows it). There is one bump job so that two pushes to `main` cannot race. The cost is that the API's image waits
for the operator's end-to-end. Both also move together when a change touches one. The workspace is one build, so a change in a shared crate
touches both anyway. A deployment pins `sha-<7>`, never `latest`.

**An API failure blocks the operator's release too, and the other way round.** `push` needs every job. That includes `dockerfile-api` and `api-image`, as well as
`image`, `operator-coder-e2e`, `api-e2e`, `namespaces-e2e` and `leader-e2e`. So a red Dockerfile lint, smoke test, `--check` or end-to-end of the API's image on `main` means *no* image is pushed.
It also means *no* tag is bumped, the operator's included, until the next green build. The API's image is not pushed while the coder end-to-end (2.9 GB, the
flakiest job) is red. `api-e2e` is in this workflow, and not in `operator.yml`, because both images are artifacts of this one already and `push` has to wait for it.

The owner confirmed on 2026-12-14 (§60a D7b1) that this stays: one workflow and one commit. Revisit it when the coder end-to-end holds back the API's image twice in a month.

The alternative is two pushes, each after its own jobs. A bump would move each tag only when its own image passed (`cargo xtask chart bump-tag <file> <tag> operator|api` already moves one key
alone). An API change would then never hold back the operator. The price is a bump that has to decide, for each tag, whether its image
passed. It also brings back the race that one commit avoids. Two bumps would be pushed to `main`, one by each run, and the "has main moved on?" test would count the other's.

**`chain-e2e` does not gate the push (D13).** It pulls two third-party images into kind (the system's orchestrator from `ghcr.io`, Postgres from `mirror.gcr.io`). It also reads a pin this repository does not control
([`tests/e2e/chain-orchestrator.yaml`](../tests/e2e/chain-orchestrator.yaml)). A flake of a pull, or a pin that has gone bad, would block the operator's release for a reason that is not the operator's. A red run is a reason to look. It passed on its first run (run 38994193619 at `4929e3c`, *verified 2026-10-17*).

The owner decided on 2026-12-14 (§60a, D13) that it never gates and that it also runs weekly. A red scheduled run opens an issue, or adds a line to the open one. A bad pin then does not go unseen. The weekly run is the whole workflow; `push` and `bump` need a `push` event and do not run.

The chart's registry is the one it reads (`registry.tokenSecret`, `networkPolicy.registry.allowFrom`). That reading, with the system's chart, is D14.

**A new GHCR package is private until it is made public.** After the first push (owner step), for **each** of `operator` and `api`: *Packages → the
package → Package settings → Change visibility → Public*, then check the anonymous pull, from the images repository's `CLAUDE.md` (for the API, say
`api` in both places):

```sh
TOKEN=$(curl -s "https://ghcr.io/token?scope=repository:vymalo/another-agentic-platform/operator:pull" | python3 -c 'import sys,json;print(json.load(sys.stdin)["token"])')
curl -s -o /dev/null -w '%{http_code}\n' -H "Authorization: Bearer $TOKEN" \
  -H 'Accept: application/vnd.oci.image.index.v1+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json' \
  https://ghcr.io/v2/vymalo/another-agentic-platform/operator/manifests/sha-<7>      # 200
```

Until it answers 200, a cluster that pulls it anonymously gets `ImagePullBackOff` (or set `imagePullSecrets`).

## Releases

Production deploys a **release**, never a `sha-<7>` of `main` ([AD-070](../../../docs/architecture/09-architecture-decisions.md), [§59a *Releases*](../../../docs/architecture/README.md)).
[`release-please.yml`](../../../.github/workflows/release-please.yml) keeps a release pull request open on `main`; merging it tags `vX.Y.Z`, and
[`release.yml`](../../../.github/workflows/release.yml) then publishes, without building the images or the charts (the command line is built, AD-071):

- the images `operator:X.Y.Z` and `api:X.Y.Z` (and `:X.Y`, the highest patch; never `latest`): the `sha-<7>` digests `operator-image.yml` pushed for that
  commit after its end-to-ends, copied by digest, each signed (cosign, keyless) and attested (an SPDX SBOM and a provenance);
- this chart at `oci://ghcr.io/vymalo/another-agentic-platform/charts/aap-operator`, version `X.Y.Z`. Its packaged `values.yaml` sets both tags to `X.Y.Z` and
  both digests to those above. [`cargo xtask chart release-pin`](../../../tools/xtask/src/chart/release_pin.rs) writes them in a copy: it refuses the file
  git tracks. The CRDs chart is at `.../charts/aap-operator-crds`, and both are signed;
- the command line `aapctl`, built here for linux x86_64/aarch64 (static, musl) and darwin x86_64/arm64: the four tarballs and a `SHA256SUMS` on the
  release, each with a cosign `.bundle` and a provenance attestation, and a Homebrew formula proposed in `vymalo/homebrew-tap`
  ([install](../../../docs/guides/install-aapctl.md), [AD-071](../../../docs/architecture/09-architecture-decisions.md)).

```sh
helm install aap-operator-crds oci://ghcr.io/vymalo/another-agentic-platform/charts/aap-operator-crds --version X.Y.Z
helm install aap-operator oci://ghcr.io/vymalo/another-agentic-platform/charts/aap-operator --version X.Y.Z -n another-agentic-system -f my-values.yaml
cosign verify ghcr.io/vymalo/another-agentic-platform/charts/aap-operator:X.Y.Z \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  --certificate-identity-regexp '^https://github.com/vymalo/another-agentic-platform/\.github/workflows/release\.yml@refs/(tags/v|heads/main$)'
```

A values file for a release must not set `image.tag`, `image.digest`, `api.image.tag` or `api.image.digest`: the package's are the release. **In git the
tags stay `sha-<7>`**, written by `cargo xtask chart bump-tag` only. So this directory at a release tag names the `sha-<7>` of the commit before it. The version of
`Chart.yaml` is release-please's, marked `# x-release-please-version`. `cargo xtask check release-version` holds it to the workspace's. The goldens show
0.1.0 whatever it says. The package leaves out `tests/` and the two scripts ([`.helmignore`](../.helmignore)). The first time, each chart package
is private until made public, as the images were (above). *Unverified* until the first tag has run it.

## The configuration file

`operator run` reads **one YAML file** and no setting is an environment variable (ANR-962, AD-064; the schema and every key are
in [`bin/operator/README.md`](../../../bin/operator/README.md) and
[`config.example.yaml`](../../../bin/operator/config.example.yaml)). The chart renders it into the ConfigMap `<fullname>`
(`templates/config.yaml`) from the values of this file — `watchNamespaces`, `tuning`, `registry`, `defaultAgentImage`,
`agent.runtimeClassName`, `cacheAllowedClaims`, `maxAccessTier`, `runPods`/`runPodClasses`, `toolProbe`, `retention`,
`replicas`/`leaderElection`, `metering`, `logLevel` and `otel` — mounts it at `/etc/aap-operator/config.yaml`, runs
`args: [run, --config, /etc/aap-operator/config.yaml]`, and rolls with one `checksum/config`. The pod keeps `POD_NAME` (and
`POD_NAMESPACE` with traces on) from the downward API and nothing else.

**There is no secret in it**: `registry.token` names the mounted Secret file, and each trace header names one. An unknown key
is refused at every level and `version` must be `1`. So a misspelt value is a pod that does not start rather than one that runs
on a default. `operator run --check` says whether the file is one the binary accepts. `cargo xtask chart render-checks` runs it on every
golden render (`AAP_OPERATOR_BIN` names the binary; the `chart` job builds it). A chart change that renders a key the binary does
not have, or a value it refuses, fails there.

## The default agent image

An `AgentConfig` that names no `environment.image` runs the operator's default, the coder image (AD-029, [§60a](../../../docs/architecture/README.md),
*Deployment defaults*). The chart sets it with `defaultAgentImage`, which becomes `defaults.agentImage`. It is **a pin of its own**:
`cargo xtask chart bump-tag` moves the operator's `image.tag` and nothing else. Its tests hold that, with a `defaultAgentImage` line in the file.
The operator's image and the coder's have two release trains, this repository's and adam-rs's. §60a says "a
value of its chart that CI bumps by GitOps". The GitOps repository sets and moves that value (`helm.valuesObject` in the Application, see
[`examples/netcup.values.yaml`](../examples/netcup.values.yaml)), and this chart ships a pin that works.

* **What a change does.** A new value is a new digest for exactly the agents that name no image, and so a rollout of them; an agent that
  pins its own image is not touched. Changing it is how a new coder is rolled out to every agent made from the dashboard.
* **The pin the chart ships** is `0.41.0` of `ghcr.io/vymalo/another-adam-rs/coder`, the image `tests/e2e/coder.yaml` runs under the
  operator in kind. The real coder runs up to its startup checks ([`tests/e2e/README.md`](../tests/e2e/README.md)). Its digest was read from
  ghcr.io on 2026-12-16, anonymously: HTTP 200, `sha256:40455550…d55f`. **Two tests hold the two together**: `cargo xtask chart render-checks` and
  `cargo test -p aap-operator --test e2e_fixture` fail when the chart's value and the image of `coder.yaml` differ. A pin that has not been
  through the end-to-end is a pin nobody has seen start.
* **To move it** (by hand or from the GitOps repository's values; there is no automation):

  ```sh
  TAG=sha-<7>                    # a tag of ghcr.io/vymalo/another-adam-rs/coder that CI of adam-rs pushed
  TOKEN=$(curl -s "https://ghcr.io/token?scope=repository:vymalo/another-adam-rs/coder:pull" | python3 -c 'import sys,json;print(json.load(sys.stdin)["token"])')
  curl -s -D - -o /dev/null -H "Authorization: Bearer $TOKEN" \
    -H 'Accept: application/vnd.oci.image.index.v1+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json' \
    https://ghcr.io/v2/vymalo/another-adam-rs/coder/manifests/$TAG | grep -i -E '^HTTP|docker-content-digest'    # 200, and the digest
  ```

  Put `repository:TAG@sha256:<digest>` in `defaultAgentImage` here and in the `ref:` of `tests/e2e/coder.yaml`, and let the end-to-end run
  In the GitOps repository only the value is set.
* **The chart refuses** a value without a tag and a digest, a short digest, white space, and a tag `latest`. The binary refuses white space
  at start. Neither checks that the image exists.
