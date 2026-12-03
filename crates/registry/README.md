# aap-registry

The **`agent-registry/v1` registry** of the v0 operator
([§59a, "Registry in v0"](../../docs/architecture/README.md), AD-021,
[the contract](../../docs/extensions/agent-registry-v1.md)): a builder of the linkset document from an
[`aap_ports::AgentDirectory`](../ports/README.md), and an axum router that serves it behind one static bearer. The
operator binary mounts it on port 8080; `another-agentic-system`'s `orch-registry-platform` is its first reader.

```rust
let token = aap_registry::Token::from_file(Path::new("/etc/registry/token"))?;      // no token, no registry
let registry = Arc::new(
    aap_registry::Registry::new(operator.directory(), token)
        .with_anchor("http://operator.ns.svc:8080/registry/v1/agents")             // optional
        .with_full_flag(full.clone()),                                              // shared with the controller
);
let router = registry.router();                                                     // GET and HEAD of /registry/v1/agents
```

The crate depends on `aap-ports` and not on the controller or a provider (AD-020). **No Kubernetes type** appears: the
directory is whatever implements the trait, and in the operator that is the controller's reflector.

| Item | What |
|---|---|
| `document::build(entries, anchor)` | pure: entries in, a `Built { body, etag, listed, skipped, audience_withheld }` out, or `Overflow`. `Built` is `#[non_exhaustive]`: it is read, never built, outside the crate (D3 added `audience_withheld`, which broke a `Built { .. }` literal, and nothing in this repository made one) |
| `Registry::new(directory, token)`, `with_anchor`, `with_full_flag` | the server's state |
| `Registry::router()` | `GET` (and so `HEAD`) of `PATH` = `/registry/v1/agents`; another path is `404`, another method `405` |
| `Registry::document()` | read the directory and build, setting the full flag: a request is this plus headers |
| `Token::new`, `Token::from_file`, `Token::matches` | the bearer: held as a SHA-256, compared in constant time with `subtle`; `Debug` prints `<redacted>` |
| `MAX_AGE_SECS` | 30 |

## One request

```mermaid
sequenceDiagram
    participant R as Reader (orch-registry-platform)
    participant G as Router
    participant D as AgentDirectory (the reflector)
    participant B as document::build

    R->>G: GET /registry/v1/agents, Authorization Bearer, If-None-Match
    alt no token, wrong scheme, two credentials, wrong token
        G-->>R: 401, WWW-Authenticate Bearer, no body
    else the token matches (constant time)
        G->>D: list()
        alt not synced or unreadable
            G-->>R: 503, no body (never an empty list that looks true)
        else entries
            G->>B: build(entries, anchor)
            alt more than 500 items or 1 MiB
                G->>G: raise the full flag
                G-->>R: 503, no body
            else fits
                G->>G: clear the full flag
                alt If-None-Match holds the ETag, or *
                    G-->>R: 304, ETag, Cache-Control, Vary
                else
                    G-->>R: 200 linkset+json, ETag, Cache-Control private max-age=30, Vary Authorization
                end
            end
        end
    end
```

```mermaid
stateDiagram-v2
    [*] --> NotServed: no token file, or it is missing or empty
    [*] --> Starting: a token
    Starting --> Serving: the directory has synced and the document fits
    Starting --> Unavailable: the directory has not synced
    Unavailable --> Serving: it syncs
    Serving --> Unavailable: the directory cannot be read
    Serving --> Full: more than 500 items or 1 MiB
    Full --> Serving: the fleet fits again
    Full --> Unavailable: the directory cannot be read
    NotServed --> [*]: nothing listens, every service is Listed False RegistryDisabled
```

* **`Serving`** answers `200` and `304`. **`Unavailable`** and **`Full`** answer `503` with no body, which a reader takes
  for "the registry is unavailable" and then lists no platform agents (the contract: fail closed, never stale).
* **`Full`** also sets the flag the controller reads, so every service that would have been listed says `Listed: False`,
  reason `RegistryFull` at its next pass (**at most one resync later**: 5 minutes for a settled service). The operator also
  builds the document every 15 seconds when nobody asks, so the flag follows the directory and not the last request.

## The document

`document::build` lists a service when the directory's own rule holds (`DirectoryEntry::listed`: A2A enabled, not
`Blocked`, with a card URL), **in scope-then-name order**, which is the display order and the same between reads. Then:

