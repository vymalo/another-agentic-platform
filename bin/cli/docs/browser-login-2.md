# aapctl: login in the browser, and the refresh token (K9b-2) (continued)

This page is part of [aapctl](../README.md).

## `login` in the browser, and the refresh token (K9b-2) (continued)

**What a local user and a web page can still do.** On Linux, **another user of the machine can do nothing with the sign-in**: the
listener answers only connections owned by your uid, so they can neither use the link nor deliver a callback of their own (the attack
this closes: read the link from `ps`, request it first, sign in at the issuer in their own browser, and have the redirect reach your
listener with the right `state` before your browser started; PKCE does not stop it, because the code is bound to the challenge they
read, which is yours). **Where that check is off** (a note says so) the ticket only wins a race against your own browser, and a user
who wins it makes the sign-in fail or, worse, succeed as them: **use `--no-browser` on a machine shared with other users**. Requiring
PKCE `S256` at the Keycloak client is still asked for (it protects the code if it leaks), but **it does not stop the injection of a
code bound to a leaked challenge**. **A process that runs as you is not defended against**: it can read the token file anyway. A page
in your browser can send requests to `127.0.0.1:<port>`, as your uid: it can use up the bound of 64 requests (a denial, and you are
told); it cannot learn the ticket. The uid check was proven on this kernel (Linux 6.18, a container); other kernels, containers with
user namespaces (the table is per network namespace) and macOS and Windows are *unverified*.

**This is not a device flow** (P-032): `--no-browser` prints the URL for a browser on the same machine (a container, or `ssh` with
the port forwarded), because the redirect is a loopback address. A machine with no browser uses `--token-stdin` or `AAPCTL_TOKEN`
and has no refresh token.

**Tests** (`tests/signin.rs`, 68; the issuer is the testkit's `TestIdp` of `aap-auth-oidc`, the test is the browser, and a fake
`xdg-open` first on `PATH` records its argument): the link and the ticket, who the token is, sizes, PKCE and `iss`, endpoints and
redirects, revocation, the refresh in every case above, the lock between two processes, the listener, the file's mode and content,
the page and its headers with nothing reflected, the proxy, and that nothing secret is on any stream (`assert_no_secrets` also
looks in the authorization URL for everything but the state; `assert_no_ticket` holds the ticket to the link line). **Which tests run under which
user:** the two that stand for another user of the machine (`another_user_can_neither_use_the_link_nor_inject_a_callback`,
`what_another_user_sends_counts_for_nothing_and_every_route_is_refused`) connect as uid 65534 (`setpriv --reuid=65534 --regid=65534
--clear-groups curl`) and **need root**; as anyone else they print `skipped: ... needs root` and pass. Everything else, a normal sign-in with
the uid check on among it, runs as either, and the whole file passes as uid 65534 on test binaries copied to a 755 directory.
`AAPCTL_PEER_CHECK=off` (test tooling, read in every build, with the same notes as a system that cannot check) turns the check off for
the tests of that mode. RFC 9207 §2.4 "Validating the Issuer Identifier" is *verified 2026-11-15* at <https://www.rfc-editor.org/rfc/rfc9207.txt>. **Unverified:** a real Keycloak, a real browser, and the opener of
each OS (`open`, `rundll32`: only a fake `xdg-open` was run).

## How `render` shares the operator's code

`render` calls `aap_runtime_kubernetes::render(&id, &spec)` on the `RuntimeSpec` that `aap_domain::resolve` made: the function
the provider applies from, and the one its golden files (`crates/runtime-kubernetes/tests/golden/`) are made with. It
prints the same documents, in the same order, as `Rendered::documents`. A reference to a Secret is a reference in the
output, as it is in the operator's objects: no `Secret` is rendered and no value is printed (tests render every example and
feed both commands values that look like secrets).

**It does not print the store's objects.** The operator's `StoreProvisioner` (`aap-store-cnpg`) makes a CloudNativePG
`Cluster` for a service that asks for one; that is a second seam (AD-020), a different crate, applied through the dynamic API,
and the provider's goldens do not hold it. `render` prints the runtime's objects, which is what the goldens hold. A service
with `store.postgres.cnpg` therefore renders no `Cluster`.

## Limits

* **Only an API server evaluates CEL rules, the schema's bounds and admission policies**, and offline means there is none.
  `aapctl` does not evaluate the CEL rules of the CRDs, does not read the CRDs' schema (the length of a title, how many headers
  a provider lists, the audience's rules) and runs no admission policy. Fifteen of the invalid examples are refused by an API
  server only: `audience-*`, `extra-body-too-many`, `mcp-servers-too-many`, `model-endpoint-models-too-many`,
  `model-endpoint-title-*`, `tool-provider-headers-too-many`, `tool-provider-title-*`, `tool-provider-tools-too-many`,
  `tool-provider-url-too-long` (the list `crates/domain/tests/validate.rs` keeps, and `bin/cli/tests/cli.rs` asserts the CLI
  accepts them). The other invalid examples are refused, by `aap-domain`, which repeats the shape rules the CEL states.
* **No cluster defaults**: nothing is read from the cluster, so a settings value is the flag's (an operator that runs with a
  different `--default-agent-image` renders differently), and a referent that lives in the cluster and not in the
  documents is missing.
