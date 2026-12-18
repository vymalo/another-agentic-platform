# aap-github-app

The GitHub App manifest flow: the identity of a cloud agent on GitHub (ADR 0131, decision 8).

A person starts a flow, confirms the App once on GitHub, and GitHub redirects back with a code. The
platform trades the code for the App, writes the **private key write-only** to a secret store and records
which App belongs to whom. The agent then commits and opens pull requests as `<slug>[bot]`.

| Route | Who | Does |
|---|---|---|
| `POST /github-app/manifest` | a person (bearer) | `{scope, kombi?, org?}` to `{manifest, postUrl, state}` |
| `GET /github-app/callback?code&state` | GitHub's redirect; the signed `state` says whom | converts, stores, records; `303` to the install page |
| `GET /github-app/install-url?scope&kombi?` | a person (bearer) | the App's install link |
| `GET /github-app/resolve?kombi?` | a person (bearer) | the App a Kombi acts as: `github.app {id, owners, privateKeySecretRef}` |

**The webhook (ADR 0135).** `FlowConfig::hook_base` is the hooks host. `start` mints a `hook` id: 128 random bits, base64url, 22 characters. The id goes into the signed `state` and into the manifest's `hook_attributes.url`, `<hook_base>/github/apps/<hook>/webhook`, with the events an agent needs. The platform writes the conversion's `webhook_secret` write-only next to the key, at `github-apps/<hook>`. Without a `hook_base` the App has no webhook.

`scope` is the person's choice: `person` (one App for every Kombi of theirs) or `kombi` (one App for that
Kombi). `resolve` gives a Kombi its own App if it has one, else the person's.

## Seams

* `SecretWriter`: write-only (`put`). No read. The in-memory adapter is for tests. **The real adapter
  is not written**: it needs the platform's OpenBao address and a role. It writes KV at
  `github-apps/<hook>`, with the keys `pem`, `webhook` and `client_secret`, under a policy with
  create and update and no read.
* `AppRegistry`: person and scope to App id, slug, owner, hook id and the secret's path. `find_by_hook` finds the App of a delivery. The in-memory adapter is
  for tests; a durable one (a table or a custom resource) is not written.

## Not done here

`router` is not mounted in `bin/api`: that needs a durable registry, the OpenBao adapter, the public URL
and the state key. A callback URL on a public host is also needed for GitHub to reach.

Tests: `cargo test -p aap-github-app` (a mock GitHub on a local port).
