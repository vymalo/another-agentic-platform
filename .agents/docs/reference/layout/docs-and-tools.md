# Layout: docs, tools and agent files

Moved whole from the Layout table of [`CLAUDE.md`](../../../../CLAUDE.md): the documentation, its checks and the files agents load. For the other areas and the status paragraph, see [the layout index](../layout.md).

| Path | What |
|---|---|
| `docs/.vitepress/`, `docs/package.json` | The documentation site, https://vymalo.github.io/another-agentic-platform/ (ANR-823): VitePress 1.6.4 with `@vaam-apps/vitepress-md3`, the seven sections of `docs/.vitepress/STRUCTURE.md` (copied verbatim from the system; `config.ts` maps the existing files into them and moves none). Build: `npm --prefix docs ci && npm --prefix docs run build` (Node 26, as CI); the workflow is `.github/workflows/docs-site.yml` and the build fails on a dead link (only links to files outside `docs/` pass). A link to a folder's `README.md` is rewritten to its index |
| `docs/architecture/README.md` | Index: status, revision history, contents, and the `§N` → file section map |
| `ROADMAP.md`, `CONTRIBUTING.md`, `SECURITY.md` | This repository's roadmap. How to contribute (claim an issue, build, test, open a pull request) and how to report a vulnerability privately. |
| `docs/architecture/01-…12-*.md` | The architecture, split by topic; sections keep their original numbers |
| `docs/mvp.md` | v0 cut (scenarios A–C, D for free) and build order |
| `docs/extensions/release-channels-v1.md` | A2A extension contract consumed by other systems |
| `docs/extensions/agent-registry-v1.md` | Registry contract: the linkset of agent cards the system reads (AD-021) |
| `docs/api/` | The Platform API's contract (K8): `platform-api-v1.openapi.json`, **generated** (`cargo run -q -p aap-api-server --bin api -- openapi > docs/api/platform-api-v1.openapi.json`; a test fails when it drifts), and `README.md`, the client recipe |
| `tools/dashboards/`, `deploy/operator/dashboards/` | The Grafana dashboards as code (ANR-1423): `operator_dashboard.py` and `api_dashboard.py` (Python 3, standard library) write the JSON beside `deploy/operator/dashboards/README.md` — inside the chart, so `dashboards.enabled` can ship them as `GrafanaDashboard` objects (ANR-1547); **never edit the JSON**. `check.py` (the workflow `dashboards.yml`, which runs only when a dashboard, a generator or a `metrics.rs` changes) fails on a stale file and on a panel that queries a series the two `metrics.rs` do not declare |
| `tools/xtask/`, `.cargo/config.toml` | `cargo xtask <group> <job>`: the repository's own checks and tools, a Cargo workspace of its own (no platform crate is built). [The commands page](../commands.md#cargo-xtask) lists the jobs. `shell.allow` lists the shell scripts still to port; it only shrinks |
| `tools/docs-check/` | Diagram + link checker (also run in CI) |
| `.agents/docs/` | The docs for coding agents, never published (AD-074): the slice-by-slice status log, one agent page per page for people (the same relative path, linked both ways) and the agent-facing docs procedure |
| `.agents/skills/` | Repo skills; `.claude/skills/*` are symlinks to them |
