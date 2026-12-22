# aap-auth-oidc

The `Authenticator` of the **Platform API** ([§60a](../../docs/architecture/README.md),
slice D6, AD-020, AD-025, AD-027, AD-032): a bearer JWT signed by an OIDC issuer, checked here against the issuer's keys, so that
the API is an OAuth 2 resource server and trusts no header a client can send. The values of the configured roles claim are the
person's **permissions** (`agentic_roles` on netcup); the API checks them one by one and never compares a role name.

It is the checker of another-agentic-system's orchestrator (`orch-auth-jwt`, its ADR 0033), ported. The algorithms, claims
and key cache are the same, and the tests where they apply. It leaves out the user and e-mail claims (below).

A token that carries a `cnf` claim is refused as a bearer (`InvalidToken::BoundToken`): it would lose its binding.

## DPoP

`OidcAuthenticator::with_dpop(&DpopConfig)` turns on RFC 9449. Without it the `DPoP` scheme is not accepted.

- A DPoP request needs one proof: `typ` `dpop+jwt`, `ES256` or `EdDSA`, a public `jwk`.
- Its `htm`, `htu`, `iat`, `ath` and `jti` must hold.
- The token's `cnf` must be exactly `{"jkt": <the key's thumbprint>}`.
- Each refusal is a word of `InvalidProof` or `InvalidDpopToken`.

**The `jti`s are in this process's memory** for `maxAgeSeconds` + `futureSkewSeconds` + 1 s (at most 100 000, then `503`): several replicas accept a proof once each.
The tests are `tests/dpop.rs`; `testkit::DpopKey` signs the proofs.

```rust
use aap_auth_oidc::{OidcAuthenticator, OidcConfig};
use aap_ports::Authenticator;

let config: OidcConfig = serde_yaml::from_str(file)?;          // issuer, audiences, rolesClaim, jwksUrl
let auth = OidcAuthenticator::new(config)?;                      // validates; reads nothing, fetches nothing
auth.ready().await?;                                             // for a readiness probe: fetches the keys now
let principal = auth.authenticate(Some(bearer_token)).await?;   // Principal { subject, permissions }
if principal.holds("platform:agents.write") { /* ... */ }
```

## Where it sits

An **implementation** of the `Authenticator` port in [`aap-ports`](../ports/README.md) (AD-020),
separate from the port and from the router; the binary of the Platform API ([`bin/api`](../../bin/api/README.md), D7a) composes it with
[`aap-objects-kubernetes`](../objects-kubernetes/README.md). It depends on `aap-ports` and nothing else of the workspace. The port's
conformance suite, `authenticator_conformance!`, runs against it with an issuer in the test process; the cases only a token with a
signature has are this crate's own (below).

## Configuration

`OidcConfig` is the `oidc` block of the Platform API's file ([`bin/api`](../../bin/api/README.md), D7a); `serde` reads it with these names, and an unknown key is an error.

```yaml
issuer: https://keycloak.example/realms/another-agentic       # iss must equal it exactly; discovery is {issuer}/.well-known/openid-configuration
audiences: [another-agentic, another-agentic-desktop]         # at least one; any of them in aud is enough
rolesClaim: agentic_roles                                     # no default: without it nobody holds a permission
# jwksUrl: https://keycloak.example/realms/another-agentic/protocol/openid-connect/certs   # when not in the discovery document
```

`OidcAuthenticator::new(config)` validates it and refuses, with a `ConfigError` that names the setting and never shows its value: an
issuer that is not an absolute `http(s)` URL with a host and no credentials, query, fragment or white space around it; no audience, or
a blank one; a blank `rolesClaim`; a `jwksUrl` that is not an `http(s)` URL without credentials. An `http` issuer (or `jwksUrl`) is allowed (a
Keycloak in the cluster) and **warned about once, at construction**, in a line that names no URL: the keys every token is checked against
would travel in the clear. The intervals above are not in the file: they are security settings (how long a withdrawn key still
verifies), and `Tuning` (a test shortens them) is not `Deserialize`.

## Features

| Feature | Default | Effect |
|---|---|---|
| `testkit` | no | `testkit::TestIdp`: an issuer on `127.0.0.1:<port>` (`start_at(bind, public_host)`: on the address you say and named `http://<public_host>:<port>`, which is what a client in a cluster is configured with; `try_start_at` answers an address it cannot listen on with an `io::Error` instead of a panic) serving its discovery document and its JWKS, with RSA 2048, P-256 and Ed25519 keys made at run time, once per process (twice: one set it publishes, one it does not until `publish_unpublished_keys()`; `withdraw_unpublished_keys()` takes it back), `token_with_roles(audience, subject, roles_claim, roles)` for a good token that holds roles (at a dotted path, nested), `mint(claims, Signing)` for the tokens the cases need (the right ones, and `alg: none`, HS256 with a public key as the secret, a key that is not published, one that signs under a published `kid`, one with no `kid`), `forge(header, claims, signature)` for the headers that must be refused unread, `set_jwks_down`, `set_discovery_down` and fetch counters; and `TestAuthenticator`, a `TestIdp` and an `OidcAuthenticator` for it, which is an `Authenticator` and an `AuthenticatorUnderTest` (`issue` gives a token with the permissions asked, `without_keys` an authenticator whose issuer answers 503). **Since K9b-2 the issuer also serves the sign-in** `aapctl login` is tried against: discovery adds `authorization_endpoint`, `token_endpoint` and `code_challenge_methods_supported: ["S256"]` (and `revocation_endpoint` after `enable_revocation`), and `/authorize`, `/token` and `/revoke` are served (see *The sign-in endpoints of the testkit* below). `testkit::issuer_cli`, the command line of the `test-issuer` example, parsed in the library so that a test covers what it refuses. For this crate's tests and the Platform API's router tests (D7). **No private key is in the repository.** |

