# aapctl: login in the browser, and the refresh token (K9b-2)

This page is part of [aapctl](../README.md).

## `login` in the browser, and the refresh token (K9b-2)

```sh
aapctl login --server https://api.example.com --issuer https://idp.example.com/realms/agents
aapctl login ... --client-id aapctl --scope openid --scope offline_access --no-browser --timeout 120
```

OAuth 2.0 **authorization code with PKCE** (`S256`) for a **public client** (no secret) on a **loopback redirect**,
`http://127.0.0.1:<port>/callback`, as RFC 8252 describes for a desktop app. What it needs of the realm: a **public client** named
as `--client-id` (default `aapctl`) with the standard flow, **PKCE `S256` required**, the redirect `http://127.0.0.1/*`, and **an
audience mapper** that puts the Platform API's audience in its access tokens (P-030; without it the API answers `401` and the message
says the audience is the likeliest cause, and nothing is kept). Requiring PKCE protects the code if it leaks on its way to the listener; **it does not stop the injection of a code bound to a leaked challenge** (see *What a local user and a web page can still do*).

**What is printed, and what the browser is given.** With a browser (the default) the opener (`xdg-open`, `open` or `rundll32`) is
given **`http://127.0.0.1:<port>/start/<ticket>`**, 32 random bytes; the listener answers a request for it with a `302` to the
issuer. The authorization URL holds the `state` and the challenge, so it is **never an argument of a process** (`ps` shows arguments
to every user of the machine). **That is all the ticket does**: it keeps the URL out of the process list. On Linux the **listener
serves only your own processes**: it reads `/proc/net/tcp` for the owner of each client socket and answers another user's with a
`403` ("this sign-in belongs to another user of this machine") that counts for nothing (not toward the bound, not against the
ticket); one note on standard error says it happened, once. So another user of the machine can neither use the link nor deliver a
callback, and a second request for the link from your own processes (a prefetch, a second click) is answered like the first. **Where
the listener cannot check** (not Linux, a restricted `/proc`) `login` says so ("this system does not let aapctl check who connects
to the sign-in listener: on a machine shared with other users, use --no-browser"); the ticket is then the only protection, it only
wins a race against your own browser, a second use of it ends the sign-in (exit 4, "the sign-in link was opened twice") and the link
is **not printed** (you are told "Opening the browser. If no browser opens, run again with --no-browser"). With **`--no-browser`**
nothing is opened, there is no `/start` route and **the authorization URL is printed** on standard error: it is your terminal. Open
it in a browser on the same machine.

| Flag | Meaning |
|---|---|
| `--server` | The Platform API. Required the first time, then the file's |
| `--issuer` | The OpenID Connect issuer, `https://host/realms/name` (no query or fragment). Required the first time, then the file's; **the flag wins over the file**. Its discovery document must name this **exact** issuer (a trailing slash is a different one, and the message says so), name an `authorization_endpoint` and a `token_endpoint` on the issuer's own terms (`https` for an `https` issuer, a loopback address for a loopback `http` one) and, if it lists `code_challenge_methods_supported`, include `S256` (a document with no list gets a note: the sign-in goes on, protected only if the issuer honours PKCE) |
| `--client-id` | The public client. The file's, else `aapctl` |
| `--scope` | Repeatable, at most 32. The file's, else `openid`. **`offline_access` is not asked unless you pass it** (P-036): a refresh token that outlives the session is a larger credential, and it is yours to choose; without one, a sign-in lasts as long as the access token |
| `--no-browser` | Do not open a browser, and print the authorization URL |
| `--force` | A configuration file that is not `aapctl`'s (too large, not YAML, keys of another tool) is moved aside to `<file>.unusable-<unix seconds>` and the sign-in goes on; without it such a file is never changed (exit 2). Nothing is deleted |
| `--timeout` | Seconds to wait for the browser, 1 to 3600, default 300. No sign-in in time is exit 4, and nothing is saved |

**What it does.** Discovers the issuer (no redirect followed, answers capped, `https` unless loopback, **never a proxy for a plain
`http` loopback host**); makes a verifier (32 bytes from the operating system, base64url, 43 characters), its S256 challenge, a
`state` (32 random bytes, compared whole and in constant time) and the ticket; binds **`127.0.0.1` on a free port before it builds
the URL** (never `localhost`, never a wider address); waits for the browser. The listener answers `GET /callback` with the right
`state` (and, with a browser, `GET /start/<ticket>`); anything else is a `400` and does not end the wait. **What counts toward the
bound of 64**: a request whose head was read (at most 8 KiB, no body, within two seconds); the 65th ends the sign-in (exit 4). A
connection that sends nothing is closed after two seconds and counts for nothing (64 are served at once; the next waits for a free place, so the person's own callback is not dropped). The
callback is refused when `state`, `code`, `error` or `iss` is given twice, when `iss` is not the discovered issuer (RFC 9207 §2.4 "Validating the Issuer Identifier", *verified 2026-11-15* at <https://www.rfc-editor.org/rfc/rfc9207.txt>),
when the issuer said it sends `iss` and it is missing, and when the `code` has a space in it (a `+` the provider did not encode: a note
says so). The listener is closed before the code is exchanged. The page is plain text ("Signed in. You can close this tab." or
"Sign-in failed (`<code>`). Return to the terminal."), with `Cache-Control: no-store` and `Referrer-Policy: no-referrer`, and never
holds the code, the state or a token. It then `POST`s the code and the verifier to the token endpoint (a token over 16 KiB is
refused), and **asks the Platform API (`GET /v1/me`) whether the access token is good: one the API refuses is not kept, and the
refresh token that came with it is revoked, once** (exit 4). **The ID token is not read.** It prints
`Signed in to <server> as <subject>; permissions: …`, where the subject is the token's `sub` claim (read, not checked: the API has
just accepted the token and `/v1/me` has no subject), so a swap of accounts is visible; `whoami` prints it too. What is kept is in
the file above; the refresh token is **bound to its issuer** and is sent to the token endpoint discovered from the saved `issuer`
(**discovery is fetched again on every refresh, so the issuer decides where the refresh token goes**), as the saved `clientId`, and
only after the check that the saved token is for the server. A second `login`, or `login --token-stdin`, over a saved refresh token
does **not** revoke the old one: RFC 7009 §2.1 lets a server end every token of the same grant, and a second sign-in in a browser
that still has its session at the issuer may share it, so revoking could end the new token (*unverified* against Keycloak). A replaced
refresh token lives until it expires or the session ends; revocation stays on `logout` and for a token the API refused.

**Refresh.** Before a command that uses the file's token, if `expiresAt` is within 30 s of now (or past) and a refresh token is held,
the lock is taken, the file is read again under it, and the token is used once: a rotated refresh token replaces the old one, an
answer without one keeps the old, `invalid_grant` forgets the refresh token and says to sign in again (exit 4). Any other failure
leaves the file **as it was**; **a token that has not expired yet is used as it is** (a note says the refresh failed), one that has
expired is exit 5. A `401` on a file token whose refresh has not been tried in this command (the one before the call counts) is
answered with **one refresh and one retry** of that request (**one refresh attempt per command, whatever its outcome**: a refresh that timed out may have been processed, so a `401` after it is the answer and the old refresh token is not spent twice) (a `401` is refused before any handler, so it wrote nothing; a request
that succeeded is never repeated), and never with a second refresh; **a `403` is never answered with a refresh**. `AAPCTL_TOKEN` is
never refreshed and never written to the file. **The lock** is an advisory `flock` on `<config>.lock` (mode `0600`, never removed,
opened without following a link) around every read-compare-write: a refresh, `logout` and both logins wait for it for 2 s. **The refresh holds it while the issuer is asked, on purpose** (a rotating refresh token must be spent once): while one command refreshes against a slow issuer, `login` and `logout` in another terminal stop after 2 s with exit 5 and "try again", and change nothing. A second
`aapctl` that finds the first one's refreshed token under the lock uses it, so a rotating refresh token is spent once. A refresh
that cannot get the lock goes on with a token that has not expired; `login` and `logout` fail with exit 5 and change nothing. *Where
there is no `flock` (not Unix) nothing is locked and the write is only made if the file still holds what the process read, a check
and a rename that two processes can interleave: the loss is one sign-in.* `login --token-stdin` has no refresh token and forgets that
of an earlier sign-in.

**A file that is yours and no use** (too large, not YAML, or **a mapping with keys that are not `aapctl`'s**: a kubeconfig, a
private key that parses, notes) is **never deleted and never overwritten**: every command exits 2 and says what it looks like in one
clause (never what it holds), and `login` and `logout` say that **`--force` moves it aside**. With `--force` they rename it to
`<config>.unusable-<unix seconds>` (same directory, same mode; refused if that name exists) and go on; nothing is ever unlinked.
`logout` reads the file again after it has the lock and acts on what it reads then. What `aapctl` writes it reads back: a file over
64 KiB is never written, and a token is at most 16 KiB wherever it comes in (`AAPCTL_TOKEN`, `--token-stdin`, the issuer's answer). A
file that fails the owner, mode, link or type checks is refused by every command, `--force` included.

**`logout`** forgets both tokens (the server, issuer and client stay; a file with only a refresh token is signed out too) and then,
if the issuer lists a usable `revocation_endpoint`, asks it once to revoke the refresh token (5 s to connect, 10 s in all); a failure
is a note on standard error and exit 0, and an endpoint that fails the rules above is the note "not revoked: the issuer's revocation
endpoint cannot be used". **The access token is not revoked: it stays valid until it expires.** A `aapctl` of K9b-1 that reads a
file written by this one forgets the refresh token on `logout` without revoking it. **`whoami`** says who the token is, how it was
obtained (`AAPCTL_TOKEN`, signed in with `aapctl login`, pasted with `--token-stdin`) and whether a refresh token is held, and never
any part of one.

**Nothing secret is printed**: not the code, the verifier, the access token or the refresh token, in any output, `--verbose` line,
error or argument; the `state` is in the authorization URL printed under `--no-browser` and nowhere else, and the one thing in an
argument is the ticket. `--verbose` prints the issuer's host and the status of each request, never a path, a query or a body.

**Exit codes of the sign-in** (the table above): **4** when the person did not sign in (a timeout, the issuer's `error=`, too many
requests on the port, the link opened twice, a code the token endpoint refuses, a token the API refuses, a refresh token that is no
longer good); **5** when the issuer cannot be reached, answers `5xx`, or answers what it should not (a discovery document for another
issuer, no `S256`, an endpoint that is not on its terms, a token type that is not `Bearer`, an `expires_in` out of range, a token
over 16 KiB), or an expired token could not be refreshed; **2** for an issuer, a scope or a client id that cannot be used, or no
issuer or server.
