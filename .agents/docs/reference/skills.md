# Skills

Moved whole from the Skills section of [`CLAUDE.md`](../../../CLAUDE.md); "this file" below means that file.

Skills live in `.agents/skills/` (symlinked into `.claude/skills/`). Most are
vendored from `addyosmani/agent-skills`, `actionbook/rust-skills`,
`leonardomso/rust-skills`, `docker/skills` and `vymalo/another-adam-rs` (the
`adam-*` skills it provides) and pinned in `skills-lock.json` — update them with
the skills CLI, never by hand-editing their files.

**Precedence when they disagree:** this file's rules → the repo's own skill
(`edit-architecture`) → `aa-*` skills → vendored skills (adam-rs's included). For example, `documentation-and-adrs`
suggests standalone ADR files; decisions here are `AD-NNN` entries in
`docs/architecture/11-decisions.md`, and sections keep their `§N` numbers.

Start with `using-agent-skills` if unsure which applies.

| When you are… | Use |
|---|---|
| Starting any change; the gates, risk tiers and change records | **`aa-ssdlc`** (it routes to the other `aa-*` skills) |
| Editing the architecture, recording an AD, closing an open question | **`edit-architecture`** (repo skill) |
| Explaining the reasoning behind a decision | `documentation-and-adrs` (style only — format per `edit-architecture`) |
| Turning a vague idea into a design | `idea-refine`, `interview-me` (ask the owner one question at a time) |
| Specifying a CRD, an extension or an MVP step | `spec-driven-development`, then `planning-and-task-breakdown` |
| Making a decision that is hard to reverse (CRD shape, extension URI, provider boundary) | `doubt-driven-development` |
| Checking a claim about Kubernetes, a protocol, a product or its licence | `source-driven-development` — and mark it *verified* with date + source |
| Designing a CRD, provider interface (`RuntimeProvider`, `WorkflowProvider`, …) or public API | `api-and-interface-design`; Rust side: `m04-zero-cost`, `m05-type-driven` |
| Security model: identity, credential broker, egress, tenancy | `security-and-hardening` |
| Operator, runtimes, probes, scale-to-zero | `domain-cloud-native`, `m12-lifecycle`, `m07-concurrency` |
| Designing how the platform runs an adam agent: an agent folder, or the runtime embedded in a platform binary | `adam-agent-folder`, `adam-embed` |
| The A2A extensions an adam agent supports (the release-channels and registry contracts it meets) | `adam-a2a-extensions` |
| Storage behind an adam runtime, a new `Store` or `Notifier` backend (AD-020 seams) | `adam-store-adapter` |
| Building, publishing or deploying the adam-coder image | `adam-coder-deploy` |
| Moving to a newer adam-rs revision | `adam-upgrade` |
| Observability (§48–50) | `observability-and-instrumentation` |
| Implementing anything | `incremental-implementation` + `test-driven-development` |
| Rust: first stop for any Rust question | `rust-router`, which dispatches to the `m01`…`m15` skills |
| Rust: borrow-checker, ownership, smart pointers, mutability errors | `m01-ownership`, `m02-resource`, `m03-mutability` |
| Rust: errors | `m06-error-handling`, `m13-domain-error` |
| Rust: domain model (services, revisions, runs, leases) | `m09-domain`, `m05-type-driven` |
| Rust: crates, workspace, features | `m11-ecosystem`, `rust-learner`, `rust-deps-visualizer` |
| Rust: navigating or refactoring code | `rust-code-navigator`, `rust-symbol-analyzer`, `rust-trait-explorer`, `rust-call-graph`, `rust-refactor-helper` |
| Rust: rules catalogue / anti-patterns | `rust-skills`, `coding-guidelines`, `m15-anti-pattern`; `unsafe-checker` if `unsafe` ever appears |
| Control-plane API and UI (§60–61) | `domain-web`, `frontend-ui-engineering`, `browser-testing-with-devtools` |
| Something broke | `debugging-and-error-recovery` |
| Performance or cold starts (§80) | `performance-optimization`, `m10-performance` |
| Before opening or merging a PR | `code-review-and-quality`, `code-simplification`, `git-workflow-and-versioning` |
| CI workflows | `ci-cd-and-automation` |
| Versioning an API/CRD or retiring one (§62) | `deprecation-and-migration` |
| Releasing | `shipping-and-launch` |
| Setting or raising the quality bar | `constraint-driven-development` |
| Editing this file or other agent context | `context-engineering` |

Not for direct use: `core-actionbook`, `core-agent-browser`, `core-dynamic-skills`,
`core-fix-skill-docs` (internal helpers invoked by other rust-skills workflows),
`meta-cognition-parallel` (experimental), `rust-skill-creator`, `rust-daily`,
`m14-mental-model` (learning aids). Off-domain here: `domain-cli`,
`domain-embedded`, `domain-fintech`, `domain-iot`, `domain-ml`.