| Rule of the contract | What the builder does |
|---|---|
| `href`: absolute `http(s)` URL | the card URL of the service (`status.endpoints.agentCard`), normalised by `url`; a URL that is relative, of another scheme or with credentials is **not listed** (a reader would skip it), and the entry is in `Built::skipped` |
| `service`: `["<id>"]`, `^[a-z0-9][a-z0-9-]{0,62}$` | the `AgentService` name; one that is not a valid id is not listed |
| rule 3: never the same `service` twice | **neither entry of a shared id is listed**: a name two namespaces use is in `Built::skipped` for both, with the reason `the same id is used in another namespace, so neither is listed` (K6b). Which one a reader would keep is otherwise the directory's order, which is not a decision this builder makes for it. The count is over the entries the directory lists, before the card URL is parsed: a namesake whose card URL is malformed still keeps the healthy one out, so the answer does not depend on which half happens to be publishable |
| `title` (optional) | `spec.registry.title`, trimmed, at most 200 characters; absent when there is none, and a reader defaults it to the id |
| `tags` (optional, at most 16, 64 characters each) | `spec.registry.tags`: the empty and the over-long are dropped, repeats are dropped, the first 16 kept; absent when none is left |
| `audience` (optional, [the contract's Audience](../../docs/extensions/agent-registry-v1/audience.md#audience); slice D3, AD-028) | `spec.access.audience` **as a set**: each value once, in byte order (a capital before a small letter), so the same values in another order are the same bytes and the same `ETag`. **Absent** when the service has none *and when it has an empty list* (a consumer reads the two alike: administrators only, so the document says neither); `["*"]` is published as it is. **Withheld, and logged**, when the list breaks the contract's shape (a value that is not 1 to 64 bytes in `0x21` to `0x7E`, more than 32 distinct values, `*` beside another distinct value: `["*", "*"]` is the set `["*"]` and is published as it): a consumer reads a malformed audience as none, so the builder says none, and the item stays listed (`Built::audience_withheld`; the CRD refuses all of these, so this guards a directory that is not the controller's) |
| `type` | `application/json` |
| the context object | `profile: [{href: "https://agents.vymalo.com/registry/v1"}]`; `anchor` when configured; `item` absent when the list is empty |
| rule 6 / limits: 500 items and 1 MiB, **never truncated** | past either, `Overflow` and a `503` |

No releases, channels, descriptions or configuration are in the document: the contract has no such member (the system's
reader ignores what it does not know, and rule 4 says "nothing else").

**Why a sorted set and not the stored order.** An audience is read as "does one of the person's roles appear in it?",
so its order means nothing, and a dashboard that saves the same values in another order, or `kubectl apply` of the same
object written by hand, must not look like a change to every reader (a new `ETag` is a refetch, and the `ETag` of a
document nobody changed is what makes `304` work). Tags keep their order because their order is a display order.
Sorting lives in the builder and not in the controller's mapping, because the builder is what writes the bytes and the
directory is a port that any implementation may back: `DirectoryEntry::audience` is what the service states, repeats
and order included.

**Size.** The audience counts against the contract's limits like any member, because the limit is measured on the
document: 500 items of 32 values of 64 characters are 1,132,365 bytes, over 1 MiB, and the registry then refuses the
whole document (`503`, `RegistryFull`) as for any other overflow; it never cuts a value. With 29 values of 64 characters
on each of 500 services the body is 1,031,865 bytes, and with 30 it is over (measured on the test's fleet, services
named `a0` to `a499` with no other member). A realistic fleet is far from it: one use permission per agent is a few dozen
bytes.

The body is compact JSON with members in key order, so the same entries give the same bytes. The **`ETag` is strong**: the
first 128 bits of the SHA-256 of the body, quoted. A change of the `anchor` is a change of the document.

## Serving

| Header | Value |
|---|---|
| `Content-Type` | `application/linkset+json; profile="https://www.rfc-editor.org/info/rfc9727"` |
| `Cache-Control` | `private, max-age=30` (the contract asks for 60 or less) |
| `Vary` | `Authorization` |
| `ETag` | the strong validator. `If-None-Match` with it, with `W/` before it, in a list, or `*` is `304` (the weak comparison RFC 9110 gives that header) |
| `WWW-Authenticate` | `Bearer`, on `401` only |

* **One static bearer.** `Authorization: Bearer <token>`, the scheme case-insensitive, **compared in constant time**: the
  token is held as its SHA-256 and the digests are compared with `subtle`, so neither the token's length nor how much of a
  guess is right shows in the time. Two `Authorization` headers are no credential. A `401` has **no body**, and an
  unauthenticated caller learns nothing, not even a `304`. The token is never in a body, a header, a log line or `Debug`.
* **No token, no registry.** The binary reads the token file the operator's configuration names (`registry.token`, was `REGISTRY_TOKEN_FILE`) once at start (a mounted Secret; the trailing newline is
  not part of it). Unset, missing, unreadable or empty, it serves nothing on the port and logs why. Rotating the Secret is
  a restart (the operator is one replica with `Recreate`, §59a).
* **`HEAD`** has the headers and no body. The `Accept` header is not read: there is one media type.
* **No rate limit and plain HTTP**, behind a NetworkPolicy and a ClusterIP (§59a): the contract wants both outside a
  trusted cluster network.

## Kept in the context repository

These sections of this page moved on 2026-12-03 to the private context repository, with the long form of the
architecture:

- Deviations from the contract and from §59a
- The consumer's reader
- Tests
