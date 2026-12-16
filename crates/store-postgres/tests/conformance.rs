//! The conformance suite of `aap-ports` against the store, over a fake cluster and fake Secrets: the wrapper passes every case
//! of the wrapped provisioner, here the in-memory one, and the kind it adds is served beside them.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use aap_store_postgres::{SharedPostgresConfig, SharedPostgresStore, SslMode};
use support::{FakeCluster, FakeSecrets};

async fn make()
-> Option<SharedPostgresStore<aap_ports::memory::MemoryStore, FakeCluster, FakeSecrets>> {
    Some(SharedPostgresStore::new(
        aap_ports::memory::MemoryStore::new(),
        FakeCluster::default(),
        FakeSecrets::default(),
        SharedPostgresConfig {
            host: "pg".to_owned(),
            port: 5432,
            ssl: SslMode::Disable,
            root_cert: None,
        },
    ))
}

aap_ports::store_provisioner_conformance!(make);
