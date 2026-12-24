# 5i. How the blocks are checked

The commands that every change runs, and the jobs of the two workflows that run them. Back to
[the building block view](05-building-block-view.md).

## Commands

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo nextest run --workspace --locked
cargo test --doc --workspace --locked
cargo run -q -p aap-operator -- crdgen | diff deploy/crds/agents.vymalo.com.yaml -   # the drift check
```

## The Operator workflow

[`.github/workflows/operator.yml`](../../.github/workflows/operator.yml) runs on changes to the crates, the binaries, the
manifests, the CRDs, the examples and its own file. A first job, `changes`, decides which of the others run. It fails
open: a change to a workflow or to the shared build files turns every area on. A last job, `gate`, fails when any job that
ran failed, and is the one check to require.

| Job | What it proves |
|---|---|
| `fmt` | `cargo fmt --all --check` |
| `clippy` | `cargo clippy --workspace --all-targets --locked -- -D warnings` |
| `test` | `cargo nextest run --workspace --locked` (every test in its own process; the cluster cases skip without a kubeconfig), then `cargo test --doc --workspace --locked` for the doctests, which nextest does not run |
| `dependencies` | `cargo xtask check dependencies`: TLS is rustls on aws-lc-rs with no `ring`, and no second TLS stack or HTTP client enters the lock file |
| `deny` | `cargo deny check`: licences, advisories, banned crates and unknown sources, as `deny.toml` says |
| `crds-drift` | `crdgen` prints exactly `deploy/crds`, and the CRDs chart holds the same file |
| `kind` | A kind cluster takes the previous commit's CRDs and objects first, then the new CRDs over them (the stored objects stay valid), then the examples (accepted) and each file of `examples/invalid` (refused, for the reason it states). It also proves that an explicit null for an optional field is pruned, not refused |
| `runtime-kubernetes` | The provider against a real API server: the conformance suite of `aap-ports` and the crate's cluster cases, with skipping forbidden |
| `store-postgres` | Its statements as text (quoting, reserved names, the connection string), its steps against a fake cluster and fake Secrets (what a retry leaves alone, what a failure undoes, what a release keeps), and the two cases against a real PostgreSQL server named by `AAP_TEST_PG_ADMIN_URI` (CI job `store-postgres`) |
| `store-cnpg` | The provisioner against a cluster with CloudNativePG installed (the release manifest, pinned by version and checked by sha256) |
| `objects-kubernetes` | The Platform API's store as an identity that holds the crate's `Role` and nothing else, with no right on Secrets |
| `operator-e2e` | The `operator` binary against a kind cluster with a stand-in image: Ready, deletion and the registry. It also runs the leader election's cases, and a case with the CRDs of the shared kinds missing |
| `gate` | Fails when a job that ran failed or was cancelled |

## The images workflow

[`.github/workflows/operator-image.yml`](../../.github/workflows/operator-image.yml) covers what only the images and the
charts show. One workflow builds both images from one commit and bumps both tags in one commit, because two workflows
would race. It starts with `changes` and ends with `gate`, as above.

| Job | What it proves |
|---|---|
| `chart` | `helm lint` of both charts, the render checks of `deploy/operator` (goldens, RBAC, refusals, the CRDs chart against `deploy/crds`, the API's `Role` against the objects crate's `rbac.yaml`) and `kubeconform` in strict mode |
| `dockerfile`, `dockerfile-api` | `hadolint` of the operator's and the API's Dockerfiles |
| `scripts` | `shellcheck`, and that `bump-tag.sh` edits only the tag it was asked for |
| `bump-dry-run` | Shows the edit the tag bump would make |
| `image` | Builds the operator image and smoke-tests it: the user, the binary starts, `crdgen` prints the checked-in CRDs, and there is no shell. The image is kept as an artifact for the jobs after it |
| `api-image` | The same for the Platform API image, plus `api --check` on the configuration the chart renders for each tested shape of values |
| `operator-coder-e2e` | The real adam-rs coder image run by the operator in kind: Ready, the card through the Service, the registry listing and a deletion that keeps the claim |
| `api-e2e` | The deployed Platform API and `aapctl` against a kind cluster |
| `chain-e2e` | An agent made through the API and listed by a pinned orchestrator. It does not gate the push |
| `run-pods-e2e` | Run pods, the egress proxy and the git sandbox with the real coder. It does not gate the push |
| `meter-e2e` | The pod-minute meter against a stub broker and a stub collector. It does not gate the push |
| `cpuguard-e2e` | The CPU guard's Role rule and numbers under real RBAC, and a burning pod read through a real metrics-server. It gates the push; its metrics-server image is pinned by digest |
| `sleep-e2e` | A coder with `scaling.idleTimeout` goes to sleep and wakes by the annotation, plus the node tests of the scripted model. It does not gate the push |
| `k10-e2e` | A catalogue tool called by an agent. It does not gate the push |
| `namespaces-e2e` | Two watched namespaces, each with its own `Role`, and a third that is not watched |
| `shared-kinds-e2e` | The shared kinds, their references, a deleted profile that blocks the service, and a route's `Ingress`. It does not gate the push |
| `shared-postgres-e2e` | Two agents on one PostgreSQL server: each has its own database, role and Secret, and the server refuses each the other's. It does not gate the push |
| `leader-e2e` | Two replicas, one `Lease`, a killed holder replaced and a stopped one released at once |
| `push` | On `main`, pushes both images as `sha-<7>` and `latest`, after `chart`, both Dockerfile jobs, `scripts`, both image jobs, `operator-coder-e2e`, `api-e2e`, `namespaces-e2e` and `leader-e2e` |
| `bump` | On a push to `main`, one commit sets both tags in `deploy/operator/values.yaml` |
| `gate` | Fails when a job that ran failed or was cancelled |

The end-to-end scripts are in [`deploy/operator/tests/e2e`](../../deploy/operator/tests/e2e/README.md). Which jobs gate
`push` is a decision of the owner, written at the top of the workflow file. The parity goldens are tested in CI against the
checked-in files but regenerated by hand: [`cargo xtask golden adam-parity`](../../tools/xtask/src/golden/adam_parity.rs) needs helm and a
clone of another repository.
