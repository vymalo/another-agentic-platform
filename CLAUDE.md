# Agent guide — another-agentic-platform

`AGENTS.md` is a symlink to this file. Edit `CLAUDE.md` only.

## What this is

A Kubernetes-native platform for running **durable, versioned, independently
addressable AI agent services on disposable compute**. Formerly the
`lightbridge-agents` draft. Status and layout: [docs/reference/layout.md](docs/reference/layout.md),
and for agents [.agents/docs/reference/layout.md](.agents/docs/reference/layout.md).

## How we work

This repository follows AA-SSDLC. Load the `aa-ssdlc` skill before any change. It holds the
gates, the risk tiers and the documentation rules. Install or update the skills with
`npx skills add vaam-apps/aa-ssdlc`, pinned in `skills-lock.json`.

Rules of this repository that override the skills:

- Decisions are `AD-NNN` entries, written with `edit-architecture`, not MADR files (overrides `aa-madr`). They and the long form of the architecture (fixed `§N` numbers, never renumbered) are kept in the private context repository, `adr/another-agentic-platform/` and `projects/another-agentic-platform/architecture/`.
- `docs/architecture/` is a small public arc42 (`aa-arc42`); section 9 lists the decision titles. `10-control-plane-and-crds.md` keeps its name: `crates/api/tests/permission.rs` reads it.
- No Markdown page is over 2,400 words (`cargo xtask check docs-guardrails`).

## Rules for editing the architecture (the long form)

Full text: [architecture-rules.md](.agents/docs/reference/architecture-rules.md). Skill: `edit-architecture`.

- Never renumber sections; a new one takes a letter suffix (`§12a`).
- Every section change updates the index, `docs/architecture/README.md`.
- Decisions are `AD-NNN`, proposals `P-NNN`, open questions stay in §93.
- A CRD holds slow desired state; runs, leases and audit are records (AD-016).
- Seams are Rust traits with testkits, swapped at build time (AD-020). Code follows the `aa-hexagonal` skill: one port per kind of work, a facade over its adapters, a testkit per port. Only the root calls builders. Load it before you add a port, an adapter or a root.
- No `std::sync` primitive anywhere (AD-081).
- Extensions are versioned by URI.
- Mark third-party facts *verified* or *unverified*.
- A process is a Mermaid pair.

## Commands

All of them: [commands.md](.agents/docs/reference/commands.md). A new check or tool is a `cargo xtask <group> <job>` (`tools/xtask`), never a shell script.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo nextest run --workspace --locked   # install: cargo install cargo-nextest --locked
cargo test --doc --workspace --locked    # nextest skips doctests
node tools/docs-check/check-docs.mjs
```

## Commits and pull requests

Conventional Commits, enforced by `cargo xtask check commit-lint`. The pull request body
follows `.github/PULL_REQUEST_TEMPLATE.md`. Details and related repositories:
[workflow.md](.agents/docs/reference/workflow.md).

## Skills

Which skill to load, and the order when they disagree: [skills.md](.agents/docs/reference/skills.md).
