# aap-platform-api

The **Platform API** of the admin dashboard ([§60a](../../docs/architecture/README.md),
slice D7a, AD-020, AD-025, AD-027, AD-030, AD-031, AD-032): an axum router over `/v1`, **generic over the two ports**
[`AgentObjects`](../ports/README.md) and [`Authenticator`](../ports/README.md), so that no
implementation type is in any signature of this crate. [`bin/api`](../../bin/api/README.md) composes it with
[`aap-objects-kubernetes`](../objects-kubernetes/README.md) and [`aap-auth-oidc`](../auth-oidc/README.md); the tests of this crate compose
the `Memory` ports and, once, the OIDC authenticator against its testkit issuer.

```rust
use aap_platform_api::{ApiState, CorsOrigins, router};

let state = ApiState::new(objects, authenticator, defaults)?     // defaults: aap_forms::Defaults, checked here
    .with_cors(CorsOrigins::new(["https://agents.example.com"])?);
let app: axum::Router = router(state);                            // axum::serve(listener, app)
```

What it does, in one line each: **one table of routes** (`ROUTES`) says what each needs and the router is built from it; **the permission
of a route is checked by one layer over the whole router, applied last** ([*Authorization*](README.md)), never by the
handler, so a route that is not in the table is never served, whoever added it and however; **every failure is a problem detail** (RFC 9457);
**every write is conditional** (`If-None-Match: *` creates, `If-Match` replaces and deletes); **a secret is a reference** and a write that
names one needs `platform:secrets.pick`; **a refusal names the agents it is about only to a caller who may read agents**; **CORS** is for the
deployment's origins and nothing wider.

## A request

```mermaid
sequenceDiagram
    participant C as Client
    participant R as Router: harden, log, CORS
    participant Z as guard (one layer, applied last)
    participant A as Authenticator
    participant H as Handler
    participant F as aap-forms
    participant O as AgentObjects
    C->>R: PUT /v1/agents/coder-me, Bearer token, If-None-Match *
    R->>Z: the template that matched, /v1/agents/{name}
    Z->>Z: ROUTES[PUT, /v1/agents/{name}] needs platform:agents.write
    Z->>A: authenticate(the credential after the scheme)
    A-->>Z: a Principal, or Missing or Invalid (401), or Unavailable (503)
    Z->>Z: the Principal holds the permission, else 403 naming it
    Z->>H: the request, with the Caller
    H->>H: media type 415, precondition headers 428 or 400, body 413 or 400
    H->>H: the form names a secret key: the Caller holds platform:secrets.pick, else 403
    H->>O: a replace reads the agent: owner, stale tag, the part of it no form edits
    Note over H,F: a save that only turns suspend on skips the next three steps
    H->>O: list_shared and offered_secrets
    H->>F: validate_agent(form, deployment, referents, offered, image policy)
    F-->>H: the draft, or every error with its form field (422)
    H->>O: put_agent(draft, precondition)
    O-->>H: the agent with its new ETag, or an ObjectsError
    H-->>C: 201 or 200 with the ETag, or a problem detail
```

A **shared object** write has the same steps, and between validation and the write asks `dependents_after` of every agent that names it, those of
GitOps included (a create is not asked: the port answers `already-exists` if the name is taken): a change the operator would refuse in them is
`409 breaks-agents`, listing every agent it breaks to a caller who may read agents, and nothing is written. A replace of an agent starts from the agent that was
read, so the answers come in the order a person can act on: *not yours* (`managed-by-gitops`), *being deleted*, *stale* (`412`), *YAML only*,
and only then the form's own errors (`422`).

**Suspend is not validated.** A replace whose form equals the stored one but for `suspend: false` to `true` writes the stored
`spec`s with `spec.suspend` set. An agent with refused settings can then be stopped. Permissions, the precondition and the
refusals before validation hold as for any replace.

