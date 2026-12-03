# API catalogue

The Platform API serves a public API catalogue at `/.well-known/api-catalog`, as [RFC 9727](https://www.rfc-editor.org/rfc/rfc9727.html) defines it. A client finds the API, its OpenAPI document, its documentation and its health endpoint from the origin alone. The decision record is [AD-085](../architecture/09-architecture-decisions.md).

## 🌐 The endpoint

| Item | Value |
|---|---|
| Path | `/.well-known/api-catalog`, at the root of the origin |
| Methods | `GET` and `HEAD`. Any other method gets `405` with `Allow: GET, HEAD` |
| Authentication | None. The route sits outside every token, signature and certificate check |
| `Content-Type` | `application/linkset+json; profile="https://www.rfc-editor.org/info/rfc9727"` |
| `Accept` | Ignored. The linkset is the only format |
| Status codes | `200`, `304` when `If-None-Match` names the current `ETag`, `405` |

## 📨 Response headers

| Header | Value | Why |
|---|---|---|
| `Content-Type` | See above | [RFC 9727](https://www.rfc-editor.org/rfc/rfc9727.html) section 4.2 |
| `Link` | `<{origin}/.well-known/api-catalog>; rel="api-catalog"` | RFC 9727 section 2 requires it on `HEAD`. The service sends it on `GET` too |
| `Cache-Control` | `public, max-age=300` | A catalogue changes with a release, not with a request. `maxAgeSecs` changes it, up to 86400 |
| `ETag` | A quoted SHA-256 prefix of the body | Replicas of one build answer with the same value |
| `Content-Length` | The body's length, on `GET` and on `HEAD` | A client can size the answer from `HEAD` |
| `X-Content-Type-Options` | `nosniff` | The body is data |

A `HEAD` answer has the headers of `GET` and no body. A `304` answer has the `Link`, `Cache-Control` and `ETag` headers and no body.

## 📄 The document

The body is a Linkset in JSON ([RFC 9264](https://www.rfc-editor.org/rfc/rfc9264.html)). It has one member, `linkset`, an array of link context objects.

| Context | `anchor` | Members |
|---|---|---|
| The catalogue itself (first) | `{origin}/.well-known/api-catalog` | `item`: one target per API, `href` is the API's anchor and `title` its name. `api-catalog`: other catalogues, when the configuration lists any |
| One for each API | The API's root URL, absolute | The relations below |

Every relation holds an array of link target objects, even for one target (RFC 9264 section 4.2.2). A target has `href` (required, absolute), `type` (a media type) and `title`. Each is left out when the configuration does not set it.

### Relations

| Relation | Required | Points to |
|---|---|---|
| `service-desc` | One of `service-desc` and `service-doc` | The machine-readable description of the API: an OpenAPI document |
| `service-doc` | One of `service-desc` and `service-doc` | The documentation a person reads |
| `status` | Yes | The API's health endpoint |
| `service-meta` | No | Other machine-readable metadata |
| `item`, `api-catalog` | No | Only in the catalogue's own context |

A link to a description is never invented: list a `service-desc` only when the document exists.

### Versions

A major version is its own API entry with its own anchor path (`/v1`, `/v2`). The version is in the path and in the `title`. The catalogue has no version member. A retired version leaves the catalogue in the release that retires it.

### Authentication

The catalogue says nothing about how to authenticate. A caller reads that from the API's documentation and from the `401` the API answers with. The catalogue is public: it lists links and never data.

### What it lists

The catalogue lists the APIs a caller reaches at this origin. It never lists an operator path. The load check refuses a link with a path segment named `admin`, `internal`, `metrics`, `debug`, `pprof` or `actuator`. It also refuses a link that carries credentials or a fragment. An anchor carries no query. The check decodes percent-escapes first, so `%61dmin` is refused.

The catalogue is always on, by the owner's decision. It has no switch.

## ⚙️ Configuration

The API reads a `catalog:` section of its YAML file (`bin/api/config.example.yaml`). The section is **optional**. Without it the catalogue lists `/v1` at `http://<listen>` (`localhost` for an unspecified address). It has `service-desc` `/v1/openapi.json`, the contract page as `service-doc`. Its `status` is `http://<host>:<healthListen port>/readyz`, on the same host as the anchor. **A section that sets `baseUrl` must also name `apis`**: the health port's public address cannot be guessed. Unknown keys are refused.

| Key | Type | Default | Description |
|---|---|---|---|
| `baseUrl` | URL | `http://<listen>`; `localhost` when `listen` is unspecified | The public origin: `https://host[:port]`, no path, no credentials. It makes each `/path` below absolute |
| `apis` | list | one entry: `/v1`, with its OpenAPI document and the health port; **required when `baseUrl` is set** | The APIs, at least one |
| `apis[].anchor` | URL or `/path` | none | The API's root. No query, no fragment. Unique in the list |
| `apis[].title` | text | none | A name a person reads, 1 to 120 characters |
| `apis[].serviceDesc` | list of links | empty | `service-desc` targets |
| `apis[].serviceDoc` | list of links | empty | `service-doc` targets |
| `apis[].status` | list of links | none | `status` targets, at least one |
| `apis[].serviceMeta` | list of links | empty | `service-meta` targets |
| `catalogs` | list of URL or `/path` | empty | Other catalogues, the `api-catalog` relation (RFC 9727 section 4.3) |
| `maxAgeSecs` | whole number | 300 | `max-age` in seconds, 1 to 86400 |

A link is `{ href, type, title }`. `href` is an absolute `http(s)` URL or a `/path` on `baseUrl`. `type` and `title` are optional.

A refusal names the key and never the value: `catalog.apis[1].status[0].href: names an internal path, which a public catalogue never lists`. `api --check` and the start refuse the file.

## 🧪 Example

The configuration:

```yaml
catalog:
  baseUrl: https://platform.example.test
  apis:
    - anchor: /v1
      title: Platform API v1
      serviceDesc:
        - { href: /v1/openapi.json, type: application/json }
      serviceDoc:
        - { href: "https://docs.example.test/platform", type: text/html }
      status:
        - { href: "https://health.example.test/readyz" }
```

The answer to `GET /.well-known/api-catalog`:

```http
HTTP/1.1 200 OK
content-type: application/linkset+json; profile="https://www.rfc-editor.org/info/rfc9727"
link: <https://platform.example.test/.well-known/api-catalog>; rel="api-catalog"
cache-control: public, max-age=300
etag: "9f2c0c1d5a7e44b0a1d6c3e8f7b2a490"
x-content-type-options: nosniff

{"linkset":[
  {"anchor":"https://platform.example.test/.well-known/api-catalog",
   "item":[{"href":"https://platform.example.test/v1","title":"Platform API v1"}]},
  {"anchor":"https://platform.example.test/v1",
   "service-desc":[{"href":"https://platform.example.test/v1/openapi.json","type":"application/json"}],
   "service-doc":[{"href":"https://docs.example.test/platform","type":"text/html"}],
   "status":[{"href":"https://health.example.test/readyz"}]}
]}
```

## 📍 Where it is served

| Item | Value |
|---|---|
| Listener | The person's listener, `listen`. The route is merged beside the API's router and outside its authorization layer. It is **not** a route of the table, and the workload listener (mutual TLS) does not serve it |
| Operator | The operator has no public API and serves no catalogue |
| Code | `bin/api/src/catalog.rs` writes the document and the route. `bin/api/src/config.rs` reads the section and derives the default |
| Tests | `bin/api/src/catalog.rs` unit tests (the document, the headers, `HEAD`, `304`, `405`, each refusal, no credential needed beside a closed API) and the configuration tests of `bin/api` |

`service-desc` points to `/v1/openapi.json`, which exists but needs the `platform:agents.read` permission: the catalogue lists it, and a caller reads it with a token. The health endpoints are on `healthListen`, a port of their own, so the default `status` link is absolute, on that port.

## ✅ What was checked

| Fact | Source | Status |
|---|---|---|
| `GET /.well-known/api-catalog` returns the catalogue. `HEAD` returns a `Link` header with the `api-catalog` relation | RFC 9727 section 2 | *Verified* 2026-12-01, https://www.rfc-editor.org/rfc/rfc9727.txt |
| The document MUST be `application/linkset+json`, and SHOULD carry the profile `https://www.rfc-editor.org/info/rfc9727` | RFC 9727 section 4.2 | *Verified* 2026-12-01, same source |
| `service-desc`, `service-doc`, `service-meta` and `status` are the relations of the RFC's example | RFC 9727 appendix A.1, defined in RFC 8631 | *Verified* 2026-12-01 in RFC 9727. RFC 8631 itself was not read |
| `linkset` is the only member of the top object. Every relation holds an array, even for one target. `anchor` SHOULD NOT be relative. A target MUST have `href` | RFC 9264 sections 4.2.1 to 4.2.3 | *Verified* 2026-12-01, https://www.rfc-editor.org/rfc/rfc9264.txt |
| The RFC 9727 example in section 5.1 writes the `api-catalog` member as a string. RFC 9264 requires an array | RFC 9727 section 5.1, RFC 9264 section 4.2.2 | *Verified* 2026-12-01. This service follows RFC 9264 |
| The RFC asks for no `Link` header on `GET`, no `Cache-Control` and no `ETag` | RFC 9727 | *Verified* 2026-12-01 by reading sections 2 to 5. They are this service's choice |
