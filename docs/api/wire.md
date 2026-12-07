# The Platform API's wire: standard for every client, compact for first-party clients

For whoever writes a client of the Platform API or runs the platform. The status is **planned**: the design was
accepted on 2026-12-07 as AD-086, and nothing below "Target" is built. The "Today" columns describe the code at
`f8c49e6`. The inventory with file and line, the phases and the guardrails are on
[the agent page](../../.agents/docs/api/wire.md).

## Two kinds of client

- A **third-party client** sends JSON and reads JSON, as the OpenAPI document says. Nothing here changes it.
- A **first-party client** is built by the same project: `aapctl`, the orchestration layer's provisioner, the
  operator. It **never sends a JSON request body** and reads CBOR. When it holds a signing key, it sends the compact
  signed wire, `application/vnd.another.cose+cbor-seq; v=1`, from the public `adam-cose-stream` crate. Otherwise it
  sends plain `application/cbor`.

Both reach the same handlers. The CBOR layer of AD-062 already turns a CBOR body into the value a handler reads. The
compact signed wire adds a verification step in front of it.

## The rules

1. **Three request forms on every route with a body:** JSON, `application/cbor`, and the compact signed wire with an
   inner type of `application/cbor`. A third-party client keeps JSON.
2. **No JSON from a first-party client.** `aapctl` sends CBOR by default, and `--encoding json` stays for a person
   who wants to read the wire. The provisioner signs with its workload leaf.
3. **`Accept` chooses the answer.** A first-party client asks for `application/cbor`. A refusal is CBOR with the same
   members as the problem, as AD-062 already does.
4. **The signature adds to the credential, never replaces it.** The workload listener still needs the client
   certificate, and the person's listener still needs the bearer token. The signature binds the body to its signer.
5. **Discovery stays JSON:** `GET /v1/openapi.json`, `/.well-known/api-catalog` and the agent registry
   (`agent-registry/v1`). They take no request body.

## The platform's endpoints

| Endpoint | Today | Standard, kept | Target for first-party clients |
|---|---|---|---|
| The 21 routes of `/v1` other than the OpenAPI document (`/v1/me`, `/v1/agents`, `/v1/owners/{owner}/agents/{name}`, models, tool servers, secret keys), on the person's listener | JSON or CBOR in and out (AD-062) | JSON | CBOR, or the compact signed wire when the client holds a key |
| The routes the workload listener serves (mutual TLS) | JSON or CBOR | JSON | the compact signed wire, signed by the caller's workload leaf |
| `GET /v1/openapi.json` | JSON | JSON | unchanged |
| `/.well-known/api-catalog` | linkset JSON | unchanged | unchanged |
| The agent registry, `agent-registry/v1` | linkset JSON | unchanged | unchanged: a discovery document |
| `/healthz`, `/readyz`, `/metrics` of the API and of the operator | text | unchanged | unchanged |
| The activator, in front of a sleeping agent | buffers a body up to 1 MiB, `413` past it | unchanged | past its buffer, starts the wake and answers `503` with `Retry-After`; the client sends the body again once the agent is up |

## What the platform sends

| Call | Today | Target |
|---|---|---|
| `aapctl` to the Platform API | JSON by default, CBOR with `--encoding cbor` | CBOR by default |
| The operator's activity probe to an adam agent's `GET /internal/activity` | a JSON answer | `Accept: application/cbor`, once the agent answers it |
| The operator's meter to the orchestration layer's broker, `GET /internal/runs/{run}/account` | a JSON answer | `Accept: application/cbor`, once the broker answers it |
| The tool probe to an MCP server | MCP over Streamable HTTP | unchanged: the server is the deployment's choice |
| OIDC, key sets, the revocation list, Kubernetes, OTLP | each one's own protocol | unchanged: standards-bound |

## Provisioning a person's agent

```mermaid
sequenceDiagram
  accTitle: The orchestration layer creates a person's agent through the Platform API on the compact signed wire
  participant O as Orchestration layer
  participant P as Platform API, workload listener
  participant K as Kubernetes
  O->>P: PUT /v1/owners/{owner}/agents/{name}, client certificate, compact signed wire, inner CBOR, If-None-Match *
  P-->>O: 401 no certificate or unknown identity
  P-->>O: 401 bad signature or replay, 413 over 2 MiB
  P->>P: verify, decode into the form, check the permission
  P->>K: create the AgentService and the AgentConfig
  P-->>O: 201, the agent as CBOR, its ETag
```

```mermaid
stateDiagram-v2
  accTitle: The lifecycle of a first-party write to the Platform API
  [*] --> Received
  Received --> Refused401: no client certificate, or an identity not in the table
  Received --> Verifying: compact signed wire
  Received --> Decoding: plain CBOR, or JSON from a third party
  Verifying --> Refused401: bad signature, replay
  Verifying --> Refused413: over 2 MiB
  Verifying --> Decoding
  Decoding --> Refused400: malformed CBOR
  Decoding --> Checked
  Checked --> Refused403: the permission is missing
  Checked --> Refused412: the ETag moved
  Checked --> Written
  Written --> Answered: CBOR, as Accept asks
  Refused401 --> [*]
  Refused413 --> [*]
  Refused400 --> [*]
  Refused403 --> [*]
  Refused412 --> [*]
  Answered --> [*]
```

## A large body to a sleeping agent

The compact signed wire can carry up to 64 MiB. The activator holds at most its buffer, 1 MiB by default, for each
request in flight. A larger body would hold memory for the whole wake, so the activator does not keep it.

```mermaid
sequenceDiagram
  accTitle: A large first-party call reaches an agent that sleeps, and is sent again once the agent is up
  participant C as First-party caller
  participant A as Activator
  participant W as Operator
  participant G as Agent
  C->>A: POST to the agent, a signed stream larger than the buffer
  A->>W: wake the agent, once for every waiting request
  A-->>C: 503 waking, Retry-After
  W->>G: scale to one
  C->>G: the same call again, once the agent's Service selects it
  G-->>C: the answer
```

```mermaid
stateDiagram-v2
  accTitle: What the activator does with a body, by its size
  [*] --> Arrived
  Arrived --> Buffered: within the buffer
  Arrived --> Waking503: past the buffer, the wake is started
  Buffered --> Forwarded: the agent is ready
  Buffered --> Timeout503: the wake did not finish in time
  Waking503 --> [*]
  Timeout503 --> [*]
  Forwarded --> [*]
```
