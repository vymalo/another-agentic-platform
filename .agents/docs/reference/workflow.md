# Commits, pull requests and related repositories

Moved whole from three sections of [`CLAUDE.md`](../../../CLAUDE.md).

## Commits

Conventional Commits, enforced by `cargo xtask check commit-lint` (local hook and CI):
`<type>[(scope)][!]: <description>`, types
`feat fix docs style refactor perf test build ci chore revert`. The PR title
is validated too.

## Pull requests

- Work on a branch; open a PR against `main`. `gh` and `git push` need the
  interactive zsh profile for credentials: `zsh -i -c 'git push …'`.
- The body must follow `.github/PULL_REQUEST_TEMPLATE.md` (AI governance):
  Summary with a source-of-truth link, Intent, Scope, Verification with
  evidence, Risk, AI Usage Declaration, Reviewer Focus. The `AI Governance`
  check fails otherwise. Source: https://adorsys-gis.github.io/ai-governance/
- Checks: `AI Governance`, `Commit Lint`, `Docs`, `Xtask`.

## Related repositories

- `vymalo/another-agentic-system` — protocol-agnostic orchestration layer; consumes this platform over A2A (the release-channels extension and the agent-registry contract).
- `vymalo/another-agentic-images` — the toolchain images coding runtimes start from.
- `vymalo/another-adam-rs` — the agent harness (AD-022): `adam-coder` and `adam-agent`, one image; the v0 operator (§59a) runs them.
