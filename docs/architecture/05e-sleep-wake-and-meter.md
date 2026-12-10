# 5e. Sleep, wake and the pod-minute meter

Two processes of the controller are too long for a table row: an agent that sleeps and wakes, and the meter that counts
pod minutes. Each is drawn as a pair: a sequence diagram for who does what, and a state diagram for the lifecycle.
Both run only on the replica that leads. Back to [the building block view](05-building-block-view.md) and to
[the controller](05d-controller-and-registry.md).

## Sleep and wake

An agent with `scaling.idleTimeout` sleeps when it has reported no work for that long. The workload goes to zero, and a
record in `status.sleep` says why. The idle loop only proposes a sleep. The service reconciler is the one writer of
`status.sleep`, because it applies the whole status and a second writer would be overwritten.

```mermaid
sequenceDiagram
  accTitle: Sleep and wake of one agent
  accDescr: The idle loop polls an agent and leaves a mark. The service reconciler writes the sleep record and scales the workload to zero. A change of the wake-at annotation, or a due schedule, makes the reconciler scale it up again.
  participant L as Idle loop
  participant A as Agent activity endpoint
  participant R as Service reconciler
  participant K as API server
  participant W as RuntimeProvider
  loop every sleep poll
    L->>A: poll activity
    alt poll fails or agent is busy
      A-->>L: error or busy, counted as busy
      Note over L: the idle clock restarts, the agent stays awake
    else agent is idle
      A-->>L: idle, no schedule due within wakeAhead
    end
  end
  Note over L: idle for idleTimeout
  L->>A: ask once more, the drain
  A-->>L: still idle
  L->>R: a mark, and a nudge
  R->>K: write status.sleep, server-side apply
  R->>W: hold the workload at zero
  Note over R,K: the mark is dropped when older than one poll period plus one pass limit
  K-->>R: wake-at annotation changed, or nextDueAt minus wakeAhead reached
  R->>K: write status.sleep.waking
  R->>W: scale up
  W-->>R: runtime Ready
  R->>K: remove status.sleep
```

```mermaid
stateDiagram-v2
  accTitle: Lifecycle of the sleep record
  accDescr: An agent is running, sleeping, waking or suspended. Suspend always wins. A wake that takes longer than wakeTimeout stays waking and says so.
  [*] --> Running
  Running --> Running: poll fails or agent busy, counted as busy
  Running --> Sleeping: idle poll confirmed, record written, workload at zero
  Sleeping --> Waking: wake-at differs from wakeAtSeen, or schedule due
  Waking --> Running: runtime Ready, record removed
  Sleeping --> Suspended: spec.suspend, record removed
  Waking --> Suspended: spec.suspend, record removed
  Sleeping --> Running: idleTimeout removed, record removed
  Waking --> Running: idleTimeout removed, record removed
  Waking --> Waking: past wakeTimeout, says so and never sleeps again for it
  Suspended --> Sleeping: refused, a suspended agent is never put to sleep
```

What the diagrams cannot say:

- A failed poll counts as busy, so an agent that cannot be reached is never put to sleep on a guess.
- A running agent whose answer says a schedule is due within `wakeAhead` (2 minutes by default) is not idle.
- The loop never polls an agent whose `status.sleep` is present. A poll goes through the activator and would wake it.
- A wake is a changed `agents.vymalo.com/wake-at` annotation, not a later one. A clock that runs backwards, a value in
  another zone and a value that is not a date all wake the agent. A removed annotation is not a wake.
- The decision is a function of the object, so a restarted operator, whose marks are gone, reaches the same answer.
- The activator ([5d](05d-controller-and-registry.md)) runs as the operator's `activator` command, one per watched
  namespace, while `activity.enabled` is on. A request to a sleeping agent wakes it. It has not run on a real cluster yet.

## The pod-minute meter

