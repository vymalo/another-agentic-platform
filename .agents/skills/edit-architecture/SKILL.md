---
name: edit-architecture
description: Change the architecture of another-agentic-platform - the public arc42 in docs/architecture/, a decision (AD-NNN), a proposal (P-NNN) or an open question, or an extension contract in docs/extensions/. Use for any edit under docs/architecture/ or docs/extensions/, and before recording a decision.
---

# Editing the platform architecture

The architecture has two homes:

- **Public, in this repository:** a small arc42 in `docs/architecture/`, one file per section
  (`NN-<section>.md`), indexed by `docs/architecture/README.md`. Section 9
  (`09-architecture-decisions.md`) lists the number and title of every decision.
- **Private:** the decisions (`AD-NNN`), the proposals (`P-NNN`), the open questions and the long form of the
  architecture with its fixed `§N` sections live in the owner's private context repository. Never name or link that
  repository in this one: write "the private context repository".

## Procedure

1. **A change to what the system is or does** (context, building blocks, glossary): edit the arc42 section file in
   `docs/architecture/`, in one Diátaxis mode (`aa-arc42`). Each file stays under 2,400 words
   (`tools/docs-check/guardrails.sh`). A new section gets the next arc42 number and a row in
   `docs/architecture/README.md`, with the date and commit it was checked against.
2. **A decision?** Write the `AD-NNN` entry (next free number, one or two sentences) in the private context repository,
   in its decisions file, through a pull request there. Then add its row (number and title) to the table of
   `09-architecture-decisions.md` here, and update the count above the table. A proposal is a `P-NNN` there; it gets no
   row here until it is accepted.
3. **Answering an open question?** Do it in the private context repository: strike the question through and add
   `Decided: … (AD-NNN).` Do not delete it.
4. **A long-form section (`§N`)** is edited in the private context repository. Sections keep their numbers; a new one
   takes a letter suffix (`§17a`). Never renumber.
5. **Extension contract change?** Breaking → a new `docs/extensions/<name>-v2.md` and a new URI; the v1 file stays.
   Non-breaking → edit v1 and say so in its header.
6. **Keep names a test reads:** `docs/architecture/10-control-plane-and-crds.md` keeps its name
   (`crates/api/tests/permission.rs` reads it).
7. **Facts** about third-party projects: mark *verified* with the date and the source you checked, or *unverified*.
8. **Processes** get a Mermaid pair (`sequenceDiagram` + `stateDiagram-v2`, `aa-c4`).

## Verify before opening the PR

```sh
npm --prefix tools/docs-check ci
node tools/docs-check/check-docs.mjs        # must print "docs OK"
sh tools/docs-check/guardrails.sh origin/main
```

Then a PR following `.github/PULL_REQUEST_TEMPLATE.md`, with the checkers' output as verification evidence. A decision
made in the private context repository is linked from that pull request, not from this one.
