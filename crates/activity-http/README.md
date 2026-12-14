# aap-activity-http

The HTTP [`ActivitySource`](../ports/src/activity.rs) (AD-058, slice P2c): it asks an agent service's `GET /internal/activity` what
work it holds, so the idle controller (P2b) can tell when the service may sleep.

The wire is [`activity/v1`](../../docs/extensions/activity-v1.md) (AD-075). The client answers only `200`, as the contract
says (ANR-1509 closed the `2xx` gap). The contract lists the client's other differences.

A service that declares `spec.scaling.activityProbe` is asked at **that** probe (`poll_at`, ANR-1509): the agent's own Service address, the probe's port and path, under its `timeoutSeconds`, with the operator's bearer. The host is the Service's, so `probe_url` is the only place the address is made.

## What it does

`HttpActivity::in_cluster(port, timeout, token)` asks `http://<name>.<namespace>.svc:<port>/internal/activity` of the
`RuntimeId`, with `Authorization: Bearer <token>`, and reads `{"busy": <n>, "nextDueAt": "<RFC 3339>"}` into an `Activity`
(`nextDueAt` becomes whole seconds since the Unix epoch, the fraction dropped; absent or `null` is none).
`HttpActivity::with_resolver` takes the URL from a function instead, for tests.

**An error is never idleness.** Every one of these is an `ActivityError`, which the caller counts as busy:

| Case | Error |
|---|---|
| connection refused or DNS failure | `Unavailable`, cause `Connect` |
| timeout (including packets a NetworkPolicy drops, which end as a timeout: the client limits the whole request) | `Unavailable`, cause `Timeout` |
| a 5xx | `Unavailable`, cause `ServerError` |
| any other non-2xx (including a redirect, which is not followed) | `Unavailable`, cause `Other` |
| a body that fails mid-read | `Unavailable`, cause `Other` (`Timeout` if the request's time ran out) |
| `401` or `403` (the agent refused the question) | `Refused { status }` |
| a body longer than 4096 bytes, not JSON, no whole-number `busy`, a `nextDueAt` that is not an RFC 3339 string | `Invalid` |

The cause is the closed `UnavailableCause`; the operator's `warn` for a failed poll logs it as `timeout`, `connect`,
`status 5xx` or `other`.

No proxy is used and no redirect is followed. The `Token` has no `Display` and prints nothing of itself in `Debug`; no error
message holds the URL, the token or the body.

## The revision adapter (AD-059, R4b)

`HttpRevisionActivity::new(&activity)` implements `RevisionActivity` for the drain controller. It is built **from** an
`HttpActivity`. It shares that client (no proxy, no redirect), its timeout and its token source. The token is the
**activity** token, never the A2A token. For `HttpActivity::in_cluster` it asks the Service the platform already makes for a revision
workload, named `<service>-r<n>` (the `RuntimeId` of the revision):
`http://<service>-r<n>.<namespace>.svc:<activity port>/internal/activity/revision`.

The answer is the agent's `revision-activity/v1`: `{"extension", "replayEpoch", "minReplayEpoch", "openRuns"}`. The
`extension` must equal `https://agents.vymalo.com/a2a/extensions/revision-activity/v1`. The adapter reads only `extension`
and `openRuns`. The route exists in adam-rs from PR #962.
That is *verified* (2026-12-13, the merged PR description). Its behaviour on a running agent is *unverified*: none was run here.

| Answer | Result |
|---|---|
| `200`, right `extension`, `openRuns: 0` | `Drain::Drained`, the only answer that retires a revision |
| `200`, right `extension`, `openRuns: n` with `n > 0` | `Drain::Open { runs: n }` |
| `200`, right `extension`, no `openRuns` (the agent cannot count) | `Drain::NoAnswer` |
| `401`, `403` | `RevisionActivityError::Unavailable` |
| `503`, any other status (also a `2xx` that is not `200`, a redirect) | `RevisionActivityError::Unavailable` |
| timeout, refused connection, a body that fails mid-read | `RevisionActivityError::Unavailable` |
| wrong or missing `extension` (the old route's answer included) | `RevisionActivityError::Invalid` |
| not JSON, longer than 4096 bytes, `openRuns` that is `null`, a string, negative or a fraction | `RevisionActivityError::Invalid` |

The controller keeps the revision on every row but the first.

```mermaid
sequenceDiagram
    participant C as drain controller
    participant H as HttpRevisionActivity
    participant S as Service of revision r2
    participant A as agent of revision r2
    C->>H: drain_of(agents/coder-r2)
    H->>S: GET /internal/activity/revision, Bearer activity token
    S->>A: the same request
    A-->>H: 200 {extension, replayEpoch, minReplayEpoch, openRuns}
    H-->>C: Drained, Open, NoAnswer, or an error
    Note over C: only Drained deletes the workload
```

```mermaid
stateDiagram-v2
    [*] --> Asked
    Asked --> Error: not 200, timeout, refusal
    Asked --> Read: 200
    Read --> Error: wrong extension, bad body, openRuns not a whole number
    Read --> NoAnswer: openRuns absent
    Read --> Open: openRuns above 0
    Read --> Drained: openRuns is 0
    Error --> [*]: revision kept
    NoAnswer --> [*]: revision kept
    Open --> [*]: revision kept
    Drained --> [*]: workload deleted
```

An error message holds neither the URL nor the token. Only an agent with an activity listener answers. Every service on the adam harness gets one while the deployment names one
(`plan::activity`), whether or not it sets `scaling.idleTimeout`. A revision of an `a2a` image has none. It refuses the
connection and is kept, so it never drains. `drain.enabled` wires the adapter, not `activity.enabled`.

## Tests

`cargo test -p aap-activity-http` runs the shared `activity_source_conformance!` suite against a stub agent on a local port.
Then it runs the wire's own cases. They check that the bearer is sent. They check each refusal and malformed answer, the size limit, a closed port and a silent agent.
`tests/revision.rs` runs `revision_activity_conformance!` against a stub of the revision route, then one case per row of the table above.
