# Logs of the operator and the Platform API — agent notes

The page for people is [`docs/guides/operate/logs.md`](../../../../docs/guides/operate/logs.md).

## What the code does

- `bin/operator/src/main.rs` builds `tracing_subscriber::fmt()` (`.json().with_ansi(false)` for `log.format: json`, the default) with `EnvFilter::try_new(&settings.log_filter)`, `.with_writer(io::stderr)`.
- `bin/api/src/main.rs` builds the same, from `settings.log_filter`, with the file loaded **before** the subscriber, so no `RUST_LOG` is read (ANR-970).
- The filter is `LogSection.filter` in each binary's configuration (`bin/operator/src/config.rs`, `bin/api/src/config.rs`), default `info`, `deny_unknown_fields`.
- The format is `LogSection.format` (`LogFormat`): `json` by default, or `text`. `json` uses `fmt().json()` with ANSI off, and the root `tracing-subscriber` entry has the `json` feature. `text` is `tracing_subscriber`'s default (`Full`). The chart sets neither, so the default applies.

## What the page for people asserts, and what backs it

| Claim on the page | Where it comes from |
|---|---|
| The kubelet's file is `/var/log/pods/<namespace>_<pod>_<uid>/<container>/<n>.log` | Kubernetes' documented on-disk layout of a container's log; the `filelog` receiver's own `container` operator parses that path |
| `filelog` + `k8sattributes` is the pipeline | the collector-contrib components' documented roles: the receiver reads files, the processor asks the API server for the pod's metadata |
| `start_at: end` avoids re-reading | the receiver's documented `start_at`; exactly-once needs the receiver's `storage` |
| No line holds a token, a body, a secret key or a path | `crates/platform-api/src/trace.rs` logs the event with `method`, `route` (the `MatchedPath` template, `-` when none matched), `status` and `latency_ms`; `tests/logs.rs` captures the subscriber's output and asserts the sentinel token, the secret's name, the key and the value are absent, and the route template is present |
| The API's request line **does** carry the token's `sub` | `crates/platform-api/src/authz.rs` records `principal.subject()` into the request span, and `crates/platform-api/src/workload.rs` does the same for a workload certificate; the module comment of `trace.rs` says so, and `tests/logs.rs`'s header lists "a subject" among what the log holds |

No claim on the page was measured against a running collector for this slice. The collector configuration is the documented shape, not a run: **the kind end-to-end that would read a backend's line does not exist**, and the card says so (docs only).

## The other two streams, named exactly

- **The meter** (`aap-usage-otlp`, AD-069, ANR-1102) sends OTLP/HTTP JSON **logs** to the endpoint `metering.collector.endpoint` names, batched (512 or 5 s), with a bounded queue of 4096 and a retry with a capped jittered backoff. It is off by default (`metering.enabled`), and it is a `UsageSink`, not the operator's log.
- **Kubernetes Events** are read by the API's `GET /v1/agents/{name}/events` (K8), through `AgentObjects::agent_events`; the operator writes none of its own.

## The gates

- `node tools/docs-check/check-docs.mjs` — the link and diagram checker; it also enforces AD-074 (no `path:line`, no dated verification mark on a page for people) and the pair rule (this page links the one for people, and it links back).
- `npm --prefix docs ci && npm --prefix docs run build` — the site, which fails on a dead link.
- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked` — untouched by a docs-only change, and the PR runs them anyway.