**The owner's limit.** Some agent writes give an owner (`spec.owner`) an agent it did not have: a create, or a replace that
changes `owner`, on either route. Such a write first counts that owner's agents, not those being deleted. At the limit it is
`409 owner-limit` with `limit` and `agentCount`, and nothing is written. The limit is the deployment's
`defaults.maxAgentsPerOwner` (absent: none). The request's header `Owner-Agent-Limit` lowers it and never raises it. The header is a
whole number of at least 1, and another value is a `400`. The count and the write are two requests: two saves for one owner at the
same instant can both pass.

## Preconditions

The token of an agent is `Agent::etag()`: the kind, name and `resourceVersion` of both objects. On the wire it is a **strong**
entity-tag: the token in double quotes. A byte an entity-tag may not hold is written `%XX`; no adapter here needs that. A weak
tag never matches (RFC 9110 §13.1.1).

The operator writing a status moves an agent's token, so a save may be `412` and the client reads again. A shared object's
token is its kind, name, `uid`, `generation` and owner. A status write does not move it.

```mermaid
stateDiagram-v2
    [*] --> Absent
    Absent --> Current: PUT If-None-Match *, 201 and the ETag
    Absent --> Absent: PUT If-Match, 404
    Current --> Current: PUT If-Match with the current tag, 200 and a new ETag
    Current --> Current: PUT If-None-Match *, 409 already-exists
    Current --> Stale: somebody saves, or the operator writes its status
    Stale --> Current: GET, the client reads the new ETag
    Stale --> Stale: PUT or DELETE with the old tag, 412
    Current --> GitOps: the label is not the dashboard's, or Argo CD tracks it
    GitOps --> GitOps: any write, 409 managed-by-gitops
    Current --> Deleting: DELETE If-Match, 202, the operator is still releasing it
    Current --> Gone: DELETE If-Match, 204
    Deleting --> Deleting: PUT, 409 deleting
    Deleting --> Deleting: DELETE If-Match with the current tag, 202 again
    Deleting --> Gone: the operator's finalizer ran
    Gone --> [*]

    Absent: no AgentService of the name
    Current: the client holds the ETag of the objects as they are
    Stale: the client holds the ETag of objects that changed
    GitOps: managedBy gitops, readable, with View YAML
    Deleting: deletionTimestamp set, still listed and read
    Gone: the objects are deleted
```

A second `DELETE` of an agent that is going is accepted again (the port accepts it): `202` and the row, as the first. The tag the client held before
the first one is stale for it (`412`). Any state: a `PUT` with no precondition, or a `DELETE` with no `If-Match`, is `428`, and nothing is read or
written; a `DELETE` that carries `If-None-Match` is `400` (a mistake of the request and not a missing precondition), also with nothing read or written.

## What is logged

One event per request at `INFO` (`WARN` for a `5xx`) inside a span: `method`, `route` (**the template**, `/v1/agents/{name}`, `-` for a path that matched
nothing), `subject` (once the token verified), `status`, `latency_ms`. **Never**: the token, a header, a body, a name from the path, a secret key.
The cause of a `503` from the cluster, and of a `500`, is logged as the chain of its sources (the ports promise those hold no
token, claim or value). Keys that cannot be fetched are **one warning when it starts and one line when they are back**, not a line per request
(`tests/key_logs.rs`). `tests/logs.rs` holds it with a sentinel for each, in a test binary of its own (`tracing` caches a callsite per binary).

## Metrics

Two counters in the Prometheus text format, in the style of the controller's (`aap-controller`, `metrics.rs`) and with no metrics library: `ApiMetrics`
(`src/metrics.rs`), shared with the binary in an `Arc` (`ApiState::with_metrics`), which serves `render()` on a port of its own (`metricsListen`,
[`bin/api`](../../bin/api/README.md)); the router serves no `/metrics` itself.

| Series | Labels | Counts |
|---|---|---|
| `aap_api_requests_total` | `route`, `method`, `status` | every request, once, by the layer outside the guard (a refusal, a `404` and a `405` are counted) |
| `aap_api_auth_failures_total` | `reason` | a request whose token was refused or could not be checked |

