//! What the chart refuses of the shared PostgreSQL cluster (`sharedPostgres`), by name.

use super::cases::{Case, refused};

/// On top of tests/shared-postgres.values.yaml.
pub const ON: &[Case] = &[
    refused(
        "sharedPostgres: no Secret name is refused",
        "sharedPostgres.adminSecret.name and sharedPostgres.adminSecret.key are required",
        &["sharedPostgres.adminSecret.name="],
    ),
    refused(
        "sharedPostgres: no host is refused",
        "sharedPostgres.host is required",
        &["sharedPostgres.host="],
    ),
    refused(
        "sharedPostgres: a URL as the host is refused",
        "sharedPostgres.host is required",
        &["sharedPostgres.host=postgres://x@y/z"],
    ),
    refused(
        "sharedPostgres: port 0 is refused",
        "sharedPostgres.port: 0 is not a port number",
        &["sharedPostgres.port=0"],
    ),
    refused(
        "sharedPostgres: an unknown agentSslMode is refused",
        "sharedPostgres.agentSslMode must be disable or verify-full",
        &["sharedPostgres.agentSslMode=require"],
    ),
    refused(
        "sharedPostgres: a root certificate without TLS is refused",
        "sharedPostgres.agentSslRootCert means nothing with agentSslMode disable",
        &["sharedPostgres.agentSslMode=disable"],
    ),
    refused(
        "sharedPostgres: half a caFile is refused",
        "sharedPostgres.caFile needs both configMap and key, or neither",
        &["sharedPostgres.caFile.key="],
    ),
    refused(
        "sharedPostgres: no peers is refused",
        "sharedPostgres.to is required",
        &["json:sharedPostgres.to=[]"],
    ),
    refused(
        "sharedPostgres: every address as a peer is refused",
        "sharedPostgres.to",
        &[r#"json:sharedPostgres.to=[{"ipBlock":{"cidr":"0.0.0.0/0"}}]"#],
    ),
    refused(
        "sharedPostgres: a password is refused",
        "sharedPostgres.password is not a setting",
        &["sharedPostgres.password=hunter2"],
    ),
    refused(
        "sharedPostgres: enabled that is not a boolean is refused",
        "sharedPostgres.enabled must be true or false",
        &["sharedPostgres.enabled=maybe"],
    ),
];

/// The API's default store, with the section off.
pub const STORE_OFF: &[Case] = &[refused(
    "sharedPostgres as the API's default store is refused with the section off",
    "api.config.defaults.store.sharedPostgres needs sharedPostgres.enabled: true",
    &[r#"json:api.config.defaults.store={"cnpg":null,"sharedPostgres":{}}"#],
)];

/// The API's default store, with the section on.
pub const STORE: &[Case] = &[
    refused(
        "sharedPostgres as the API's default store is refused beside cnpg",
        "api.config.defaults.store must hold exactly one of cnpg, secretRef, sharedPostgres and cnpgRef",
        &[r#"json:api.config.defaults.store={"sharedPostgres":{}}"#],
    ),
    refused(
        "sharedPostgres as the API's default store is refused with a member",
        "api.config.defaults.store.sharedPostgres must be the empty map",
        &[r#"json:api.config.defaults.store={"cnpg":null,"sharedPostgres":{"host":"x"}}"#],
    ),
];
