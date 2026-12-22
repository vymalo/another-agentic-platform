# aap-api-server

The **composition root of the Platform API** ([§60a](../../docs/architecture/README.md), slice D7a, AD-020,
AD-025, AD-027): package `aap-api-server`, binary `api` (as `bin/operator` is package `aap-operator`, binary `operator`). It is the one place that
names the implementations; the router is [`aap-platform-api`](../../crates/platform-api/README.md), generic over the two ports.

```sh
api --config /etc/api/config.yaml            # serve
api --config bin/api/config.example.yaml --check   # say whether the file is usable and exit: no cluster, no issuer
```

It runs beside the operator, **not inside it** (least privilege per process, §60a): it holds the right to write the specs people edit and to list the
ExternalSecrets that offer keys, and it takes people's tokens; the operator holds neither. It is stateless and can run two replicas.

| Flag | |
|---|---|
| `--config <file>` | The configuration file; `/etc/aap-api/config.yaml` when absent (ANR-970) |
| `--check` | Read the file, say whether the API can work with it, exit `0` or `1` |

**Everything is the file's** (ANR-970): the three ports, the log's filter (`log.filter`) and format (`log.format`: `json` by default, or `text`) and the traces (`telemetry.otlp`).
The binary reads no `API_*` variable and no `RUST_LOG`; a variable of those names is ignored. The cluster is
`kube::Client::try_default`: the pod's ServiceAccount, or `KUBECONFIG`.

## The configuration file