**Every label value is chosen by this crate from a closed set, never copied from a request.** `route` is a template of [`ROUTES`](src/routes.rs).
That is the one `&'static str` of the table, found by `routes::template`. A path that matched nothing is `unmatched`, so the series are bounded however many names
and paths clients send. `method` is `GET`, `PUT`, `DELETE`, `POST`, `HEAD`, `OPTIONS` or `other`. `status` is the number. `reason` is `missing`,
`malformed`, `bad_signature`, `unknown_key`, `expired`, `wrong_issuer`, `wrong_audience`, `missing_claim`, `bound_token` or `unavailable`. The words from `malformed` to `bound_token`
come from the authenticator's `InvalidToken`. It is matched exhaustively, so a new reason does not compile until it has a word. `unavailable` means the keys could not be fetched.
**No token, header, body, path, user id or secret key name is a label or a value.** Two `Authorization` headers are a `400` of the request and not an authentication failure: counted as a request only.

## Traces (K5)

`ApiState::with_tracer(Tracer)` (off by default: then no span is made and no answer changes) puts a SERVER span on every
request, outside the metrics and the guard: named `{METHOD} {template}` (the table's own template), `{METHOD}` for a request
that matched nothing and `HTTP` for a method outside the closed set. **The raw path is never read.** It carries
`http.request.method`, `http.route`, `http.response.status_code`, `aap.auth.result`, `aap.problem.type` (the slug of a
problem answer, read from a response extension) and, on a `403`, `aap.permission.missing` (set by `Problem::forbidden`);
a `5xx` fails the span. The ports are decorated inside the crate, so no handler changed: `authenticate` and
`objects.<method>` (eleven) are children, with `error.type` a slug of the closed error and never its text. No subject, no
agent name, no body, header, query or token is in any span (a test asks every route with sentinels in each and reads
`assert_clean`), and no inbound `traceparent` is read: every request is a root. The attribute list is
[`aap-trace`](../trace/README.md)'s; §48a has the rest.

## CORS

`CorsOrigins::new` takes **exact origins** as a browser writes them (`scheme://host[:port]`, lower case, no path, no trailing slash) and refuses `*`,
anything that contains one, `null`, and anything that is not an origin. It answers the preflight (`GET`, `PUT`, `DELETE`, `OPTIONS`; request headers
`authorization`, `content-type`, `if-match`, `if-none-match`; `etag` exposed; `max-age` 600) and sends `Access-Control-Allow-Origin` for a listed origin
only. **No credentials mode** (`Access-Control-Allow-Credentials` is never sent): the token is in a header a page's script does not hold. An empty list is
no CORS. **The default port of a scheme is refused** (`https://host:443`, `http://host:80`, `wss`, `ws`): a browser leaves it out of the `Origin`, so the
entry would match nothing. Every answer of the router, a preflight and a refusal included, is `no-store` and `nosniff`: those headers are outside CORS
(`tests/cors.rs`). Rate limits are the edge's.

## Not here

* The binary, its configuration file, health and shutdown: [`bin/api`](../../bin/api/README.md). The image, the chart's `api` component and the kind end-to-end are D7b.
* TLS, rate limits and request timeouts: the edge's (§60a, *Clients without a web server*). The API reads **DPoP** (`Authorization: DPoP` and a `DPoP` proof) when the authenticator accepts it. Then a `401` names the schemes. CORS also allows `DPoP` and exposes `WWW-Authenticate` and `Date`. Without it a token with a `cnf` claim is refused (`bound token`).
* A route for the orphan configs a slow delete leaves (`list_orphans`) and the **Adopt** action of the takeover (D16): the port has them, no route does.
* The Agents screen's *In chat*: the page's own check.

## Kept in the context repository

These sections of this page moved on 2026-12-03 to the private context repository, with the long form of the
architecture:

- Routes
- Decisions for the owner
- Tests
