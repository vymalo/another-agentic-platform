# aap-activator-kubernetes

The Kubernetes adapters of the four ports of the activator ([`aap-ports`](../ports/README.md), AD-058, AD-087). They serve the router of
[`aap-activator`](../activator/README.md). The `activator` command of the operator's binary ([`bin/operator`](../../bin/operator/README.md))
composes them and serves **one namespace**.

```rust,ignore
let direct = Direct::in_cluster(".svc", 8080);                       // <name>-direct.<namespace>.svc:8080
let cards = KubernetesCards::new(client.clone(), direct.clone())?;
tokio::spawn(cards.watch("agents"));                                  // keeps each agent's card
let activator = Activator::new(
    KubernetesWaker::new(client),
    KubernetesUpstream::new(direct)?,
    cards,
    settings,
);
```

| Item | What |
|---|---|
| `KubernetesWaker::new(client)` | `Waker`: asks the operator to wake an agent and follows it to `Ready` |
| `KubernetesUpstream::new(direct)` | `Upstream`: forwards one request to `<name>-direct` and streams the answer |
| `KubernetesCards::new(client, direct)`, `watch(namespace)`, `ready()`, `with_refresh(d)` | `CardSource`: the card of each agent, kept in memory |
| `Direct::in_cluster(suffix, port)`, `Direct::with_resolver(f)` | where an agent is reached: `http://<name>-direct.<namespace><suffix>:<port>` (`with_resolver` is for tests) |
| `KubernetesReleases::new(client)`, `release_map(&AgentService)` | `ReleaseSource` (R5b): the channels from `spec.release.defaultChannel`, `status.channels` and the live `status.revisions`. One `get` per request. A release the controller has not resolved is `Unavailable`, never the default |
| `is_ready(&AgentService)`, `is_revision_ready(&AgentService, revision)`, `wake_timeout(&AgentService)` | the readings of an `AgentService` that the waker and the cards share |

## What the cluster must grant

The activator needs `get`, `list`, `watch` and `patch` on `agentservices` of `agents.vymalo.com`, in the namespace it serves. It needs nothing
else: no `status`, no Secret, no Service, no Pod. The activator never writes a workload, a Service or a status. The operator scales (§21a).

## The waker

1. **Read.** `GET` the `AgentService` the `Host` names.
   * No such object is `Refused(Unknown)`. It is a `404` whose `details` name the object.
   * `spec.suspend` is `Refused(Suspended)`. A person chose it, so the agent is never woken and nothing is written.
   * Any other failure is `Unavailable`, and a later attempt may succeed. That covers `401`, `403`, `429`, `5xx`, and a `404` with no such
     details (a resource type the server does not serve).
2. **Ready** means `status.runtime.phase` is `Ready` and `status.sleep` is absent. A record with `waking` in it is a wake that has not ended. For a request to a revision (`wake_route`), the default channel's revision is judged so, and another live revision is `Ready` when `status.revisions[].readyReplicas` is above zero.
   An agent that is already `Ready` answers `Ready` at once, **with no write**.
3. **Ask.** One merge patch sets `metadata.annotations["agents.vymalo.com/wake-at"]` to the instant now, in RFC 3339. The field manager is
   `aap-activator`. The annotation is the whole request. It is level-triggered: any value that differs from the one the agent fell asleep with
   is a wake, and an awake agent ignores it. The operator does the scaling.
4. **Follow.** A watch on the object (`metadata.name=<name>`) runs until the agent is `Ready`, gone (`Unknown`) or suspended (`Suspended`).
   The watcher relists on its own when the server forgets its version. Three failures in a row end the wake as `Unavailable`, so a caller does
   not wait for the deadline.
5. **Deadline.** `TimedOut` comes at the agent's own `scaling.wakeTimeout`, counted from the call. The CRD admits `5s` to `5m`. The waker uses
   **60 s** when the value is absent or is no duration. The activator's own bound (`router.wakeTimeoutSecs`, 300 by default) is above it.

The waker is **cancel-safe**. It keeps nothing between its read, its patch and its watch, so dropping it at the activator's deadline leaves
nothing running. A patch that was already sent stays, as any wake request does. The duration is read by `aap_api::parse_scaling_duration`, which
the operator's idle loop uses on `scaling` too.

