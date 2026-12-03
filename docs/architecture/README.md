# Architecture

The public arc42 of another-agentic-platform: one file per section, in the sections that have something true to say.
The long form of the architecture, with its `§N` sections, and the decisions are kept in the private context
repository.

| File | Section | Mode | Last checked against the code |
| --- | --- | --- | --- |
| [01-introduction-and-goals.md](01-introduction-and-goals.md) | Introduction and goals | Explanation | 2026-12-03, commit `cb0a61f` |
| [03-context-and-scope.md](03-context-and-scope.md) | Context and scope | Reference | 2026-12-03, commit `cb0a61f` |
| [05-building-block-view.md](05-building-block-view.md) | Building block view | Reference | 2026-12-03, commit `cb0a61f` |
| [09-architecture-decisions.md](09-architecture-decisions.md) | Architecture decisions: the titles of the `AD-NNN` decisions | Reference | 2026-12-03, commit `cb0a61f` |
| [12-glossary.md](12-glossary.md) | Glossary | Reference | 2026-12-03, commit `cb0a61f` |
| [10-control-plane-and-crds.md](10-control-plane-and-crds.md) | Not an arc42 section: the permissions of the Platform API | Reference | Held equal to `aap_api::permission` by `crates/api/tests/permission.rs` |

`10-control-plane-and-crds.md` keeps the name of the section it came from, because a test reads that path. It holds the
permission of each route and the table of permissions and roles (AD-032).