* **The types accept unknown fields** (they have no `deny_unknown_fields`), so `aapctl` finds them by writing each object
  back through its type (see *The issue line*). The API server's structural schema is stricter still (types, enumerations,
  bounds), and serde gives a type error no path. A second schema is not kept here.
* **No `status`.** What the operator wrote is on the cluster; a `status` in an input is ignored.

## Tests

`tests/hardening.rs` (31 tests, the review of 2026-11-15) uses the same harness and a scripted server (`tests/remote/stub.rs`).
The server covers what the router never says: a `503`, a form of another release, an escape sequence, a server that never answers.
The tests hold:

- `--if-match`, namespaces, version skew and the token bound to its server;
- no proxy for plain-http loopback (a listener named by `HTTP_PROXY` counts its connections);
- annotations and labels and the export round trip;
- the terminal, two services for one config, the file and the token;
- a refused object that stops the apply, the bounded retry and a dry run that makes no request;
- `delete --wait`, the exit codes and the words.

`config.rs` and `skew.rs` have unit tests (the safe read, the temporary file, the round trip).

**Which test runs under which user.** Root reads any file, so the mode refusal is only a test as a user that is not root. Run the
built test binaries with `setpriv --reuid=65534 --regid=65534 --clear-groups`. These tests need it:

- `a_config_file_others_can_read_is_refused`;
- `a_config_file_that_leaks_does_not_stop_a_command_that_does_not_use_it`;
- the unit test of the safe read.

The test of "not owned by you" (`a_config_file_is_not_followed_through_a_link_and_must_be_ours`) is the reverse. It runs **only as
root**, the only user that may give a file away, and does nothing otherwise. The link, FIFO and token tests run as either.

`tests/remote.rs` (29 tests) runs the built binary against **the real router** (`aap_platform_api::router`) over the `Memory`
ports on `127.0.0.1:0`. The child's proxy variables are removed and `NO_PROXY` is set. The tests:

- `get_lists_and_reads`;
- `apply_creates_then_unchanged`, `apply_replaces`, `apply_stale_if_match` and `apply_retry_on_status_only_change`;
- `apply_does_not_retry_when_the_object_changed` (a store that runs a closure between the client's read and its write);
- `apply_yaml_only_refused`, `apply_deployment_differs` and `apply_gitops_refused`;
- `create_race_already_exists`, `forbidden_named` and `secret_needs_pick`;
- `delete_if_match` and `delete_wait_*`;
- `export_apply_round_trip`, `dry_run_offline` and `login_*`;
- `no_token_anywhere`: no command's stdout, stderr or `--verbose` output holds a 16-character window of the token. The file is
  `0600`, and a `0644` one is exit 2;
- and the rest.

`client_calls_are_documented` is in `crates/platform-client`. Two rules were broken on purpose, and a test failed each time:

- `409 already-exists` turned into a replace (`create_race_already_exists`);
- the comparison of the deployment part removed (`apply_deployment_differs`).

Step 6b of `cargo xtask cluster api-e2e` drives the deployed API with `aapctl`. As a shell script it passed in CI: run 43706119020,
job `api-e2e` 132788532913, at `970afa0` (*verified 2026-11-15* in the job's log).

`tests/cli.rs` and `tests/review.rs` run the built binary, with helpers in `tests/common/`. `render_matches_runtime_golden`
holds `render` byte for byte (after the leading comment) to the provider's goldens for `coder`, `chat` and, with the operator
chart's run-pod settings, `coder-run-pods` (the `coder-split` golden is a mutated example and is not asked). The rest: every
valid example accepted, every invalid example refused or, for the fifteen, accepted by name; the whole-document unknown fields;
nulls; duplicate keys; the settings; directories; the line's shape; namespaces; deployment settings; several services in one
render; what no service reaches; secrets; a BOM, CRLF and an empty file. No cluster is needed. **Keep this README current in
the change that changes a flag, an exit code or a limit.**

## Dependencies

`aap-cli` depends on these crates of this workspace: `aap-api`, `aap-domain`, `aap-forms`, `aap-ports`, `aap-platform-client` and
`aap-runtime-kubernetes` (for `render`, and its `owner_handle`). The runtime crate brings `kube` with it; the binary never makes a client.

It also uses `rustix` (`geteuid` and `O_NOFOLLOW` for the safe read of the 0600 file, without `unsafe`). It is already in the lockfile
through `tempfile`, so there is no new package. It also uses `base64` (to read a token's `exp` for display), `clap`, `serde`, `serde_json` and `serde_yaml` (`serde_yaml_ng`), which the
workspace already has. `tokio` runs `current_thread` with timers: each network command blocks on one runtime, so `run` stays synchronous.

The client brings `reqwest` 0.13 with rustls on the process-default aws-lc-rs provider, as the rest of the workspace. `deny.toml` bans `ring`.

`docker/operator/Dockerfile` and `docker/api/Dockerfile` copy `bin` and `crates` whole. So the cook layer of **both images also
depends on `bin/cli/Cargo.toml` and `crates/platform-client/Cargo.toml`**. A change to them, or to the workspace's member list,
invalidates the cached dependency layer of both. Neither image builds `aapctl` itself.

## `--encoding json|cbor` (AD-062)

Every network command takes `--encoding` (env `AAPCTL_ENCODING`, default `json`): `cbor` sends and asks for `application/cbor`; outputs are unchanged. The token, redirect and proxy rules are unchanged.
