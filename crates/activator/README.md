# aap-activator

The activator of [AD-058](../../docs/architecture/09-architecture-decisions.md) (slice P3b of
[§21a](../../docs/architecture/README.md)): the small front that stays up while an agent
sleeps. A library: an axum `Router` generic over three ports of [`aap-ports`](../ports/README.md). The Kubernetes adapters are
[`aap-activator-kubernetes`](../activator-kubernetes/README.md), and the binary is the `activator` command of the operator's
(`bin/operator`, AD-087: same image, same release). **Nothing here touches a cluster.**

```rust,ignore
let activator = Activator::new(waker, upstream, cards, Settings::default());
let router = activator.router();            // serve it; every path is the activator's
let metrics = activator.metrics();          // `render()` is Prometheus text
```

## What a request meets

| Request | Answer |
|---|---|
| No usable `Host` (see *Choices*) | `400` |
| `GET` or `HEAD` of a card path (`Settings::card_paths`: `/.well-known/agent-card.json` and `agent.json`), the card **seen** | The `CardSource`'s bytes and content type, **with no wake** |
| The same, the card **never seen** (`Ok(None)`). This amends AD-058 (3), by AD-087 | The **wake path**, as for any other request: wake, forward. A `200` answer of at most `max_card_bytes` (1 MiB) is kept (`CardSource::remember`) and returned, so the next request needs no wake. Any other answer is the agent's, as it is, and nothing is kept. A `HEAD` is forwarded as a `HEAD` and keeps nothing |
| The same, and the agent cannot be woken | The wake's own answer: `404` unknown, `409` suspended, `503` timed out. A card over the cap is `502` |
| The card source cannot be read | `503` + `Retry-After` |
| `Host` names a namespace other than `Settings::namespace`, when it is set (the `activator` command always sets it) | `400`, before any wake or API call |
| `Content-Length` over `max_body_bytes` (1 MiB), or a chunked body that grows past it | `413`, before any wake (the declared case before anything is read) |
| Body not read within `body_read_timeout` (30 s) | `408` |
| More than `max_in_flight` (256) requests held or forwarded | `503` + `Retry-After`, no wake started |
| Anything else | buffered, then **one wake per agent** (concurrent requests share the single `Waker::wake` call), then forwarded **once** |
| Wake ends `TimedOut`, or `wake_timeout` (5 m) passes | `503` + `Retry-After: retry_after_secs` (10) |
| `Waker` cannot be reached | `503` + `Retry-After` |
| `Waker` refuses: unknown agent / suspended agent / a reason added later | `404` / `409` / `409 agent_refused`, no `Retry-After`: retrying will not help |
| `Content-Length` that is not digits only, or fields and list elements that differ (RFC 9110 §8.6) | `400`; leading zeros are read as the number |
| Agent unreachable after the wake, or an invalid status in its answer | `502`; the request is never forwarded twice |
| Agent does not start answering within `forward_timeout` (120 s) | `504`. **The agent may still have received the request and be processing it**; a `POST` is not idempotent, so a client that retries can run it twice |

Error bodies are `{"error":"<fixed word>"}`; no agent name, path or header is echoed or logged. Hop-by-hop headers
(RFC 9110 §7.6.1, and the ones `Connection` names, matched without regard to case) are dropped in both directions; every other header and the body reach the
`Upstream` unchanged. A header whose value is not UTF-8 is `400`.

## Read this before deploying

**There is no authentication here.** AD-058 gives the activator none; the agent checks the caller's token itself. The activator
is therefore **safe only behind a NetworkPolicy that admits only the callers that may reach the agents**. That is a requirement
on the chart of ANR-1068, not something this crate enforces; `max_in_flight` bounds what a forged `Host` can start, it does not
prevent it.

**Every default is provisional and set by the deployment**: the caps, the timeouts, `Retry-After`, the card paths. The `activator` command reads them from its file (the `router` section of `activator.config.example.yaml`).

**The answer streams; the request is buffered** (ANR-1069). An SSE answer or A2A `message:stream` reaches the client chunk by chunk, as the
`Upstream` yields it. There is no `Content-Length` (the server chooses chunked encoding) and nothing is held whole. The request stays
buffered because a wake may have to replay it, and the routing step reads its metadata (R5a). `forward_timeout` covers the wait for the
answer's head (`504`). `stream_idle_timeout` (120 s, provisional) ends a stream that stops producing chunks. An error item in the agent's
stream ends it too.

The head has gone by then, so no status can say so, and the truncation shows on the wire only. On idle the client gets a chunked
body **with no terminating chunk**. When the agent errors right after its first chunk the client may get an **empty reply** (the
connection closed before hyper flushed the buffered head). Both are detectable over HTTP/1.1 chunked. **A close-delimited HTTP/1.0
client cannot detect either.** Each stream is counted once, by how it ended, in
`aap_activator_stream_ends_total{end="complete"|"idle"|"failed"|"max_duration"|"abandoned"}` (`abandoned`: the client went away mid-stream).
The request is counted once, as `forwarded`.

