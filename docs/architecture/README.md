# Architecture

The public arc42 of another-agentic-platform: one file per section, in the sections that have something true to say.
The long form of the architecture, with its `§N` sections, and the decisions are kept in the private context
repository.

| File | Section | Mode | Last checked against the code |
| --- | --- | --- | --- |
| [01-introduction-and-goals.md](01-introduction-and-goals.md) | Introduction and goals | Explanation | 2026-12-03, commit `cb0a61f` |
| [03-context-and-scope.md](03-context-and-scope.md) | Context and scope | Reference | 2026-12-03, commit `cb0a61f` |
| [05-building-block-view.md](05-building-block-view.md) | Building block view: the container view and the index of the block groups | Reference | 2026-12-09, commit `cb85f3b` |
| [05a-types-and-ports.md](05a-types-and-ports.md) | Building blocks: types, ports and pure logic | Reference | 2026-12-09, commit `cb85f3b` |
| [05b-kubernetes-adapters.md](05b-kubernetes-adapters.md) | Building blocks: adapters for Kubernetes | Reference | 2026-12-09, commit `cb85f3b` |
| [05c-platform-api-and-clients.md](05c-platform-api-and-clients.md) | Building blocks: the Platform API and its clients | Reference | 2026-12-09, commit `cb85f3b` |
| [05d-controller-and-registry.md](05d-controller-and-registry.md) | Building blocks: the controller, the registry and the agent front | Reference | 2026-12-09, commit `cb85f3b` |
| [05e-sleep-wake-and-meter.md](05e-sleep-wake-and-meter.md) | Building blocks: sleep, wake and the pod-minute meter | Explanation | 2026-12-09, commit `cb85f3b` |
| [05f-usage-and-traces.md](05f-usage-and-traces.md) | Building blocks: usage and traces | Reference | 2026-12-09, commit `cb85f3b` |
| [05g-binaries-images-and-deploy.md](05g-binaries-images-and-deploy.md) | Building blocks: binaries, images, charts and examples | Reference | 2026-12-09, commit `cb85f3b` |
| [05h-crates-to-binaries.md](05h-crates-to-binaries.md) | Building blocks: from ports to binaries | Reference | 2026-12-09, commit `cb85f3b` |
| [05i-how-the-blocks-are-checked.md](05i-how-the-blocks-are-checked.md) | Building blocks: how they are checked | Reference | 2026-12-09, commit `cb85f3b` |
| [09-architecture-decisions.md](09-architecture-decisions.md) | Architecture decisions: the titles of the `AD-NNN` decisions | Reference | 2026-12-07, commit `f8c49e6` (AD-086 added) |
| [09a-cnpg-ref.md](09a-cnpg-ref.md) | Amendment to AD-024 (AD-092): a database on a CloudNativePG cluster that the operator makes | Reference | 2026-12-23 |
| [12-glossary.md](12-glossary.md) | Glossary | Reference | 2026-12-03, commit `cb0a61f` |
| [10-control-plane-and-crds.md](README.md) | Not an arc42 section: the permissions of the Platform API | Reference | Held equal to `aap_api::permission` by `crates/api/tests/permission.rs` |

`10-control-plane-and-crds.md` keeps the name of the section it came from, because a test reads that path. It holds the
permission of each route and the table of permissions and roles (AD-032).
