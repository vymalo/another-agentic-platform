# aapctl

The platform's command line. **Phase 1 is offline** (`validate`, `render`): it needs no cluster and no network, reads no
environment and no Secret. **Phase 2 (K9b) talks to the Platform API** (`get`, `apply`, `delete`, `export`, `whoami`,
`logout`, and `login`, in a browser or with `--token-stdin`) and holds no right the API does not give the person. Design:
[§60b](../../docs/architecture/README.md), decisions
[P-028](../../docs/architecture/09-architecture-decisions.md) and P-030 to P-036. `aapctl` ships in no image: a release's four binaries are
its assets, signed and attested ([install](../../docs/guides/install-aapctl.md), [AD-071](../../docs/architecture/09-architecture-decisions.md)).

```sh
brew install --formula vymalo/tap/aapctl      # macOS or Linux, from the release
cargo run -q -p aap-cli -- validate -f examples/coder.yaml   # or from this checkout
cargo run -q -p aap-cli -- render -f examples/ --default-agent-image ghcr.io/example/coder:sha-1234567
```

## Commands

| Command | What |
|---|---|
| `aapctl validate -f <file\|dir\|->...` | Judge the documents as the operator does. One line per issue on stderr. Nothing on stdout |
| `aapctl render -f <file\|dir\|->...` | Print the objects the operator would apply for each `AgentService`, as a YAML stream on stdout. Each service starts with a comment line that holds its digest. Prints nothing when anything is invalid |
| `aapctl get agents\|models\|tool-servers\|environments\|security-profiles\|tool-universes\|policies\|routes [name]` | List, or read one: a table, or `-o json` (the API's body), `-o yaml`, `-o etag` (the tag of one object) |
| `aapctl get revisions <agent> [revision]` | The revisions the operator wrote for an agent, newest first, with `Reproducible`; or one. Read only: `delete revisions` is refused (exit 2) |
| `aapctl apply -f <file\|dir\|->...` | Create or replace through the API: the shared objects, then agents, then routes. See *Phase 2* |
| `aapctl delete agent\|model\|tool-server\|environment\|security-profile\|tool-universe\|policy\|route <name>` | `If-Match` the tag just read. `--wait` polls until an agent is gone (`--timeout`, default 120 s) |
| `aapctl export agent <name>` | What `GET /v1/agents/{name}/yaml` serves, unchanged: `apply` reads it back as `unchanged` |
| `aapctl whoami` | The server, the permissions of the token (`GET /v1/me`) and when it expires |
| `aapctl login --token-stdin` | Read an access token from standard input (at most 16 KiB), ask the server, and keep it in the config file. Plain `login` is the browser sign-in below |
| `aapctl logout [--force]` | Forget the kept tokens, keep the server. A file that is not aapctl's is never deleted: `--force` moves it aside to `<file>.unusable-<time>` |
| `aapctl version`, `aapctl --help` | |

The documents are `AgentService`, `AgentConfig`, `ModelEndpoint`, `ToolProvider`, `AgentEnvironment`, `SecurityProfile`, `ToolUniverse`, `AccessPolicy` and `AgentRoute` of `agents.vymalo.com/v1alpha1`. The call is `aap_domain::resolve`, which runs `validate`, as the operator's controller does. It judges each service with the config its `configRef` names and the shared objects that config names, **in the same namespace**, among the documents given. A config, a model endpoint or a tool provider that no service reaches is judged on its own
(`validate_config`, `validate_endpoint`, `validate_provider`). An environment, a security profile, a tool universe, an access policy and a route are always judged on their own. The CLI does not look for a route's agent. The CLI does not read a schema or run CEL, so `src/reuse.rs` says their bounds again in Rust. The CLI resolves a config's `environmentRef`, `securityRef` and `toolUniverseRef`, and a service's policy, with the objects among the documents. It reads the universes a universe extends too.

## What is read

`-f` takes files, directories and `-` for standard input. It repeats, and takes several values. Multi-document files are read
whole; a BOM, CRLF line ends and empty documents are fine.

| Input | What happens |
|---|---|
| A path given twice, or a file reached by two paths | Read **once** (the canonical path decides); standard input given twice is read once |
| A directory | Its `*.yaml` and `*.yml` files, **in any case** (`A.YAML`), not below it, in name order. An entry with such a name that is not a regular file (a broken symlink, a directory) is **one stderr note** (`<path>: skipped: not a regular file …`) |
| A document of **another group** in a directory (a `Deployment`, a `kustomization.yaml`, a document with no `apiVersion`, a list or a scalar) | **Skipped**, with one stderr note per file: `<file>: skipped: not an agents.vymalo.com object …` |
| A document of the group `agents.vymalo.com` that is not `v1alpha1`, or of a kind that is not one of the four | Exit **2**, in a directory too |
| A foreign document in a file **named** with `-f`, or on standard input | Exit **2**, and the message says what it was (`a Deployment of apps/v1`, `a list (a YAML sequence)`, `a scalar`) |
| Two objects of one kind, namespace and name | Exit **2**: `Kind/name appears twice`. The same name in two namespaces is two objects |
| A **key given twice** in one mapping | Exit **2**, naming the file, the document and the key (it cannot be attributed to an object: the document did not parse) |
| A **`null`** | Absent, as an API server reads it (`access: null` is no `access`); stripped before the object is typed. A null in a list is kept |
| **`status`** | Ignored: the operator writes it, and nothing in an input is read |
| Nothing at all (`---` alone, an empty directory) | Exit **2**, `nothing to read` |

## The issue line

```text
<file>: <Kind>/<name>: <field>: <message>
```

* `<file>` is the path as given (a file of a directory is `dir/name.yaml`), or `<stdin>`.
* `<Kind>/<name>` is the object the issue is about: the `ModelEndpoint` of a bad address is that object's line, and not the
  service's that names it. When the documents hold **more than one namespace** it is `<Kind>/<namespace>/<name>`; with one it
  is not repeated.
* `<field>` is the path inside the object (`spec.model.baseUrl`, `spec.access.allowFrom[0].namespaceSelectr`): `aap-domain`'s
  `AgentConfig spec.x` with the kind (and for a shared object its name) taken off, since the line holds them.
* A document a type cannot read has no path (serde gives none): `<file>: <Kind>/<name>: cannot be read: <what serde says>`.
  The quote of a **value** that serde repeats (`invalid type: string "…"`) is cut, so a secret written where a reference
  belongs is not printed (`validate` and `render` both).
* A message that tells the operator's person to set an environment variable ends with the flag of this command
  (`(aapctl: --default-agent-image)`; the same for `--run-pods-file`, `--cache-allowed-claims`, `--max-access-tier`). The
  domain's own message, which the operator logs, is not changed.
* `warning: ` precedes a line that `--allow-missing-refs` let through.

An **unknown field** is `<field>: unknown field: …`, for `metadata`, `spec` and the top of the document (only `apiVersion`,
`kind`, `metadata`, `spec` and `status` are known), in lists too. The types are `aap-api`'s and `ObjectMeta`'s: the object is
written back through its type and what was lost is unknown.

### Flags

| Flag | Of | Default |
|---|---|---|
| `--allow-missing-refs` | `validate` | off: a referent that is not among the documents (a config, a model endpoint, a tool provider) is an issue, in the operator's words (`ModelEndpoint "x" was not found in namespace …`). On: a `warning:` line on stderr, and exit 0 if nothing else is wrong |
| `--default-agent-image <ref>` | both | none, as the operator's file key `defaults.agentImage` (was `--default-agent-image`; aapctl keeps the flag): a config that names no image is then an issue. Blank is none; white space inside is exit 2, as the operator refuses to start with it |
| `--run-pods-file <file>` | both | none: a config that asks for run pods is an issue. The file is a `runPods` block as the operator reads it (since ANR-962 that block lives in the operator's one configuration file; `aapctl` keeps its own flag), checked as the operator checks it (a blank path is none; a file that does not parse or fails its checks is exit 2) |
| `--activity-file <file>` | both | none: no agent gets an activity listener, as an operator whose `activity.enabled` is off. The file is the operator's `activity` block (ANR-1030b): `enabled`, `port` (8081), `agentTokensSecret` and `operatorPod` are read, `token` and `timeoutSecs` ignored, and the operator's own constructor judges it (port 8080 or below 1024, an empty selector and a missing part are exit 2). Without it a service with `scaling.idleTimeout` renders with no listener, port or rule for it |
| `--max-access-tier <tier>` | both | `auto` (`plan`, `edits`, `auto`, `bypass`) |
| `--cache-allowed-claims a,b` | both | none: no agent may have a cache |
| `--owner-uid <uid>` | `render` | `00000000-0000-0000-0000-000000000000`. Empty or blank is exit 2: an object with no owner is one the operator never applies |

The flags carry the settings of the operator's configuration file (`defaults.agentImage`, `defaults.maxAccessTier`, `defaults.cacheAllowedClaims`, `runPods`) with the operator's defaults; aapctl does not read that file. **The environment is not read** (the operator once read `DEFAULT_AGENT_IMAGE` and the like): the same files give the same answer on every machine.

`--owner-uid`: the objects are not applied, so no service has a uid, and the owner reference of each object names this one.
It is a placeholder; the goldens of `aap-runtime-kubernetes` use `0b1f3c5e-1111-4222-8333-444455556666`, which is how the
test holds `render` equal to them.

## Exit codes

| Code | When |
|---|---|
| 0 | Everything is valid (and, for `render`, the objects were printed); for the network commands, success (`unchanged` is one) |
| 1 | An issue was found: invalid objects, a missing referent (without `--allow-missing-refs`), a document a type cannot read, a field its type does not have. For the network commands: the API or a local check refused the content (`422`, `409 yaml-only`, `breaks-agents`, `referenced`, an object no form says, a deployment part that differs, an export that holds a character a file of YAML must not print), a `404`, and any other `4xx` |
| 2 | A usage or read error: a bad flag or none, a path that cannot be read, a file that is not YAML or has a key twice, a document that is not ours where it was named, a document of our group that is not `v1alpha1` or not one of the four kinds, an object with no name, two objects of one kind, namespace and name, nothing to read, a bad settings file or value. For the network commands also: a service with no config or two services for one, a label, an annotation or a namespace the API cannot keep, no server, a config file others can read (or a link, or not yours), a saved token for another server, a token that is empty, too long or has white space in it, an address that is not usable, `--if-match` with several objects |
| 3 | Stale or conflict: `412`, `409 already-exists`, `managed-by-gitops`, `deleting`, `conflict`, or an object that changed since it was read |
| 4 | Not allowed: no token, `401`, `403` (the message names the permission). The sign-in: the person did not sign in (a timeout, the issuer's `error=`, more than 64 requests on the port, **the sign-in link opened twice**), a refused code, a token the API refuses, a refresh token that is no longer good |
| 5 | Unreachable, `5xx`, an answer that is not the API's or that this release of `aapctl` does not read whole (**version skew**: the message names the member, never its value, and says to use the `aapctl` of the server's release), or a `--wait` that ran out; a saved token that has expired and could not be refreshed; `login` or `logout` that could not take the file's lock in 2 s |

A `401` also says that the token was refused or has expired and to sign in again. Everything else is on stderr, with no colour and no progress output. A network failure is one line,
`aapctl: <what>: <status> <problem type>: <detail>` (`agent/chat: 412 stale: …`), then one indented line per field of the
problem's `errors` or `reasons`.

## Further sections

These sections are on pages of their own:

- [Phase 2: over the Platform API (K9b)](docs/platform-api.md#phase-2-over-the-platform-api-k9b)
- [`login` in the browser, and the refresh token (K9b-2)](docs/browser-login.md#login-in-the-browser-and-the-refresh-token-k9b-2)
- [How `render` shares the operator's code](docs/browser-login-2.md#how-render-shares-the-operators-code)
- [Limits](docs/browser-login-2.md#limits)
- [Tests](docs/browser-login-2.md#tests)
- [Dependencies](docs/browser-login-2.md#dependencies)
- [`--encoding json|cbor` (AD-062)](docs/browser-login-2.md#--encoding-jsoncbor-ad-062)
