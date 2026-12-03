# aapctl: Phase 2: over the Platform API (K9b)

This page is part of [aapctl](../README.md).

## Phase 2: over the Platform API (K9b)

```sh
aapctl login --server https://api.example.com --issuer https://idp.example.com/realms/agents   # once, in a browser
printf '%s\n' "$TOKEN" | aapctl login --token-stdin --server https://api.example.com   # or this, or set AAPCTL_TOKEN
aapctl get agents
aapctl export agent chat > chat.yaml
aapctl apply -f chat.yaml                 # unchanged
aapctl delete agent chat --wait
```

**The token.** From `AAPCTL_TOKEN`, else from the config file: `--config`, else `$XDG_CONFIG_HOME/aapctl/config.yaml`, else
`$HOME/.config/aapctl/config.yaml` (`server`, `accessToken`, `expiresAt`, and from a browser sign-in `issuer`, `clientId`,
`scopes`, `refreshToken` and `tokenSource`). **The token is in a file of mode `0600` and in the
environment, never in an argument** (there is no `--token` flag: `ps` shows arguments), and there is no keyring (none is in
the lockfile; P-031). The file is written whole or not at all (a temporary file made with `create_new`, so a link left at its
name is not followed, and mode `0600`, flushed, renamed over the old one; one that cannot be renamed is removed) in a directory
that is `0700` when it had to be made. **The mode of a directory that already exists is not checked.** **The file is read
safely**: opened once with `O_NOFOLLOW` (a symbolic link at the last component is refused), then the open descriptor is checked
and read: a regular file, owned by the effective user, no group or other permission bit (otherwise exit 2), at most 64 KiB.
**It is not read at all when `AAPCTL_TOKEN` and `--server` are both given**, so a file that leaks does not stop a command that
does not use it (`login` and `logout` need it and still refuse one that leaks). **The saved token goes only to the server it was
saved with**: `--server` naming another (compared by scheme, host, port and path, not by spelling) with the token coming from the
file is exit 2, and says to sign in to that server or set `AAPCTL_TOKEN` (which is the person's own, and goes wherever they point
it). `login --token-stdin` keeps the token exactly as it is (no line break), and refuses an empty one or one longer than 64 KiB
(exit 2) instead of cutting it. **What the stricter read newly refuses** (each has the same way out: give `AAPCTL_TOKEN` and `--server`, which do not read the file at all): `sudo -E aapctl ...` (the effective user is root and the file is the person's: not owned by you); a `0600` file mounted into a container that runs as another uid (not owned by you); and a config file that is a symbolic link (a dotfile manager, a Kubernetes Secret mount), which `O_NOFOLLOW` refuses: give `--config` the real path. A FIFO or another file that is not a regular file is refused at once and never waited for (`O_NONBLOCK`). The check is not loosened. No token is in any stdout, stderr, `--verbose` line or error: `--verbose` prints the method, the path, the
`If-Match` or `If-None-Match` and the status of each request and nothing that holds a credential, and a `reqwest` error is
never printed (it can carry a URL). `--server` overrides the file's server; `http://` is accepted for a loopback address only,
unless `--insecure-http`. The proxy of the environment (`HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`, `NO_PROXY`) is honoured for
every server **except a plain `http://` loopback one, which is never sent through a proxy** (the bearer token would be handed to
a third party in the clear for a server on the same machine; P-031). **Only the network commands read the environment**:
`validate` and `render` read none, open no connection and are tested with a proxy named in the environment (no connection is
made). **What the server says is never printed as a control**: `-o json` prints the answer parsed and written back (**the same
JSON value, not the server's bytes**: pretty-printed, key order and number formatting as `serde_json` writes them) with every
control character (C0, DEL, C1), bidirectional embedding, override and isolate (U+202A to U+202E, U+2066 to U+2069), mark (U+061C,
U+200E, U+200F) and line or paragraph separator (U+2028, U+2029) as a `\uXXXX` escape. U+200C and U+200D are never touched
(Persian, Indic scripts and emoji need them). The other outputs and every one-line message replace those with a space, except that
`-o yaml` strings keep line feeds, tabs and the three marks (Arabic and Hebrew text holds them); two keys of a YAML object that
differ only by a replaced character are refused (exit 5, use `-o json`) and not merged. **`export` prints the API's text as it
is** and refuses (**exit 1**, the content is refused; nothing printed; the message says which kind of character it found, never
the text) a text that holds a control character other than a line feed and a tab, or a bidirectional embedding, override or isolate:
`aapctl get agent <name> -o json` shows it with those escaped. The marks LRM, RLM and ALM pass through `export`.

**What `apply` does.** The API takes **forms**, not custom resources: on a create it fills the deployment's part (the store,
the security context, the network peers) from its own defaults and on a replace it keeps the object's. So `apply` reads each
document as the dashboard reads an object (`aap_forms::load_agent`, the model and tool server forms' `load`), and:

1. **Judges the files whole before the first request.** An object no form says (`scaling`, an inline model, a token instead of
   a GitHub App...) is **exit 1 with one line per field** (`AgentService spec.scaling.workers: …`), as the dashboard refuses
   it; a label other than the dashboard's, **any** annotation (the API writes none), a `metadata` member the API does not write
   and a namespace that is not `/v1/info`'s (every document, the service and its config alike, must say the API's namespace or
   none, and agree) are refused too, **exit 2**, naming the key and never its value, since the API would drop them without a
   word. Each `AgentService` is paired with the `AgentConfig` its `configRef` names (a missing half, or two services for one
   config, is exit 2). `export` leaves out the labels and annotations `apply` refuses (the labels the API did not write and every
   annotation; it says which on stderr), so an export is read back as `unchanged`. `apply` also refuses `metadata` members other than
   the name, the namespace and labels (`uid`, `resourceVersion`...), but **the API's export is a whitelist that holds only the
   name, the namespace, labels and annotations**, so an export never holds one and there is nothing more to leave out.
2. **Writes in the order models, tool servers, agents**, whatever the order of the files, so a referent exists before what
   names it, and **stops at the first object the API refuses** (nothing after it is sent; what came before stays written, each
   line says what it did, and the failure says how many were applied before it and names them).
3. **Reads each object first.** `404`: a create. For an agent it first compares the file's deployment part with
   `/v1/info`'s defaults for that name: a difference is **exit 1, naming the field** (the server would write its defaults, not
   the file's); equal, it sends `PUT` with `If-None-Match: *`. A `409 already-exists` is **exit 3 and never turned into a
   replace**. `200`: a GitOps-owned or deleting object is exit 3, one no form says is exit 1, and a **deployment part that
   differs is exit 1** (a replace never moves it). A form equal to the file's is `unchanged` and **nothing is written** (so
   `apply` is idempotent and causes no status churn); otherwise `PUT` with `If-Match` set to the tag just read. **Before it
   compares anything it checks that it reads the server's form whole**: the form is parsed into this binary's type, written
   back and compared with what the server sent (key order and `null` against absent aside). A member this release does not know,
   or one an older server did not send, is **exit 5** naming the member as a dotted path from the answer's root (`the answer at representation.form.form.suspend is not what this
   aapctl reads and writes back`; for a member of a type that refuses an unknown or a missing one, serde names the member and not
   its place, so an unknown member is looked for in the answer and a missing one is put under the form that failed to read, such
   as `representation.form.title`), "use the
   `aapctl` of the server's release", and nothing of that object is written (a write from it would reset a field it does not
   know, or compare against a default it made up). `/v1/info`'s `defaults` are checked the same way. A create that needs
   `/v1/info` and is refused it says which object cannot be created and why (it needs `platform:agents.read`).
4. **Retries a `412` only when it was the operator.** An agent's tag moves whenever the operator writes its status, so a `412`
   is not always a person's edit: `apply` reads again and, if the form and the deployment are what it read the first time,
   writes again (at most three writes); otherwise exit 3, `changed on the server since it was read`.
5. **`--if-match <etag>`** (one object) changes **only the tag the write carries**: the object is still read and every check
   above is still made (a deployment part that differs is refused, an object that is unchanged is not written), and a stale tag
   is a plain `412` (exit 3), never retried. **`--dry-run`** reads the files, prints the forms as JSON and stops: **no request
   at all**, no token (it cannot compare the deployment part without the server, and says so).

A delete reads the object, deletes with the tag it read and retries a `412` the same way (the object's form must be what was
read). `204` prints `deleted`; `202` prints `deleting: the operator is still releasing what it ran` and what an orphan is: the
API deletes the agent's `AgentConfig` only when the operator has let the service go, and waits 5 s for that, so when the
operator takes longer the `AgentConfig` stays behind as an **orphan**, which **the next create of the name takes over** and
which the Platform API has no route to list or delete (`crates/objects-kubernetes/README.md`, "delete_agent"; §60a). `--wait`
then reads every two seconds until `404` (`--timeout`, default 120 s; exit 5 when it runs out). **No read outlasts the wait**:
each is cut to the time left, so the command ends within `--timeout` and a little over, and a read that fails for a reason
waiting can change (unreachable, `5xx`) does not end it early (`401`, `403` and other `4xx` do).

**Not built:** `export` of models and tool servers (P-033: the API has no YAML route for them), a keyring, a device flow.
