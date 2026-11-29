# Rules for editing the architecture

Moved whole from the section of the same name in [`CLAUDE.md`](../../../CLAUDE.md), which keeps one line for each rule. The page for people is [Writing docs](../../../docs/writing-docs.md).

- **Never renumber sections.** Cross-references use `§N`. A new section goes
  in the topic file where it belongs, numbered with a letter suffix after its
  neighbour (`§12a`, `§17a`, `§17b`).
- **Every section change updates the index** (`docs/architecture/README.md`):
  the Contents row, the Section index row, and the Revision history for
  anything substantive.
- **Decisions** are `AD-NNN` entries in `11-decisions.md` (next free number),
  referenced from the section they change. Proposed ones are `P-NNN`. Open
  questions stay in §93; strike through and annotate when decided.
- **CRD vs record:** slow-changing desired state is a CRD
  (`agents.vymalo.com/v1alpha1`); per-request or high-churn data (runs, leases,
  conversations, audit) is an application-database record (AD-016).
- **Implementations are swappable at build time (AD-020).** Every provider or
  infrastructure seam is a Rust trait with a conformance testkit;
  implementations are separate crates; binaries only compose them. No
  implementation types in trait signatures, no runtime plugins.
- **No `std::sync` primitive anywhere (AD-081).** No `Mutex`, `RwLock`, `Condvar`, `Barrier`, `Once`, `OnceLock`, `LazyLock` or `mpsc` of `std`, nor `parking_lot`, `once_cell::sync` or `lazy_static`, in code, tests, test kits or statics. Use `tokio::sync` (a `Mutex` awaited, an `OnceCell`, a channel), an atomic, or, where synchronous code must change state in place, a `watch` channel used as a cell (never `blocking_lock`). `clippy.toml` fails the build on the rest.
- **Extensions are versioned by URI.** A breaking change to
  `release-channels/v1` means a `v2` URI and file, not an edit.
- **Mark facts.** Third-party claims are *verified* (checked against source,
  docs or a live system, with the date) or *unverified*.
- **Processes are diagrams.** Describe a process as a Mermaid pair — a
  `sequenceDiagram` for the interaction and a `stateDiagram-v2` for the
  lifecycle — then prose for what the diagrams can't say.

Skill: `edit-architecture` (see *Skills*).
