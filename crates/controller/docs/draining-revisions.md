# Draining revisions

This page explains how the controller keeps a `Draining` revision able to answer, and when it looks at the service again.
It belongs to [aap-controller](../README.md). Release channels are AD-059; the drain is slice R4b.

## How a revision retires

After `status.revisions` is written, each `Draining` revision is put to `RevisionActivity` (`aap_ports`, set with
`Context::with_revision_activity`). Only a positive `Drained` makes it `Retired` and calls `RuntimeProvider::delete` on its
workload. Open runs, no answer, an error and a live revision keep it. `Operator::with_revision_activity` sets the source
and turns the drain on. Without it nothing is retired or woken. `bin/operator` hands it `HttpRevisionActivity` when
`drain.enabled` is true, and the file refuses `drain.enabled` without `activity.enabled`.

## Why a draining revision must stay up

A revision that leaves its release keeps the scale of its last apply. That scale is zero when the service was asleep or
suspended at that apply. A revision at zero replicas refuses the question "do you have open runs?", the controller reads a
refusal as "keep it", and the revision never drains.

## What a pass does

The drain has its own switch, `drain.enabled` in the operator's file. It is off by default. Off, a pass does none of this.

With the switch on, a pass looks at each `Draining` revision before it asks the agent:

1. A workload at zero replicas is raised to one replica per workload with `RuntimeProvider::resume`. The call needs no
   spec, because nothing holds the spec of a revision that left its release. A workload that runs is not touched.
2. A person's `spec.suspend` wins. A suspended service holds every revision at zero, a draining one too, until it resumes.
3. `status.revisions[].readyReplicas` is written for the revision.
4. The revision is put to `RevisionActivity`. Only `Drained` deletes the workload and makes the revision `Retired`.
5. While any revision is `Draining`, the pass asks to be run again at `Resync::pending` (15 seconds by default), not at
   `Resync::settled` (5 minutes).

```mermaid
flowchart TD
  A[pass: status.revisions written] --> B{drain on?}
  B -- no --> Z[nothing woken, settled timer]
  B -- yes --> C{revision Draining?}
  C -- no --> Z
  C -- yes --> D{at zero, and not suspended by a person?}
  D -- yes --> E[resume: one replica] --> F[ask RevisionActivity]
  D -- no --> F
  F -- Drained --> G[delete the workload, Retired]
  F -- Open, NoAnswer or an error --> H[kept, requeue at pending]
```

```mermaid
sequenceDiagram
  participant C as controller pass
  participant R as RuntimeProvider
  participant A as RevisionActivity
  C->>R: status(revision)
  R-->>C: Suspended
  C->>R: resume(revision)
  R-->>C: one replica
  C->>A: drain_of(revision)
  A-->>C: Open, NoAnswer, Drained or an error
  Note over C: only Drained calls delete
```
