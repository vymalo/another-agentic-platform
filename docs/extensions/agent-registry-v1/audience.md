# Agent registry (v1): Audience

This page is part of [Agent registry (v1)](../agent-registry-v1.md).

## Audience

The optional `audience` attribute says **who may use the agent**, to a client that offers listed
agents to people. The platform keeps it on the `AgentService` (`spec.access.audience`, [architecture
§60a](../../architecture/README.md), AD-028), set and
changed in the control plane; it appears **only** as this attribute of an item, and reaches no
agent: it is not in any pod's environment or configuration.

```json
{ "href": "http://coder-me.another-agentic-system.svc:8080/.well-known/agent-card.json",
  "type": "application/json", "title": "Coder (me)", "service": ["coder-me"],
  "tags": ["coding", "git"], "audience": ["agent.use:coder-me"] }
```

**Shape.** An array of strings, read as a **set**: a repeat is the same value and counts once. At
most 32 distinct values, each of 1 to 64 bytes, every byte in `0x21` to `0x7E` (`!` to `~`: no
space, control or non-ASCII character). Values are compared **byte for byte**, case-sensitive, with
no trimming, case folding or Unicode normalisation. The value `"*"` admits everybody and is only
allowed alone: `"*"` beside another **distinct** value is malformed, and a repeat of `"*"` is a
repeat (`["*","*"]` is `["*"]`).

