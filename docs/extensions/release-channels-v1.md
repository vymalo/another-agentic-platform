# A2A extension: release channels (v1)

- **URI:** `https://agents.vymalo.com/a2a/extensions/release-channels/v1`
- **Status:** draft (2026-09-28); acceptance is the owner's. Contract of 2026-09-28; built in the activator, R5a to the echo
- **Build status:** built in the activator (`crates/activator`). It routes (rules 1 and 2), echoes (rule 3), serves the card params and applies rule 4. One gap: a revision's `createdAt` is not given
- **Implemented by:** the activator, `crates/activator` (2026-12-14). It is the permanent front of a service with release channels. Every request and every card read meets it. The consumer, another-agentic-system, reads the extension. An adam agent may declare it too, and the activator then replaces the entry's `params`. (*Verified 2026-11-26*, before R5a: no platform code served it.)
- **Consumed by:** any A2A client that wants to select a release — first consumer: another-agentic-system (release dropdown)

## Purpose

Let an A2A client discover an agent's release channels and revisions
([architecture §10](../architecture/README.md)) and invoke a specific one, **using
only the A2A agent card and message metadata** — no platform-specific API, no
Kubernetes access, no client-side state.

Clients that do not know this extension ignore it and get the service's
default channel.

## Discovery: the agent card

The control plane serves `/.well-known/agent-card.json` (discovery never wakes
runtime compute — [architecture §13](../architecture/README.md)) and declares the extension in
`capabilities.extensions`:

```json
{
  "name": "coder",
  "capabilities": {
    "extensions": [
      {
        "uri": "https://agents.vymalo.com/a2a/extensions/release-channels/v1",
        "description": "Select a release channel or an exact revision of this agent.",
        "required": false,
        "params": {
          "service": "coder",
          "defaultChannel": "production",
          "channels": {
            "production": "coder-r47",
            "staging": "coder-r51",
            "latest": "coder-r53"
          },
          "revisions": [
            { "name": "coder-r53", "createdAt": "2026-09-28T09:10:00Z" },
            { "name": "coder-r51", "createdAt": "2026-09-26T14:02:00Z" },
            { "name": "coder-r47", "createdAt": "2026-09-20T08:45:00Z" }
          ]
        }
      }
    ]
  }
}
```

The activator adds the entry to the card it answers. If the agent declared the entry, the activator replaces its `params` and
keeps its `description` and `required`. A service with no release channels gets its card
unchanged. If the channels cannot be read, the card read is `503` with `Retry-After`, never a card that hides them.

- `channels` maps channel name → revision name. Always contains `defaultChannel`.
- `revisions` lists invocable revisions, newest first, bounded by the
  retention policy ([architecture §66](../architecture/README.md)). Each channel's target is always listed. `createdAt` is **optional**. The control plane does not record a creation time, so the activator gives `{ "name": … }` only, still newest first.

## Invocation: selecting a release

The client activates the extension on the request and names the release in
the message metadata, keyed by the extension URI:

```http
POST /a2a
A2A-Extensions: https://agents.vymalo.com/a2a/extensions/release-channels/v1
```

```json
{
  "message": {
    "role": "user",
    "parts": [{ "kind": "text", "text": "Implement issue #428." }],
    "metadata": {
      "https://agents.vymalo.com/a2a/extensions/release-channels/v1": {
        "release": "staging"
      }
    }
  }
}
```

`release` is a **channel name** (`staging`) or an **exact revision name**
(`coder-r47`).

## Resolution

```mermaid
stateDiagram-v2
  [*] --> Resolve: message received
  Resolve --> DefaultChannel: extension not activated, or no release given
  Resolve --> Channel: release matches a channel name
  Resolve --> ExactRevision: release matches a listed revision
  Resolve --> Rejected: release matches neither
  DefaultChannel --> Invoke
  Channel --> Invoke: channel → revision, resolved once at acceptance
  ExactRevision --> Invoke
  Rejected --> [*]: task fails with an error — never falls back to the default
  Invoke --> [*]: task metadata records the resolved revision
```

Rules:

1. **Resolved once.** A channel is resolved to a revision when the task is
   accepted. Promoting the channel mid-task does not change the running task.
2. **Fail closed.** An unknown `release` fails the task with an error naming the
   value. It is never silently replaced by the default channel.
3. **Echo the result.** The task's metadata (same URI key) carries
   `{ "requested": "staging", "revision": "coder-r51" }`, so the client can
   record which revision actually ran without keeping any platform state.
   The activator adds it when the request activated the extension and starts a task. The
   methods are `message/send`, `message/stream`, `SendMessage` and `SendStreamingMessage`, and `message:send` and
   `message:stream` of the HTTP binding.
   It goes into the `metadata` of the task, message or update the answer carries. That holds for a JSON answer and for every
   event of a server-sent stream. Other keys of the agent stay. The entry under this URI is the activator's.
   A request that named no release gets `{ "revision": … }`, with no `requested` key and no `null`.
   The activator leaves an error answer, a `metadata` that is not an object, and a body that is not JSON as they are.
4. **Authorization applies per revision.** Selecting a revision is subject to
   the same policy as invoking the service ([architecture §52, §68](../architecture/README.md)); a policy may
   restrict non-default channels to some callers. **Built so:** the activator
   authenticates no one. It forwards `Authorization` and every other header unchanged to the chosen revision's workload, and that
   workload checks the token as the service does. A policy that restricts non-default channels to some callers needs the
   caller's identity at the front and is not built.

## Client flow

```mermaid
sequenceDiagram
  actor U as User
  participant S as Client (e.g. another-agentic-system)
  participant C as Agent card (control plane)
  participant P as AgentService (A2A)
  U->>S: choose target agent
  S->>C: GET /.well-known/agent-card.json
  C-->>S: card with release-channels params
  S-->>U: dropdown — production (coder-r47) · staging (coder-r51) · coder-r53
  U->>S: start job on staging
  S->>P: message/send + A2A-Extensions header + metadata {release: staging}
  P-->>S: task accepted, metadata {requested: staging, revision: coder-r51}
  P-->>S: status updates…
```

## Caching

Clients should re-read the card when presenting a choice and honour HTTP
cache headers; they must not keep their own copy of the channel map.

## Versioning

Breaking changes get a new URI (`…/release-channels/v2`). A service may
declare both during a transition.
