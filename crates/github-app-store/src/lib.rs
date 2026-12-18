//! The real adapters of [`aap_github_app`]'s two seams.
//!
//! * [`OpenBaoSecretWriter`]: a [`SecretWriter`](aap_github_app::SecretWriter) over OpenBao's KV v2
//!   HTTP API. It **writes** `github-apps/<app_id>` and has no read, list or delete call; the policy
//!   it runs under (documented in the README) has `create` and `update` and no `read`. An
//!   ExternalSecret, with a role of its own that may read, copies the key into the Secret an agent
//!   mounts.
//! * [`ConfigMapAppRegistry`]: an [`AppRegistry`](aap_github_app::AppRegistry) in Kubernetes
//!   ConfigMaps of the API's namespace, one for each person and scope. A record holds ids and a path,
//!   never a secret, so a ConfigMap is the right object, and it survives a restart of the API.
//!
//! *Verified 2026-12-18 against openbao.org* ("KV secrets engine, version 2" and "Kubernetes auth
//! method" HTTP API): a write is `POST|PUT /v1/<mount>/data/<path>` with `{"data": {...}}` and the
//! `X-Vault-Token` header; a login is `POST /v1/auth/<mount>/login` with `{"role", "jwt"}` and answers
//! `auth.client_token`. *Unverified:* neither was run against an OpenBao here (the tests use a mock on
//! a local port).

#![warn(missing_docs)]

mod openbao;
mod registry;

pub use openbao::{OpenBaoAuth, OpenBaoConfig, OpenBaoSecretWriter, SettingsError};
pub use registry::{
    ConfigMapAppRegistry, ConfigMaps, ConfigMapsError, KubeConfigMaps, hook_name_of, name_of,
};