One YAML document, [`config.example.yaml`](config.example.yaml) (a test parses it, and checks it is a configuration the API can work with). **There is no
secret in it and no place for one**: tokens are checked against the issuer's public keys, the cluster is reached with the ServiceAccount, and a secret in an
agent is a reference to a Secret key. An **unknown key is refused at every level**, so a misspelt setting stops the API and never leaves a default in its place:
`deny_unknown_fields` where the types are this file's own (the top, `oidc`, `cors`, `defaults`, `defaults.coder`, `defaults.folder`, the store), and, for the types of the
CRDs below `defaults` (`aap-api`'s and `k8s-openapi`'s, whose serde is the CRDs' schema and denies nothing), by writing the defaults back and refusing any member of the
file that does not come back, with its path (`defaults.allowFrom[0].podSelectr`). An explicit `null` is absence.

| Key | | |
|---|---|---|
| `listen` | `0.0.0.0:8080` | Where the API listens |
| `healthListen` | `0.0.0.0:8081` | Where the health endpoints are |
| `metricsListen` | `127.0.0.1:9090` | Where `/metrics` is served (K4): the Prometheus text of [`ApiMetrics`](../../crates/platform-api/README.md#metrics), **no authentication, on a port of its own and never the API's**. **The default is the loopback: reachable from inside the pod only.** Say `0.0.0.0:<port>` to let a scraper in: then any pod that can reach this one can read it, unless a NetworkPolicy that the cluster enforces narrows it to the scraper. The chart writes it only while it exposes the port (`api.metrics`). A scraper learns route templates, status counts and failure reasons, and no name, subject or token. **`listen`, `healthListen` and `metricsListen` must be three different ports**: the file is refused otherwise, naming both keys (`--check` says it, and not "Address already in use" at start) |
| `oidc` | required | [`aap_auth_oidc::OidcConfig`](../../crates/auth-oidc/README.md): `issuer` (an `http(s)` URL, no credentials), `audiences` (at least one, none blank), `rolesClaim` (no default), `jwksUrl` (optional). Validated at load |
| `auth.dpop` | absent: DPoP off | `publicOrigins` (at least one `http(s)` origin, no path or trailing slash), `maxAgeSeconds` (60, 1 to 600), `futureSkewSeconds` (5, 0 to 60): [DPoP](../../docs/guides/deploy/platform-api-dpop.md) |
| `cors.allowedOrigins` | `[]` | Exact origins as a browser writes them, `scheme://host[:port]`. **A wildcard, `null`, anything else and the default port of the scheme (`https://host:443`) are refused**: a browser leaves that port out, so the entry would match nothing. Empty is no CORS |
| `defaults` | required | [`aap_forms::Defaults`](../../crates/forms/README.md): the store, the A2A bearer reference, `allowFrom`, `security`, what a coder and a folder agent get, `offerLabel`, `allowedImageRegistries`. A folder agent may also get variables (`folder.extraEnv`, `folder.secretEnv`) and files (`folder.files`, each at the top of the folder and named `.…`), for a signed wire, say; all are empty when absent. **`defaults.namespace` is the one namespace the API reads and writes** (there is no second `namespace` to disagree with it). Checked at load with `Defaults::check`: what would make the operator refuse every agent stops the API |
| `defaults.runPodSizeClasses` | optional, default none | The names of the classes of the operator's run pods (D15a): what `GET /v1/info` offers and what a coder form may pick. **The operator chart writes it** from `runPodClasses` while `runPods.enabled` (and refuses a hand-written list); written by hand it must be the classes the operator has, or the operator marks the agent `ConfigInvalid` naming the class. With classes, `defaults.coder.workVolume` is required (run pods mount it) and the binary checks at start that a coder asking for the first class is a valid one. See `config.example.yaml` |
| `workloadListener`, `workloadClients` | absent: no workload listener | **The mutual-TLS listener of the workloads (ANR-1011, [AD-068](../../docs/architecture/09-architecture-decisions.md))**, off unless **both** are present (`workloadClients` without a listener, and a listener without clients, are refused). `workloadListener`: `listen` (a fourth port, different from the other three), `certFile` and `keyFile` (the server certificate the API presents and its key: **paths**, absolute; the certificate is re-read when its file changes), `clientCaFile` (the one CA bundle client certificates chain to; re-read when it changes), `handshakeTimeoutSecs` (5, 1 to 60), `maxHandshakesPerIp` (8, 1 to 1024: the next connection of an address with that many in flight is closed at once), `maxConnections` (256, 1 to 65536) and `maxLeafLifetimeSecs` (absent: off; 1 to 31536000: the listener logs **one** warning, with the lifetime and never the identity, the first time a presented leaf lives longer — it is never a refusal, ANR-1374). **The revocation list (ANR-1373)**: `crlUrl` (absent or empty: no check; `https://`, or `http://` only for a loopback or a cluster-internal `*.svc` host), `crlRefreshSecs` (600, 1 to 86400) and `crlMaxAgeSecs` (7200, 2 h, 60 to 86400; the refresh must leave room for two attempts), with the two bounds refused when there is no URL. `workloadClients`: a **list** of `{ spiffeId, permissions }`, the certificate's exact URI SAN and what it may do; **only `platform:agents.own` and `platform:agents.read.owner` are grantable** (AD-072: the orchestrator holds both, the staff service only the read-only one), and an identity that is not `spiffe://...`, one named twice and any other permission are refused at load. The listener serves **only** `/v1/owners/{owner}/agents...`; every other path is a `404`. See `config.example.yaml` |
| `defaults.allowedImageRegistries` | **required, at least one** | The registries a folder agent may pin its own image from. **The binary does not start without it** (`aap-forms` alone reads "absent" as "any registry"): a person who holds `agents.write` and not `secrets.pick` can still name an agent's image, and that pod is handed the model endpoint's API key and the A2A bearer. An entry is a registry host (and port) and **does not bound repositories**: `ghcr.io` admits every image on `ghcr.io`, so name only registries whose images you trust. A tag or a digest is always required |
| `defaults.maxAgentsPerOwner` | none: **no limit** | Optional, and absent by default: the binary and the chart set no limit. When set, the most agents one owner (`spec.owner`) may have, at least 1. A save that gives an owner one agent more (a create, or a replace that changes `owner`, on either route) is a `409` `owner-limit` with `limit` and `agentCount`; agents being deleted are not counted. A request may lower it with the header `Owner-Agent-Limit` (the orchestrator sends the person's own, which depends on their plan), never raise it. The count and the write are two requests, so two saves for one owner at the same instant can both pass: the orchestrator makes one person's agents one at a time |

## The API catalogue (AD-085)

`catalog` is optional. It sets what `GET /.well-known/api-catalog` lists: `baseUrl`, `apis` (each with `anchor`, `title`, `serviceDesc`, `serviceDoc`,
`status` and `serviceMeta`), `catalogs` and `maxAgeSecs`. Without it the catalogue lists `/v1` at `http://<listen>` with the OpenAPI document and the
health port's `/readyz`. **A section with `baseUrl` must name `apis`.** A rule that fails stops the API and `--check`, naming the key and never the value.
See [the reference](../../docs/api/api-catalog.md).

## The workload listener (ANR-1011)

A second listener for a service that calls the API with a **client certificate** and not a token (the orchestrator, AD-068).

- `src/mtls.rs` is a `tokio-rustls` acceptor (rustls on aws-lc-rs, TLS 1.3 and 1.2, HTTP/1.1).
- It serves a hyper `http1` connection of its own: a `TokioTimer`, a 15 s head timeout, a 60 s idle timeout and a connection cap. **The person's listener has none of these and is untouched.**
- Each handshake runs in its own task under 5 s. At most 8 run per source address and 256 in all. A connection that finds them taken waits 500 ms.
- The client certificate is verified against the **same CA bundle** `aap_auth_workload::WorkloadAuth` is built from.
- The peer's leaf **and the intermediates it sent** are put on each of its requests as the `PeerCertificate` the router's guard reads.
- The router is `aap_platform_api::workload_router`. It has the owner routes of the table and no other, and a `ClientAuthenticator` in place of the bearer guard. **No `Authorization` header is read.**
- The person's listener (`listen`) never reads a certificate. **Neither falls back to the other.**
- The server certificate is re-read on renewal, checked at most every 30 s at a handshake. One that cannot be read keeps the one in use and warns once.
- **The client CA bundle is re-read the same way (inode, length, mtime), so a rotation needs no restart.** The next handshake's verifier and the authenticator take it together. A connection already open is not cut. A bundle that cannot be used keeps the old one and warns.
- **A client certificate is always required.** `clientAuth` was removed on 2026-11-27: a file that still says it is refused as an unknown key.
- **The revocation list (ANR-1373)** is the deployment's (`workloadListener.crlUrl`). `src/crl.rs` fetches it every `crlRefreshSecs`. `aap_auth_workload::crl::CrlStore` holds the last list it could adopt, and the authenticator checks every chain against it.
- A listed leaf **or intermediate** is `401 revoked`. A list that was never read or is past `crlMaxAgeSecs` refuses every certificate as `503 trust-unavailable`. A fetch that fails keeps the list in use, and its age decides.
- A refusal counts into `aap_api_auth_failures_total{reason}` with a `cert_` reason of its own (`cert_revoked`, `cert_unavailable`).

## `api openapi`

`api openapi` prints the OpenAPI 3.1 document of the API (`aap_platform_api::openapi::pretty()`) and exits; it needs no configuration, no cluster and no issuer (it is read before
the arguments, so `--config` is not required), as the operator's `crdgen` is. It is how [`docs/api/platform-api-v1.openapi.json`](../../docs/api/platform-api-v1.openapi.json) is
regenerated: `cargo run -q -p aap-api-server --bin api -- openapi > docs/api/platform-api-v1.openapi.json`; a test of `aap-platform-api` fails when the file is not what it prints.
The same document is served by `GET /v1/openapi.json` to a caller that holds `platform:agents.read`.

## Kept in the context repository

These sections of this page moved on 2026-12-03 to the private context repository, with the long form of the
architecture:

- What it runs
- Traces (K5)
- Tests
- The image and the chart
- Not here
