# Agent registry (v1)

- **URI:** `https://agents.vymalo.com/registry/v1`
- **Status:** draft (2026-10-01)
- **Build status:** built: the operator serves it ([`aap-registry`](../../crates/registry/README.md)) and the system's orchestrator reads it, proven in CI by the kind job `chain-e2e` (a coder made through the Platform API is listed by the pinned orchestrator, by audience; *verified 2026-10-17*). Not proven: a real Keycloak, and more than one replica of the chain
- **Implemented by:** the another-agentic-platform control plane (platform API); **v0: the operator binary** ([architecture §59a](../architecture/README.md)), serving the same document with one static bearer and no per-caller filtering until a control plane exists. A header note of 2026-10-04: the contract is unchanged, and the deviations are the server's, not the client's. Built 2026-10-05 as [`aap-registry`](../../crates/registry/README.md) (S7), which holds the contract's document rules in code and reads its own output with the consumer's reader
- **Amended 2026-10-15 (D3):** an optional item attribute `audience` (who may use the agent, enforced by a consumer that offers agents to people, failing closed; by convention the values are use permissions, `agent.use:<agent-name>`), accepted by the owner on 2026-10-05 and specified in [architecture §60a](../architecture/README.md) as AD-028 (was P-009). It is added to the *Item* table and to the rules below, with [its own section](agent-registry-v1/audience.md#audience). The contract is **additive, so it stays `v1`**: see [Versioning](agent-registry-v1/audience.md#versioning). Built as slice D3 in [`aap-registry`](../../crates/registry/README.md), which publishes it from `AgentService.spec.access.audience`
- **Amended 2026-11-18 (K6b):** rule 3 says what a server does when two services it lists share one id in different scopes: it lists **neither** (both in its skip log). The contract stays `v1`: no member, media type or profile URI moves, a client that meets no duplicate is unaffected, and a client already tolerates a service being absent (rules 1 and 5); it narrows a server behaviour the contract never promised, rather than breaking a client. Built as slice K6b in [`aap-registry`](../../crates/registry/README.md)
- **Consumed by:** any client that wants to list the fleet's A2A agents — first consumer: another-agentic-system ([ADR 0022](https://github.com/vymalo/another-agentic-system/blob/main/docs/decisions/0022-platform-provisions-agents-system-discovers-them.md))

The URI is a **profile identifier** (it names this contract inside the document and in the
media type's `profile` parameter), like the URI of the
[release-channels extension](release-channels-v1.md). It does not have to resolve.

## Purpose

Let a client list the A2A agents the platform provisions, **using only HTTP and one JSON
document** — no Kubernetes access, no platform SDK, no client-side state. The registry answers
one question: *which agent services exist for this caller, and where is each agent card?*

A2A names curated registries as one way to discover agents but does not prescribe an API for
them (*verified 2026-10-01*, <https://a2a-protocol.org/latest/topics/agent-discovery/>: "The
current A2A specification does not prescribe a standard API for curated registries"). This
contract is that API for the platform's fleet.

What the registry is **not**:

- It is not a gateway. It lists addresses; it never proxies an invocation, and it does not put
  all agents behind one endpoint ([architecture §44](../architecture/README.md)). Each
  agent keeps its own host, identity, authorization and card.
- It does not carry releases. Channels and revisions stay on each agent card, in the
  [release-channels extension](release-channels-v1.md) ([architecture §12a](../architecture/README.md)).
- It carries no prompts, configuration, credentials or UI concepts. The platform knows nothing
  about any client's user interface; it provisions A2A-capable agents and lists them.

Clients that do not know this contract lose nothing: every agent card and every service's
`/.well-known/api-catalog` ([architecture §12](../architecture/README.md)) works without it.

## The document

The registry is a **linkset** in the shape of an API catalog: one JSON document in the
`application/linkset+json` format, with one `item` link per agent service. Request and response:

```http
GET /registry/v1/agents HTTP/1.1
Host: platform.example.com
Accept: application/linkset+json
Authorization: Bearer <token>
```

```http
HTTP/1.1 200 OK
Content-Type: application/linkset+json; profile="https://www.rfc-editor.org/info/rfc9727"
Cache-Control: private, max-age=30
Vary: Authorization
ETag: "r-2026-10-01T09:00:00Z"
```

```json
{
  "linkset": [
    {
      "anchor": "https://platform.example.com/registry/v1/agents",
      "profile": [ { "href": "https://agents.vymalo.com/registry/v1" } ],
      "item": [
        {
          "href": "https://coder.agents.example.com/.well-known/agent-card.json",
          "type": "application/json",
          "title": "Coder",
          "service": ["coder"],
          "tags": ["coding", "git"],
          "audience": ["agent.use:coder"]
        },
        {
          "href": "https://researcher.agents.example.com/.well-known/agent-card.json",
          "type": "application/json",
          "title": "Researcher",
          "service": ["researcher"],
          "audience": ["*"]
        }
      ]
    }
  ]
}
```

### Media type

`application/linkset+json`, encoded as UTF-8. The `profile` parameter is optional; per RFC 9727
a server SHOULD send `https://www.rfc-editor.org/info/rfc9727` (it may list more URIs, space
separated, such as the v1 URI above). A client **requires the media type, ignores the
parameter**, and takes the contract version from the document's own `profile` link (below), so
the document stays self-contained when it is saved or forwarded outside the HTTP exchange.

### Context object

| Member | Required | Meaning |
|---|---|---|
| `anchor` | no | URI of the registry document itself. Servers SHOULD send it; clients ignore its value. |
| `profile` | yes | An array whose `href` values include `https://agents.vymalo.com/registry/v1`. This is the version marker. |
| `item` | no | An array of link target objects, one per agent service, in display order. Absent (or `[]`) means the caller sees no agents. |

The set of links is an object with `linkset` as its only member, an array of context objects
even when there is only one. Relation members are arrays even when they hold one link.

### Item (link target object)

| Member | Required | Type | Meaning |
|---|---|---|---|
| `href` | yes | string | Absolute `http` or `https` URL of the agent card, normally `<service host>/.well-known/agent-card.json`. A client MAY accept a service base URL and derive the card path from it. |
| `type` | no | string | Media type of the card: `application/json`. |
| `title` | no | string | Display name. A client defaults to the `service` id when absent. |
| `service` | yes | array of one string | The service id: the `AgentService` name ([architecture §7](../architecture/README.md)), lower-case letters, digits and dashes, starting with a letter or digit, at most 63 characters (`^[a-z0-9][a-z0-9-]{0,62}$`). Stable for the life of the service. |
| `tags` | no | array of strings | Labels for grouping and filtering (see [Tags](#tags)). Omitted when the service has none. |
| `audience` | no | array of strings | Who may use the agent, for a client that offers agents to people (see [Audience](agent-registry-v1/audience.md#audience)), read as a set: at most 32 distinct values, each of 1 to 64 bytes in `0x21` to `0x7E`, or the single value `"*"`. Omitted when the service has none. |

`title` and `type` are target attributes defined by Web Linking, so each is a single value;
`service`, `tags` and `audience` are extension target attributes, so each is an array even when
it holds one value (*verified 2026-10-01*, RFC 9264 §4.2.4.1 and §4.2.4.3).

## Rules

1. **One item per service.** A service appears if its A2A interface is enabled
   ([architecture §11](../architecture/README.md)) **and** the caller may invoke it
   (`agent.invoke`, [architecture §52](../architecture/README.md), within the tenants and
   projects the caller can see, [§53](../architecture/README.md)). Two callers can get
   different lists.
2. **Display order.** `item` order is the order a client shows. The control plane decides it and
   keeps it stable between reads. A client that needs a default agent MAY take the first item.
3. **Unique ids.** A server never lists the same `service` twice. When two services the
   directory lists share one id in different scopes, the server lists **neither** (it says so
   in its own logs); a client that meets a duplicate keeps the first and skips the rest.
4. **Nothing else.** No releases, channels, revisions, prompts, configuration, secrets or tokens.
   Clients ignore members and attributes they do not know (RFC 9264 §4.2.5 allows consumers to
   ignore extra members; for unknown item attributes this contract requires it).
5. **Invalid items are skipped, not fatal.** A client skips an item with a missing or relative
   `href`, a `service` that is not an array of exactly one valid id, or a `title` that is not a
   string. The remaining items are kept, and the client says it skipped some (a warning in its
   logs, not in the user's way). Tags are advisory: a malformed `tags` value (not an array of
   strings, an empty or over-long tag, more than 16 tags) is dropped as a whole and the item
   is kept. A malformed `audience` is not a reason to skip an item either, and it is not
   advisory: the item is kept and **its audience is read as none**, which is "administrators
   only" ([Audience](agent-registry-v1/audience.md#audience)).
6. **Unreadable documents fail closed.** The source is **unavailable** (not "empty") when the
   body is not valid JSON, is not an object with a `linkset` array, has no context object
   carrying the v1 `profile` link or more than one context object carrying it (context objects
   for other versions are ignored, see [Versioning](agent-registry-v1/audience.md#versioning)), exceeds 1 MiB or 500 items, or
   was not served as `application/linkset+json`. A client never truncates: silently dropping agents
   from a long list would hide them.

Limits: at most 500 items and a 1 MiB body per document; at most 16 tags per item and 64
characters per tag; at most 32 distinct audience values per item and 64 bytes per value. The body
limit counts every member, so a fleet whose audiences make the document pass 1 MiB is refused
whole, like any other (500 items of 32 values of 64 bytes are already over it). A fleet that
outgrows them needs grouping (nested catalogs, RFC 9727 §4.3 and §5.3) or a v2.

## Tags

Tags are labels the platform keeps on an `AgentService`, set and changed in the control plane
(where the platform stores them is not part of this contract). They appear **only** as the
optional `tags` attribute of an item.

- A tag is a free-form, non-empty string of at most 64 characters. Servers SHOULD use
  lower-case words joined by dashes (`coding`, `code-review`). Clients show tags as given and
  compare them exactly; they never write them.
- Tags classify an agent so a client can group, filter or suggest it. They have **no
  behaviour**: they do not route, authorize, version or select anything.
- Tags are **not releases**. Channel names (`production`, `staging`) and revision names are
  never listed here. A client that wants a release picker reads the agent card's
  release-channels extension, live, as it does without a registry.

## Further sections

These sections are on pages of their own:

- [Audience](agent-registry-v1/audience.md#audience)
- [Serving](agent-registry-v1/audience.md#serving)
- [Caching](agent-registry-v1/audience.md#caching)
- [Client flow](agent-registry-v1/audience.md#client-flow)
- [Versioning](agent-registry-v1/audience.md#versioning)
- [Facts checked](agent-registry-v1/audience.md#facts-checked)