## The upstream

The address is `http://<name>-direct.<namespace><suffix>:<a2a port>`, followed by the path and query as received.

* **Once per request.** It never retries a request that may have reached the agent, because A2A methods are not idempotent.
* **No pooled connection.** An agent that slept and woke is another pod. A pooled connection to the old pod would fail the first request after
  the wake.
* **Headers go as they came,** the `Host` the caller used included. The length is the body's.
* **Few limits.** There is no proxy and no redirect, and a connection has five seconds to open. The router bounds the rest: `forward_timeout`
  for the head and `stream_idle_timeout` for the body. An A2A task may stream for hours, so nothing here cuts it.
* **The body streams.** It is read chunk by chunk as the agent produces it. A failure after the head is the stream's error item. A failure
  before it is `Unavailable`, and its message names neither the agent nor its address.

## The cards

| When | What |
|---|---|
| `watch(namespace)` is polled | The `AgentService`s of the namespace are listed and watched. One task per awake agent fetches its card |
| An agent turns `Ready` | `GET /.well-known/agent-card.json` through `<name>-direct`, at once, with a 10 s and a 1 MiB limit. The fetch repeats every 5 minutes while the agent stays awake (`with_refresh`, `cards.refreshSecs`). A failed fetch is tried again after 1 s, and the wait doubles up to a minute |
| An agent sleeps | Its fetch stops. **The card it had is still served.** When the agent is `Ready` again the card is fetched again, so an upgraded agent's card replaces the old one |
| An agent is deleted | Its card goes |
| The router brings a card (a card never seen took the wake path) | `remember` keeps it, under the same rules |

Only a `200` whose body is a JSON object of at most 1 MiB is kept. The media type is the agent's (`application/json` when it gave none). The
bytes are never read further and never rewritten.

`card` is `CardError::Unavailable` until a watch was started and every watch has read its first list. An empty cache that has not looked is
not "no card", and the router would wake the agent for it. After that, `card` reads the cache, and an API server that goes away does not take
the cards with it. A card never seen is `Ok(None)`, and the router answers it by waking the agent (AD-087). The cache lives in the process, so
a restarted activator learns each card again as its agent turns `Ready`.

## Tests

`cargo test -p aap-activator-kubernetes`. The three adapters pass the conformance suites of `aap-ports` (`waker_conformance!`,
`upstream_conformance!`, `card_source_conformance!`), each against the fakes below. Each file adds what only the adapter shows.

| File | Fake | What it adds |
|---|---|---|
| `tests/support` | A `tower` service behind a real `kube::Client`. It holds `agentservices` by namespace and name. It serves `GET`, merge `PATCH`, list and watch, with a `resourceVersion` that every write moves. A pretend operator makes an object `Ready` after a patch | |
| `tests/waker.rs` | That one | The patch (merge, annotation only, `aap-activator`, an instant that fits the 64 bytes of `wakeAtSeen`). No patch for an awake agent. A record with a `Ready` phase is not `Ready`. `Unknown` and `Suspended`, at the read and while waiting. A `404` with no details and every other failure are `Unavailable`. The deadline is the agent's own (`90s`, `5m`, `5s`, and 60 s when absent or unreadable, on a paused clock). A failing watch is `Unavailable`. Dropping the future stops everything |
| `tests/upstream.rs` | A stub agent on a local port | Headers as they came, and the `Host`. Methods and query. A chunk reaches the caller before the agent is done. A refused connection is `Unavailable` and names no address. One try only |
| `tests/cards.rs` | The fake and a stub agent | Nothing is fetched while asleep, and a fetch happens at `Ready`. The card is as published. It is refreshed while awake and not while asleep, and replaced after a wake. It goes with its agent. A failed fetch is tried again. What is not a JSON object is never kept. The source is unreadable until the first list. Cards survive an API outage. The watch stops with its future. Other namespaces are not asked |

**Not proven.** A real API server. The fake does not validate, admit or own fields. The tests check what the `PATCH` sends, not what a
server would accept. The operator's reaction to the annotation: that is `crates/controller`. HTTP/2 and TLS to the agents: the cluster's traffic
is plain HTTP, as the agents' URLs are.
