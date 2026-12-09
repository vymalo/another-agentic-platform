# Repository layout

Each row names a folder or a file group of the repository and what it holds. The agent pages give the rest of each row, with the evidence: [the layout index](../../.agents/docs/reference/layout.md). The status log of the slices is kept in the private context repository. [The architecture pages](../architecture/README.md) say what the code does now.

| Path | What | More |
|---|---|---|
| `docs/.vitepress/`, `docs/package.json` | The documentation site | [detail](../../.agents/docs/reference/layout/docs-and-tools.md) |
| `docs/architecture/README.md` | Index: status, revision history, contents, and the `§N` → file section map | [detail](../../.agents/docs/reference/layout/docs-and-tools.md) |
| `CONTRIBUTING.md`, `SECURITY.md` | How to contribute (claim an issue, build, test, open a pull request) | [detail](../../.agents/docs/reference/layout/docs-and-tools.md) |
| `docs/architecture/01-…12-*.md` | The architecture, split by topic; sections keep their original numbers | [detail](../../.agents/docs/reference/layout/docs-and-tools.md) |
| `docs/mvp.md` | v0 cut (scenarios A–C, D for free) and build order | [detail](../../.agents/docs/reference/layout/docs-and-tools.md) |
| `docs/extensions/release-channels-v1.md` | A2A extension contract consumed by other systems | [detail](../../.agents/docs/reference/layout/docs-and-tools.md) |
| `docs/extensions/agent-registry-v1.md` | Registry contract: the linkset of agent cards the system reads (AD-021) | [detail](../../.agents/docs/reference/layout/docs-and-tools.md) |
| `docs/api/` | The Platform API's contract | [detail](../../.agents/docs/reference/layout/docs-and-tools.md) |
| `tools/dashboards/`, `deploy/operator/dashboards/` | The Grafana dashboards as code | [detail](../../.agents/docs/reference/layout/docs-and-tools.md) |
| `tools/docs-check/` | Diagram + link checker (also run in CI) | [detail](../../.agents/docs/reference/layout/docs-and-tools.md) |
| `Cargo.toml`, `crates/`, `bin/` | The operator's Cargo workspace (§59a) | [crates](../../.agents/docs/reference/layout/crates.md), [binaries](../../.agents/docs/reference/layout/binaries.md) |
| `crates/domain/tests/golden/`, `tools/adam-parity/` | The parity goldens | [detail](../../.agents/docs/reference/layout/deploy.md) |
| `deploy/crds/`, `examples/` | The generated CRDs | [detail](../../.agents/docs/reference/layout/deploy.md) |
| `docker/operator/`, `docker/api/`, `deploy/operator/`, `deploy/operator-crds/` | The operator's image | [detail](../../.agents/docs/reference/layout/deploy.md) |
| `.agents/docs/` | The docs for coding agents, never published (AD-074) | [detail](../../.agents/docs/reference/layout/docs-and-tools.md) |
| `.agents/skills/` | Repo skills | [detail](../../.agents/docs/reference/layout/docs-and-tools.md) |
