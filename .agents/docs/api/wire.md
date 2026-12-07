# The Platform API's wire: inventory, JSON paths, phases and guardrails

For people: [The Platform API's wire](../../../docs/api/wire.md). Read at `f8c49e6` on 2026-12-07. The decision is
AD-086; nothing here is built.

## Counts

One route pattern is one endpoint, whatever its methods.

| Servers | Count | Status today |
|---|---|---|
| Platform API routes other than the OpenAPI document | 21 | JSON and CBOR (AD-062); no compact signed wire |
| `GET /v1/openapi.json`, `/.well-known/api-catalog`, `agent-registry/v1` | 3 | standards-bound |
| Probes and metrics of the API (3) and of the operator (3) | 6 | standards-bound |
| The activator | 1 | a transparent buffer of 1 MiB |
| **Total** | **31** | |

| Client calls | Count | Status today |
|---|---|---|
| **A JSON request body to a first-party server** | 1 | `aapctl`, JSON by default |
| **A JSON answer from a first-party server** | 2 | the activity probe, the meter's account lookup |
| Standards-bound or third-party | 7 | OIDC for `aapctl`, the MCP tool probe, key sets, Kubernetes, OTLP traces, OTLP usage, the revocation list |
| Transparent | 1 | the activator's forward |
| **Total** | **11** | |

## Inventory

| Item | Where | Encoding today |
|---|---|---|
| Route table | `crates/platform-api/src/routes.rs` (`ROUTES`, 22 entries) | |
| CBOR layer (AD-062) | `crates/platform-api/src/negotiate.rs`; limit `crates/platform-api/src/body.rs:18` (2 MiB) | JSON or CBOR, CBOR problems |
| Person's and workload routers | `crates/platform-api/src/router.rs:131` (`workload_router`); `bin/api/src/run.rs:88-141` | the same layer |
| Catalogue | `bin/api/src/catalog.rs:512` | linkset JSON |
| Probes and metrics | `bin/api/src/serve.rs:70-101`; `bin/operator/src/serve.rs:19-60` | text |
| Registry | `crates/registry/src/server.rs:116` | linkset JSON |
| Activator | `crates/activator/src/lib.rs:109` (`max_body_bytes` 1 MiB, `413` past it) | any |
| `aapctl` | `crates/platform-client/src/lib.rs:109-115` (`Encoding::Json` the default), `:350-366` | **JSON** |
| `aapctl` sign-in | `crates/platform-client/src/oidc.rs:243` | OIDC |
| Activity probe | `crates/activity-http/src/lib.rs:180`, `:238` | **a JSON answer** |
| Meter's account lookup | `crates/usage-broker/src/lib.rs:183`, `:201` | **a JSON answer** |
| Tool probe | `crates/tool-probe/src/client.rs:214`, `:269` | MCP JSON |
| Key sets | `crates/auth-oidc/src/fetch.rs:128` | JSON |
| Revocation list | `bin/api/src/crl.rs` | DER |
| OTLP | `crates/trace-otlp`, `crates/usage-otlp` | OTLP |

## Every JSON path that starts or ends in the platform

1. `aapctl` to the Platform API: a JSON body by default.
2. The orchestration layer's provisioner to the Platform API: a JSON body (listed on that repository's page).
3. The operator's activity probe to an adam agent: a JSON answer.
4. The operator's meter to the orchestration layer's broker: a JSON answer.

A browser client of the Platform API outside this repository is not inventoried here.

## Phases

| Phase | Change | Guardrail |
|---|---|---|
| 1 | `tools/json-paths.txt` lists paths 1, 3 and 4; a CI step fails on a JSON request type or encoder in `platform-client`, `activity-http` and `usage-broker` that the list does not name, and on a list that grew | the step, shown failing on a planted JSON encoder first |
| 2 | The Platform API verifies the compact signed wire on both listeners, inner `application/cbor`, through `adam-request-verify`; a signer of kind `orchestrator` on the workload listener, a device key on the person's | a test per listener: a signed body gives the same object and `ETag` as JSON; a bad signature is `401` |
| 3 | `aapctl` sends CBOR by default | path 1 leaves the list; a test that the default request is CBOR |
| 4 | The activity probe and the meter send `Accept: application/cbor` and read CBOR, after adam and the broker answer it | paths 3 and 4 leave the list |
| 5 | The activator answers `503 waking` with `Retry-After` past its buffer, after it starts the wake | a test with a body one byte over the buffer |

## Questions for the owner

None that this repository alone decides. The open questions of the design are on the orchestration layer's and
adam-rs's pages.
