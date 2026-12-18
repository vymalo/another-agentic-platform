# aap-github-app-store

The real adapters of the two seams of [`aap-github-app`](../github-app/README.md).

| Adapter | Seam | Does |
|---|---|---|
| `OpenBaoSecretWriter` | `SecretWriter` | Writes `github-apps/<app_id>/key` (`private_key`, `client_secret`) and `github-apps/<app_id>/webhook` (`webhook_secret`) to a KV v2 mount. It logs in with Kubernetes auth or reads a token file, and logs in again once when OpenBao refuses its token. It has no read call. |
| `ConfigMapAppRegistry` | `AppRegistry` | One ConfigMap `github-app-<hash>` for each person and scope, with the record as JSON: ids and a path, never a secret. |

The role the writer logs in with needs `create` and `update` on `<mount>/data/github-apps/*` and nothing else. The API needs `create`, `get` and `patch` on ConfigMaps of its namespace (the chart's `api.githubApp.registry`).

No error and no log line holds a key, a token or an OpenBao answer body.

Tests: `cargo test -p aap-github-app-store`. They run against a mock OpenBao on a local port and a fake ConfigMap store. Neither adapter has run against a real OpenBao or a real cluster.