## Test tooling: the issuer as a program

`examples/test-issuer.rs` (`required-features = ["testkit"]`; an example, so **nothing ships it**: no image, no chart) is the testkit's issuer as a
process, for the kind end-to-end of the Platform API ([`deploy/operator/tests/e2e/api-e2e.sh`](../../deploy/operator/tests/e2e/README.md), D7b2): the API
pod in a cluster has to fetch an issuer's discovery document and keys, and the script has to get tokens for people who hold chosen permissions.

```sh
cargo build -p aap-auth-oidc --example test-issuer --features testkit --locked
target/debug/examples/test-issuer --bind 0.0.0.0:0 --public-host 172.18.0.1     # the host's address on the docker network of kind
```

| Flag | Default | |
|---|---|---|
| `--bind` | `127.0.0.1:0` | Where the issuer listens (`0.0.0.0:0`: a free port on every interface, which a cluster reaches at the host's address) |
| `--public-host` | `127.0.0.1` | The host of its name, `http://<host>:<port>`: the `iss` of its tokens and the `issuer` of its discovery document |
| `--control` | `127.0.0.1:0` | Where `GET /token?sub=<subject>&roles=<a,b,c>` answers a signed token. **A loopback address only; any other is refused at start**: minting must not be reachable from the cluster |
| `--audience` | `aap-test-api` | The `aud` of its tokens |
| `--roles-claim` | `agentic_roles` | The claim that holds the roles; a dotted path is nested |

Each flag takes the next argument as its value and may be given once. **Exit codes:** `0` served (or `--help`), `1` it could not start (an address it cannot listen on, in use or not this
machine's), `2` a flag or a value it refuses: a flag given twice, an unknown flag or a stray argument, a flag with no value, a `--bind` or `--control` that is not an address and a port, a
`--public-host` that is not a host (a scheme, a port, a path, a user or `999.1.1.1`), a blank `--audience`, an empty part of `--roles-claim`, and a `--control` that is not a loopback address.
All of it is `testkit::issuer_cli::parse` (`tests/issuer_cli.rs`).

It prints `issuer=`, `audience=`, `roles-claim=` and `control=` lines and `ready`, then serves until it is killed. The keys are the testkit's, made when it starts; a token is good for
five minutes. It serves the discovery document and `/jwks`, and **no sign-in route** (`TestIdp::try_start_without_login`: `/authorize`, `/token` and `/revoke` are `404` and discovery names none of them, so what a pod can reach mints nothing and keeps no list that grows with what it is asked); minting is the control port's alone. *Run 2026-10-16* by hand (before K9b-2 added the sign-in endpoints, so `/token` on the issuer's port was then `404` and is now a `POST` endpoint that has no code to exchange): the discovery document names the issuer, the
token's claims are the ones asked for, a missing `sub` is `400`; and, after the review of 2026-10-16, `--control 0.0.0.0:0`, `--bind nope`, `--public-host http://x`, a flag twice and `--frob` exit `2` with a message that names the flag and `--bind 203.0.113.9:0` exits `1` (all by hand, with the built example).

## The sign-in endpoints of the testkit (K9b-2)

`TestIdp` is also an authorization server for the browser sign-in of `aapctl` (`src/testkit/login.rs`): **`GET /authorize`** (a code request with PKCE `S256`), **`POST /token`** (the `authorization_code` and `refresh_token` grants) and **`POST /revoke`**. What it checks of a client, as a real server does: the code is used **once**; `redirect_uri` and `client_id` are those of the authorization request; `S256(code_verifier)` equals the request's `code_challenge` (or the one a test says to expect, `expect_challenge`); a refresh token is rotated (`set_rotation(false)` stops it), and `set_refresh_invalid(true)` makes every refresh answer `invalid_grant`. A test shapes it with `set_login(sub, roles)`, `set_deny(code)`, `set_audience`, `set_expires_in`, `queue_lifetimes` (the `exp` of the next access tokens, negative for one already past its end), `set_token_type`, `set_gives_refresh_token`, `seed_refresh_token`, `enable_revocation(fails)` and `patch_discovery(json)`, and reads `authorize_requests`, `token_grants`, `issued_codes`, `issued_access_tokens`, `issued_refresh_tokens`, `seen_verifiers` and `revoked_tokens` (so a test can look for a secret in an output). `set_padding(access, refresh)` makes the tokens as large as a test says (for a client that must refuse a token it cannot keep). `set_hold_refresh(true)` holds every refresh grant, after `token_grants` counted it, until it is called with `false` (a slow issuer, and an observable moment for a test that needs a client to be waiting on it). `tests/login_endpoints.rs` (14).

**A pod must not be able to mint a token through them.** `TestIdp::start` and `start_at` mount the endpoints on the issuer's public port, because a browser has to reach them, and **`/authorize` does nothing until a test has set a login with `TestIdp::set_login`**, a method of the process that owns the issuer: it answers `403`, issues no code, and `/token` then has no code to exchange. **The `test-issuer` example, whose public port a cluster reaches (D7b2), does not mount them at all** (`TestIdp::try_start_without_login`; since the second review of K9b-2): its discovery names no sign-in endpoint, the three paths are `404`, and the lists the endpoints keep (`grants`, `seen_verifiers`, `revoked`) cannot grow from what a pod asks. Held by `an_issuer_started_without_login_mounts_no_sign_in_route_and_names_none`. Even on an issuer that has the endpoints, with a login set `/authorize` redirects only to `http://127.0.0.1:<port>/…` (not `localhost`, not `https`, not another host, not with a user name), the address no pod reaches as the machine's. Held by `authorize_does_nothing_until_a_login_is_set` and `authorize_redirects_only_to_a_loopback_address_with_a_port_and_a_pkce_request`, the first broken on purpose (a default login) and failing.

## See also

[`aap-ports`](../ports/README.md), [`aap-objects-kubernetes`](../objects-kubernetes/README.md), [`aap-api`](../api/README.md) (the permission constants).

## Kept in the context repository

These sections of this page moved on 2026-12-03 to the private context repository, with the long form of the
architecture:

- What it does
- Tests
- What is left out, and what was decided
- Facts
