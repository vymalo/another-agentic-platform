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

`scope` is the person's choice: `person` (one App for every Kombi of theirs) or `kombi` (one App for that
Kombi). `resolve` gives a Kombi its own App if it has one, else the person's.

## Seams

* `SecretWriter`: write-only (`put`), at two paths per App: `github-apps/<app_id>/key` (`private_key`, `client_secret`) and `github-apps/<app_id>/webhook` (`webhook_secret` alone). The record's `secretPath` is the webhook path, so a reader of that path never reaches the key. No read. The in-memory adapter is for tests. The real one is `aap-github-app-store`: OpenBao KV v2, with a policy that has create and update and no read.
* `AppRegistry`: person and scope to App id, slug, owner and the secret's path. The in-memory adapter is for tests. The durable one, in ConfigMaps, is `aap-github-app-store`.

`GET /github-app/resolve-for?person&kombi?` is the operator's route. It needs the permission `github-app:resolve`. `HttpGithubAppSource` is the operator's client of it, an `aap_ports::GithubAppSource`. The answer holds the Secret key (`github-app-<id>`, `private-key`) that an ExternalSecret fills, never the key.

The platform keys a person by their subject, trimmed and lower-cased, as `spec.account` is.

**The webhook (ADR 0136).** `FlowConfig::hook_base` is the hooks host. `start` mints a `hook` id: 128 random bits, base64url, 22 characters. The id goes into the signed `state` and into the manifest's `hook_attributes.url`, `<hook_base>/github/apps/<hook>/webhook`, with the events an agent needs. The record keeps the hook, and `AppRegistry::find_by_hook` finds the App of a delivery (the API serves it to the orchestrator at `GET /github-apps/by-hook/{hook}` on the workload listener). Without a `hook_base` the App has no webhook.

Mounted in `bin/api` from the file's `githubApp` block. How to turn it on: [Give each agent its own GitHub identity](../../docs/guides/deploy/github-apps.md).

Tests: `cargo test -p aap-github-app` (a mock GitHub on a local port).