A regular expression for a value must be anchored to the whole string (`\A[!-~]{1,64}\z`, and
Python spells the end `\Z`): in PCRE, Perl, Python and Java a plain `$` also matches before a final
newline, so `^[!-~]{1,64}$` accepts `"a\n"` (*verified 2026-10-15* by running Python 3, Perl, PHP's
PCRE and Java's `Pattern` on `"a\n"`: `$` matched in all four, `\A…\z` or `\Z` in none).

By convention a value is the agent's **use permission**, `agent.use:<agent-name>`, a role the
deployment's identity provider grants to people (for example through composite roles), so who may
use an agent is decided there and not in the platform. The contract fixes no other meaning: a value
is a string that a person's roles claim may hold. The prefix `agent.use:` is 10 bytes, so a name
used with the convention is **at most 54 characters**, and a service id may be 63: a service with a
longer name cannot have its own use permission as a value. The platform's dashboard makes names of
at most 40 characters, so conventional values of at most 50
([architecture §60a](../../architecture/README.md)).

**The three cases a server publishes.**

| The service has | The item |
|---|---|
| no audience, or an empty one | no `audience` attribute (the two are the same: administrators only) |
| `["*"]` | `"audience": ["*"]` |
| values | `"audience"` with the values **as a set**: each once, in byte order |

A server publishes an audience as a set because its order means nothing to a consumer, and a
document that only reorders the values should not change its `ETag`. A server never publishes an
audience that breaks the shape above: a client would read it as none, so the server leaves it out.
A client reads the array as a set, and does not depend on the order or on there being no repeats.

**The consumer's rule.** A client that offers listed agents to people reads an item's `audience`
and the person's roles as follows, and **fails closed** wherever the text is silent.

1. **The audience.** It is *none* when the member is absent, is `[]`, or is *malformed*. Otherwise
   it is the set of its values. *Malformed* is exactly this: not an array; an element that is not a
   string; a string outside the grammar of the *Shape* above; more than 32 distinct values; or
   `"*"` together with another distinct value.
2. **The person's roles.** They are the strings of the person's roles claim (the claim is the
   client's configuration, not this contract's). A claim that is missing, is not an array, or has
   an element that is not a string means the person has **no roles** there (the whole claim, not
   only that element), and only `"*"` admits them.
3. **The rule.** The client shows the item to the person, and lets them invoke it, **only when its
   audience holds `"*"` or a value equal, byte for byte, to one of the person's roles.** An item
   whose audience is *none* is **for the client's administrators only** (who they are is the
   client's configuration too).
4. **Administrators.** The rule has no other exception for them: an administrator is shown an
   item with an audience that is not *none* only when their own roles hold `"*"` or one of its
   values. "Administrators only" is what an item with *none* is, and nothing more. A deployment
   that wants its administrators to use every agent gives them each agent's use permission in the
   identity provider (a composite role), and the client's code need not know.

**Fail closed**: an agent just made, with no audience yet, is seen by the administrators, who can
try it, and by nobody else. A client that offers nothing to people (a script) may ignore the
attribute.

**Listing is still not a grant** ([Serving](#serving)). `audience` tells a client whom to offer an
agent to; the agent itself checks only the bearer it is called with. For people, the client is the
enforcement point, as it is for any role it already checks. [Rule 1](../agent-registry-v1.md#rules) is a different filter:
it is about the caller of the registry, and `audience` is about the people behind that caller.

## Serving

- **Path.** `GET /registry/v1/agents` on the platform API host is recommended. Clients take the
  full URL from their configuration and do not derive it, so a deployment may serve the
  document anywhere (RFC 9727 leaves the location to the publisher).
- **Served by the control plane.** Reading the registry never wakes runtime compute
  ([architecture §13](../../architecture/README.md)); it is metadata, like the agent card.
- **Authorization.** The registry takes the platform API's standard bearer token
  ([architecture §51](../../architecture/README.md), [§52](../../architecture/README.md)):
  `Authorization: Bearer <token>`. `401` when the token is missing or invalid, `403` when it is
  valid but may not read the registry. A caller who may read it but may invoke nothing gets
  `200` and an empty list. The list is filtered per caller (rule 1), so the response carries
  `Vary: Authorization` and `Cache-Control: private`.
- **Listing is not a grant.** The registry hands out no credentials. Each agent card and A2A
  endpoint applies its own service's authorization
  ([architecture §44](../../architecture/README.md), [§68](../../architecture/README.md)).
  An `audience` ([Audience](#audience)) is no grant either: it is what a client reads to decide
  whom to offer an agent to.
- **Transport.** HTTPS outside a trusted cluster network, and the endpoint is rate-limited like
  other control-plane endpoints (RFC 9727 §8 recommends both for an API catalog; *verified
  2026-10-01*).

## Caching

Servers send `Cache-Control: private, max-age=<seconds>` with **`max-age` of 60 or less**
recommended, and an `ETag` (they MAY add `Last-Modified`), and answer `If-None-Match` with `304
Not Modified` when nothing changed. The `ETag` is opaque.

Clients honour these headers, and in addition:

1. **Freshness.** A copy is fresh for `max-age` minus `Age` (RFC 9111). A client MAY cap the
   lifetime lower. With no `max-age`, or with `no-cache` or `no-store`, a client revalidates on
   every read.
2. **Revalidate.** When a copy is stale, send `If-None-Match` (and `If-Modified-Since` when only
   `Last-Modified` was given). A `304` renews freshness; a `200` replaces the copy.
3. **Single flight.** Concurrent readers share one fetch.
4. **Never persist.** The copy lives in the client process's memory, never in a database or a
   file, and is never part of a client's own durable state.
5. **Fail closed, never stale.** If a fetch fails (connection error, timeout, a status other
   than `200` or `304`, an unreadable document) the answer is **"the registry is unavailable,
   so no platform agents"**. A client does not fall back to the stale copy and ignores
   `stale-while-revalidate` and `stale-if-error` (RFC 5861). An agent that was removed
   must not stay selectable just because the registry is down. A client keeps this
   distinct from an empty list, so it can tell the user the registry could not be reached.
6. **Credentials errors are failures.** `401` and `403` make the source unavailable; the client
   reports that the registry refused its credentials, without printing the token.

Cache headers and validators: *verified 2026-10-01*, RFC 9111 §5.1 (`Age`), §5.2.2.1
(`max-age`), §5.2.2.4 (`no-cache`), §5.2.2.5 (`no-store`), §5.2.2.7 (`private`); RFC 9110
§8.8.3 (`ETag`), §12.5.5 (`Vary`), §13.1.2 (`If-None-Match`), §15.4.5 (`304`); RFC 5861 §3
and §4.

## Client flow

```mermaid
sequenceDiagram
  actor U as User
  participant S as Client (e.g. another-agentic-system)
  participant R as Registry (control plane)
  participant C as Agent card (control plane)
  U->>S: open the agent picker
  S->>R: GET /registry/v1/agents, Accept linkset+json, Bearer token
  R-->>S: 200 linkset, Cache-Control max-age 30, ETag
  S->>S: keep the items whose audience admits the user's roles
  S-->>U: those agents in display order, with tags
  Note over S,R: later, the copy has expired
  S->>R: GET again with If-None-Match
  R-->>S: 304 Not Modified, freshness renewed
  U->>S: choose the coder
  S->>C: GET the item's href (the agent card)
  C-->>S: card with release-channels params
  S-->>U: release dropdown, as without a registry
```

How a client holds the document between reads (in memory only):

```mermaid
stateDiagram-v2
  [*] --> Empty: process starts, nothing persisted
  Empty --> Fresh: GET returns 200 and the document reads
  Empty --> Unavailable: GET fails or the document is unreadable
  Fresh --> Stale: max-age minus Age has elapsed
  Stale --> Revalidating: a read needs the list
  Revalidating --> Fresh: 304, or 200 and the document reads
  Revalidating --> Unavailable: failure or unreadable document, the copy is dropped
  Unavailable --> Fresh: a later read gets 200 and the document reads
  Unavailable --> Unavailable: a later read fails again, no platform agents
```

While `Unavailable`, a client lists no platform agents and says the registry cannot be reached.
It holds no copy and no validator, so the next read is an unconditional `GET`.

## Versioning

Breaking changes get a new URI (`…/registry/v2`) and a new file, `agent-registry-v2.md`; this
file stays. Adding an optional item attribute is not breaking, because clients ignore unknown
attributes (rule 4). That is how `audience` was added on 2026-10-15 (D3): the URI is unchanged
and a document with audiences is a valid `v1` document for a reader that predates it. The risk is
that such a client ignores the attribute and so shows a restricted agent to everybody, which is why
a client that offers agents to people implements [the consumer's rule](#audience) before any
service has an audience. The system's reader from before the attribute (its commit `e5da0a4`) was
tested to read such a document with no item skipped; the copy vendored since 2026-10-17 is the system's
reader of its slice D8 (commit `8df44c6`), which parses `audience`, and a round-trip test holds
that it reads each published audience as the same audience
([`aap-registry`](../../../crates/registry/README.md)).

A service may declare both versions during a transition: the document then carries both `profile`
links, either in one context object whose items are valid under both versions or in one context
object per version. A client reads the one context object that carries the profile it implements.

## Facts checked

- *Verified 2026-10-01* against the RFC text at <https://www.rfc-editor.org/rfc/rfc9264.html>
  (Linkset): §4.2.1 (`linkset` is the sole member, an array of context objects), §4.2.2
  (`anchor` optional, relation members are arrays), §4.2.3 (`href` required), §4.2.4.1 (`title`
  and `type` are single values), §4.2.4.3 (extension target attributes are arrays of strings),
  §4.2.5 (consumers can ignore other extensions), §5 (the `profile` media type parameter is a
  space-separated list of URIs), §7.4.3 (a `profile` link inside the document).
- *Verified 2026-10-01* against <https://www.rfc-editor.org/rfc/rfc9727.html> (`api-catalog`):
  §3.1 (the `item` relation identifies a member of the catalog), §4.2 (the catalog MUST be
  `application/linkset+json` and SHOULD carry `profile="https://www.rfc-editor.org/info/rfc9727"`),
  §4.3 and §5.3 (nested catalogs, caching and compression), §8 (TLS, rate limiting).
- Not from the RFCs: the attributes `service`, `tags` and `audience`, the version `profile` link and the
  limits are this contract's own definitions. The RFCs supply only the shape (a linkset of
  `item` links with extension target attributes).
- *Verified 2026-10-01* against <https://a2a-protocol.org/latest/topics/agent-discovery/>: A2A
  lists well-known URI, curated registries and direct configuration as discovery strategies
  and prescribes no registry API.
