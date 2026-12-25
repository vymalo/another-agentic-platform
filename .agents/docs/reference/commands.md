# Commands

Moved whole from the Commands section of [`CLAUDE.md`](../../../CLAUDE.md), which keeps the checks CI runs first.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo nextest run --workspace --locked   # CI's test step (profile `ci` in .config/nextest.toml); includes the CRD drift check; the cluster tests skip. Install: cargo install cargo-nextest --locked
cargo test --doc --workspace --locked    # doctests: nextest does not run them
cargo test --workspace --locked          # also works; nextest runs the same tests, each in its own process
cargo deny --locked check                # deny.toml: advisories, licences, bans, sources (CI job `deny` of operator.yml); versions of third-party crates live only in the root [workspace.dependencies]
AAP_TEST_KUBECONFIG=$HOME/.kube/config cargo test -p aap-runtime-kubernetes --test cluster   # a throwaway cluster, e.g. kind
docker build -t aap-stub:ci bin/operator/tests/stub && kind load docker-image aap-stub:ci --name aap   # the stand-in image
AAP_TEST_KUBECONFIG=$HOME/.kube/config cargo test -p aap-operator --test cluster   # the operator binary against that cluster
AAP_TEST_KUBECONFIG=$HOME/.kube/config cargo test -p aap-store-cnpg --test cluster   # a cluster with CloudNativePG installed (see operator.yml, job store-cnpg)
cargo xtask cluster coder-e2e               # the real coder image (2.9 GB) in a kind cluster that has the operator image loaded
cargo xtask cluster sleep-e2e               # the same image goes to sleep and is woken by the annotation
cargo xtask cluster k10-e2e                 # a folder agent calls the tool catalogue's Kubernetes server
npm --prefix tools/docs-check ci          # once per clone
node tools/docs-check/check-docs.mjs      # every diagram parses, every relative link resolves
node --test tools/release/release.test.mjs # the aapctl release's tap tooling (also the `scripts` job of operator-image.yml)
docker compose --profile api-docs up -d swagger-ui   # Swagger UI over docs/api/*.openapi.json on http://127.0.0.1:8104 (CONTRIBUTING.md)
git config core.hooksPath .githooks       # once per clone: local Conventional Commits hook
```

## cargo xtask

`cargo xtask <group> <job>` runs the repository's own checks and tools (`tools/xtask`). A new one goes there, never into a shell script: `check no-shell` fails on a `.sh` file that `tools/xtask/shell.allow` does not list. Add `--help` for the arguments.

```sh
cargo xtask check no-shell                 # no new shell script; the list only shrinks
cargo xtask check commit-lint --message "feat: x"   # the commit-msg hook and the Commit Lint workflow
cargo xtask check dependencies             # rustls on aws-lc-rs, no ring, one reqwest; CARGO_FLAGS=--offline works
cargo xtask check docs-checker             # the diagram and link checker judges three known pages right
cargo xtask check docs-guardrails          # the agent guide's budget, long pages, the prose of changed pages
cargo xtask check release-version          # one version for the workspace and both charts
cargo xtask check release-skip             # every release-PR skip is the exact guard
cargo xtask check release-branch-author DIR   # the top commit of DIR is release-please's own
AAP_OPERATOR_BIN=target/debug/operator cargo xtask chart render-checks   # the guarantees of the chart: the goldens, each component's objects, refused values, the CRDs chart, the packages, the values of the end-to-end tests; needs Helm 4 (AD-067). --update rewrites the goldens
cargo xtask chart api-shapes DIR           # the API's configuration file for every tested shape, for `api --check`; needs helm
cargo xtask chart api-config FILE -f values.yaml   # the same file for your own values
cargo xtask chart bump-tag FILE sha-<7> api   # CI's: the image tag in git
cargo xtask chart release-pin FILE X.Y.Z sha256:... sha256:...   # CI's: both images in a release's copy
cargo xtask cluster run-pods-admission NAMESPACE SERVICE   # the run pods' admission policy, asked by dry runs of a real API server; needs kubectl
cargo xtask cluster limits-canary NAMESPACE CLASS   # whether a runtime class enforces a memory limit; needs a cluster with nodes
cargo xtask cluster leader-e2e              # leader election in a throwaway kind cluster that has operator:smoke and aap-stub:ci; needs helm and docker
cargo xtask cluster namespaces-e2e          # one operator and two watched namespaces, in the same kind of cluster; needs helm
cargo xtask cluster api-e2e                 # the deployed Platform API, a tool provider and aapctl, in the same kind of cluster; needs helm, docker
cargo xtask cluster chain-e2e               # the Platform API, the registry, a pinned orchestrator and the traces, in the same kind of cluster; needs helm, docker, ghcr.io
cargo xtask cluster meter-e2e               # the pod-minute meter against a stub broker and collector, in the same kind of cluster; needs helm, node, docker
cargo xtask cluster shared-kinds-e2e        # an agent that uses the shared kinds, and a route, in the same kind of cluster; needs helm
cargo xtask cluster cpuguard-e2e            # the CPU guard's rights and the metrics it reads, in the same kind of cluster; needs helm and metrics-server's image
cargo xtask cluster run-pods-e2e            # the real coder (3 GB) runs its commands in pods of their own, in the same kind of cluster; needs helm
cargo xtask cluster cpuguard-coder-e2e      # the real coder flags a run pod that burns CPU (about 12 minutes); needs helm
cargo xtask cluster gvisor-k3d              # a run pod under gVisor's runsc in a k3d cluster it makes and deletes; needs docker, k3d, helm
cargo xtask cluster shared-postgres-e2e     # two agents on one PostgreSQL server, in the same kind of cluster; needs helm
cargo xtask golden auth-fixtures           # a new set of the test certificates of aap-auth-workload; needs OpenSSL 3.5
cargo xtask golden adam-parity --check     # the parity goldens; needs ADAM_RS_DIR, helm 4, python3 with PyYAML
cargo xtask release homebrew-smoke         # installs a published aapctl through Homebrew (release.yml)
cargo test --manifest-path tools/xtask/Cargo.toml --locked
```