`max_stream_duration` (`None` by default, provisional) bounds a stream's **total** time from the head. It is fixed once and chunks do not reset it.
Reaching it ends the stream like an idle one (`end="max_duration"`) and frees the permit. It is off by default because a long A2A task
can stream for hours. **Without it, a chunk every few seconds holds a permit and a connection for ever. On a shared front a few such
streams can shed everyone else. A shared front should set it, and ANR-1068's chart should give it a deployment value.** The
`max_in_flight` permit is held until the stream ends or the client goes away.

## Choices, and why

* **The deadline is an upper bound, and the agent's own value decides.** `wake_timeout` defaults to 5 m, the CRD's maximum for
  `scaling.wakeTimeout` (`crates/api/src/service.rs`), so the router never cuts an agent short; an adapter that knows the agent's
  value answers `TimedOut` at it. A request that joins a wake already running shares the first request's deadline. When the
  deadline fires the wake future is dropped, so `Waker::wake` must be cancel-safe. *Provisional.*
* **A wake is not cancelled when its waiters leave.** Asking the operator to wake is idempotent; cancelling would only make the
  next request ask again. The flight entry is removed when the task ends, by a panic too.
* **The agent comes from the `Host` header, provisional pending ANR-Q135.** Both labels must be DNS-1123 labels. The host is lower-cased (and so is `host_suffix`) and one trailing dot is dropped before the match, so `CODER.team-a.` is `coder.team-a`; everything else that is refused stays refused. Without
  `host_suffix` only `<name>.<namespace>` is accepted (a port is ignored); with `host_suffix` (for example `.svc.cluster.local`)
  the host must be `<name>.<namespace>` followed by exactly that suffix, so another suffix is `400`.
* **The routing step (R5a, AD-059)** is `Activator::route`. It runs after the body is read and before any wake.
  Without a `ReleaseSource` (`Activator::new`) every request is `Route::Default`. So is a service that has no `spec.release`: `<service>-direct` is its one workload. **A released service never gets `Route::Default`.** It has no workload of its own. A request that names no channel goes to `Route::Revision` of the default channel's revision.
  With one (`Activator::with_releases`), a service that has release channels goes to `Route::Revision(<service>-r<n>)`.
  The revision is the one a channel or an exact revision names in `message.metadata[<release-channels URI>].release`.
  The release is read only when `A2A-Extensions` lists the URI, bare or inside JSON-RPC `params`.
  A request that names none gets the default channel's revision.
  An unknown release is `400 unknown_release` naming it, with no wake, and it is never the default.
  A `release` that is not a string is `400 bad_release`.
  A source that cannot be read is `503 releases_unavailable` with `Retry-After`.
  Each refusal has its own `outcome` label value (R5b): `unknown_release`, `bad_release`, `releases_unavailable`.
* **The `activator` command reads the channels from the cluster (R5b)** through `KubernetesReleases`, which reads `status.channels` of the `AgentService`.
* **The echo and the card params (rules 3 and 4, ANR-965).** The request must activate the extension and start a task
  (`message/send`, `message/stream`, `SendMessage`, `SendStreamingMessage`, `message:send`, `message:stream`). Then a `2xx` answer of a
  released service gets `{requested, revision}` in the `metadata` of its task, message or update, under the extension's URI.
  `requested` is left out when the caller named no release. A JSON answer is read whole, up to `max_echo_bytes` (1 MiB). Over it
  the answer is `502 upstream_invalid_answer`. A server-sent stream is rewritten event by event, and an event over the cap ends the stream. An error answer, other
  content types and a service with no channels pass as they are. The card, from the source with no wake, gets the extension's
  `params` (`service`, `defaultChannel`, `channels`, `revisions` as `{name}`); the kept card stays the agent's own. If the channels cannot be read the card is
  `503 releases_unavailable`. Rule 4: nothing here authenticates; `Authorization` reaches the chosen revision unchanged.
  `createdAt` of a revision is not given: `status.revisions` does not record it.
  **The activator is the permanent front.** The controller points the service's name at the activator, asleep or awake. This holds for a service with release channels or a sleep policy (AD-059). Every request meets the activator, and an awake agent is `Ready` at once.
  **A wake is per revision.** One wake is in flight for each agent and route, and `Waker::wake_route` is told the route. A request for `staging` does not wait for the default revision, and the reverse.

## Tests

`cargo test -p aap-activator`: `tests/router.rs` drives the router over `MemoryWaker`, `MemoryUpstream` and `MemoryCards`. The
decisive tests are `a_request_while_asleep_is_forwarded_once_after_the_wake`, `a_second_concurrent_request_shares_the_one_wake`,
`a_wake_that_never_completes_is_503_with_retry_after`, `the_card_is_answered_with_no_wake` and, for AD-087,
`a_card_never_seen_takes_the_wake_path_and_the_answer_is_kept`. `aap-ports`'s `tests/activator.rs` holds the broken fakes each suite must fail. The slow body and the chunked body run over a
real local socket. Not proven: a real operator, a real agent, a streamed answer over a real hyper connection (the tests read the response body stream directly), HTTP/2.
