# Layout of the repository — for coding agents

The page for people is [`docs/reference/layout.md`](../../../docs/reference/layout.md). The table that listed every path in [`CLAUDE.md`](../../../CLAUDE.md) now lives on the four pages below, split by area, with every row as it was written.

## Status

**Status:** design, plus three sets of slices. The first is the v0 operator (§59a, S1 to S9). The second is the admin dashboard (§60a, D1 to D15d). The third is the kagent-grade minimum (§59c, K0 to K11b and K14a). The slice-by-slice status log, with its evidence, is kept in the private context repository. The long form of the architecture is there too. The public arc42 has [an index](../../../docs/architecture/README.md). The first operator is specified in §59a. Each slice that lands code updates that log, the layout table below and the root `README.md`.

## Areas

| Area | Page | Paths |
|---|---|---|
| Docs, tools and agent files | [docs-and-tools.md](layout/docs-and-tools.md) | `docs/`, `CONTRIBUTING.md`, `SECURITY.md`, `tools/`, `.agents/` |
| Library crates | [crates.md](layout/crates.md) | `crates/` |
| Binaries | [binaries.md](layout/binaries.md) | `bin/` |
| Images, charts, CRDs, goldens | [deploy.md](layout/deploy.md) | `docker/`, `deploy/`, `examples/`, `crates/domain/tests/golden/`, `tools/adam-parity/` |