Every period (30 seconds by default) the leader lists the run pods and the agents' own pods. For each pod it works out
the whole minutes the pod ran and that were not sent yet. It sends one `PodMinuteEvent` per minute through a `UsageSink`,
for the account that an `AccountSource` names. A minute counts when the pod was Running at any instant in it, idle or not.
A Pending pod never counts.

```mermaid
sequenceDiagram
  accTitle: One pass of the pod-minute meter
  accDescr: The meter lists pods, counts the minutes, asks for the account, sends one event per minute to the collector and removes a pod's record when the minutes are delivered. A pod that vanished is stored as a tombstone before anything is sent.
  participant M as Meter
  participant K as API server
  participant S as AccountSource
  participant U as UsageSink
  participant C as OTLP collector
  participant T as Tombstone ConfigMap
  M->>K: list pods and read the owner chain
  K-->>M: pod facts
  alt a pod is missing from a complete listing
    M->>T: write its facts, before any send
    T-->>M: stored, or Forbidden and TooLarge fall back to memory
  end
  M->>S: account of this pod
  alt no account for this pod
    S-->>M: none, the minutes count as unattributed
  else account unavailable
    S-->>M: error, the minute is held until the next pass
  else account found
    S-->>M: opaque account id
    M->>U: one event per minute, same event_id on a repeat
    alt sink is down
      U-->>M: error, this minute and the later ones are held
    else sink took the event
      U->>C: OTLP over HTTP, JSON logs
      alt collector answers 2xx
        C-->>U: 2xx
        M->>T: delete the record once all minutes are delivered
      else collector refuses for good
        C-->>U: 400, 415 or 422
        M->>M: forget the event and count it
      end
    end
  end
```

```mermaid
stateDiagram-v2
  accTitle: Lifecycle of one pod in the meter
  accDescr: A pod is listed, then its minutes are sent. A minute is held when the account or the sink is unavailable. A pod that vanishes is closed, and its tombstone is removed when the minutes are delivered or after 24 hours.
  [*] --> Listed: seen in a pod listing
  Listed --> Listed: minute over, event delivered, cursor moves
  Listed --> Held: account unavailable or sink down
  Held --> Listed: next pass asks again
  Listed --> Unattributed: no account for the pod
  Unattributed --> Listed: account found on a later pass
  Unattributed --> Skipped: older than the 24 hour backfill bound, counted
  Listed --> Vanished: missing from a complete listing
  Vanished --> Tombstoned: minutes not known delivered, record written first
  Vanished --> Closed: every minute delivered
  Tombstoned --> Tombstoned: new leader reads the record and resends, same event_id
  Tombstoned --> Closed: minutes acknowledged
  Tombstoned --> Closed: 24 hour bound passed
  Closed --> [*]
```

What the diagrams cannot say:

- The meter is off unless the operator's file sets `metering.enabled`. The operator then composes the sink and the two
  account sources. It also composes the tombstone store, unless no namespace is watched: then the facts of vanished pods
  stay in memory.
- The cursor of each pod is in memory. A restart or a new leader derives the same minutes with the same `event_id`s, and
  the collector removes the repeats. The backfill bound limits the repeat.
- A vanished pod is closed through the minute that holds the earlier of its last `finishedAt` and the last time it was
  seen Running. Three losses remain. One is up to one period plus the partial minute. Another is a pod that began and vanished
  between two listings. The third is any time the meter was not running.
- A tombstone is a `ConfigMap` in the operator's own namespace, one per watched namespace. Only the operator's account
  writes it, so nobody can forge or erase a record from a tenant's namespace. The store adds no new verb to the operator's
  `Role`.
- The identity of a run pod is its labels and its run id. The identity of an agent pod is the `AgentService` its owner
  chain ends at, read by `get`. A chain that ends nowhere has no identity.
- `now` is this replica's clock. A skew margin (5 seconds by default) keeps a minute that is not over on the API server's
  clock from being sent.
- Each pass sends at most 5,000 events, so a long backfill after a failover cannot hold the loop.
