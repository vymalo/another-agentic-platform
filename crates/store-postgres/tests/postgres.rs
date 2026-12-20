//! The store against a real PostgreSQL server, as the administrator `AAP_TEST_PG_ADMIN_URI` names (a superuser; the server's own
//! `postgres` database): the statements run, the connection string in the Secret logs in, `PUBLIC` cannot, and a release under
//! `Delete` leaves nothing. Without that variable the cases skip, and say so; with `AAP_TEST_REQUIRE_BACKEND=1` (CI) a
//! missing variable fails them.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use aap_ports::{
    DeletionPolicy, OwnerHandle, SharedPostgresSpec, StoreId, StoreKind, StoreProvisioner,
    StoreSpec, StoreState, shared_postgres_connection,
};
use aap_store_postgres::{
    AdminTarget, PgAdmin, SharedPostgresConfig, SharedPostgresStore, SslMode,
};
use support::FakeSecrets;

/// The administrator, or `None` (the case skips).
fn admin_uri() -> Option<String> {
    match std::env::var("AAP_TEST_PG_ADMIN_URI") {
        Ok(uri) if !uri.is_empty() => Some(uri),
        _ => {
            assert!(
                std::env::var("AAP_TEST_REQUIRE_BACKEND").is_err(),
                "AAP_TEST_PG_ADMIN_URI is not set and AAP_TEST_REQUIRE_BACKEND is"
            );
            eprintln!("skipped: AAP_TEST_PG_ADMIN_URI is not set");
            None
        }
    }
}

fn unique(prefix: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{prefix}-{}-{}", std::process::id(), nanos % 1_000_000_000)
}

async fn connect(uri: &str) -> tokio_postgres::Client {
    let (client, connection) = tokio_postgres::connect(uri, tokio_postgres::NoTls)
        .await
        .expect("connect");
    tokio::spawn(connection);
    client
}

struct World {
    store: SharedPostgresStore<aap_ports::memory::MemoryStore, PgAdmin, FakeSecrets>,
    secrets: FakeSecrets,
    admin_uri: String,
    _dir: std::path::PathBuf,
}

fn world(admin_uri: String) -> World {
    let dir = std::env::temp_dir().join(unique("aap-pg-test"));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("admin-uri");
    std::fs::write(&file, &admin_uri).unwrap();
    let cfg = tokio_postgres::Config::from_str_for_test(&admin_uri);
    let secrets = FakeSecrets::default();
    let store = SharedPostgresStore::new(
        aap_ports::memory::MemoryStore::new(),
        PgAdmin::new(AdminTarget {
            uri_file: file,
            ca_file: None,
        }),
        secrets.clone(),
        SharedPostgresConfig {
            host: cfg.0,
            port: cfg.1,
            ssl: SslMode::Disable,
            root_cert: None,
        },
    );
    World {
        store,
        secrets,
        admin_uri,
        _dir: dir,
    }
}

trait ConfigForTest {
    fn from_str_for_test(uri: &str) -> (String, u16);
}

impl ConfigForTest for tokio_postgres::Config {
    fn from_str_for_test(uri: &str) -> (String, u16) {
        let config: tokio_postgres::Config = uri.parse().unwrap();
        let host = match config.get_hosts().first() {
            Some(tokio_postgres::config::Host::Tcp(h)) => h.clone(),
            _ => "127.0.0.1".to_owned(),
        };
        (host, config.get_ports().first().copied().unwrap_or(5432))
    }
}

fn spec(name: &str, deletion: DeletionPolicy) -> StoreSpec {
    StoreSpec {
        owner: OwnerHandle::none(),
        deletion,
        kind: StoreKind::SharedPostgres(SharedPostgresSpec {
            secret: shared_postgres_connection(name),
        }),
    }
}

#[tokio::test]
async fn an_agent_logs_in_to_its_own_database_and_to_no_other() {
    let Some(admin) = admin_uri() else { return };
    let w = world(admin);
    let (a, b) = (unique("agent-a"), unique("agent-b"));
    let ns = "agents";
    for n in [&a, &b] {
        let status = w
            .store
            .ensure(&StoreId::new(ns, n), &spec(n, DeletionPolicy::Delete))
            .await
            .unwrap();
        assert_eq!(status.state, StoreState::DatabaseReady);
    }
    let uri_of = |n: String| {
        let secrets = w.secrets.clone();
        async move {
            secrets
                .get(ns, &format!("{n}-db"))
                .await
                .unwrap()
                .value
                .expose()
                .to_owned()
        }
    };
    let uri_a = uri_of(a.clone()).await;
    let uri_b = uri_of(b.clone()).await;

    // Its own database: it can make a table.
    let client = connect(&uri_a).await;
    client
        .batch_execute("CREATE TABLE ledger (id int)")
        .await
        .unwrap();

    // Another agent's database: PUBLIC has no CONNECT, so the login is refused.
    let other_database = uri_b.replace(&format!("/{b}?"), &format!("/{a}?"));
    let refused = tokio_postgres::connect(&other_database, tokio_postgres::NoTls).await;
    assert!(
        refused.is_err(),
        "agent b logged in to the database of agent a"
    );

    // A second ensure leaves the password: the first string still logs in.
    w.store
        .ensure(&StoreId::new(ns, &a), &spec(&a, DeletionPolicy::Delete))
        .await
        .unwrap();
    connect(&uri_a)
        .await
        .simple_query("SELECT 1")
        .await
        .unwrap();

    // A release under Delete leaves nothing.
    for n in [&a, &b] {
        let outcome = w
            .store
            .release(&StoreId::new(ns, n), aap_ports::DeletionPolicy::Delete)
            .await
            .unwrap();
        assert!(outcome.existed && !outcome.retained);
    }
    let admin = connect(&w.admin_uri).await;
    let left = admin
        .query(
            "SELECT 1 FROM pg_database WHERE datname = ANY($1) UNION ALL SELECT 1 FROM pg_roles WHERE rolname = ANY($1)",
            &[&vec![a.clone(), b.clone()]],
        )
        .await
        .unwrap();
    assert!(left.is_empty(), "a database or role was left");
    assert!(
        !w.store
            .release(&StoreId::new(ns, &a), aap_ports::DeletionPolicy::Delete)
            .await
            .unwrap()
            .existed
    );
}

#[tokio::test]
async fn a_retained_database_keeps_its_data_and_a_lost_secret_is_made_again() {
    let Some(admin) = admin_uri() else { return };
    let w = world(admin);
    let n = unique("kept");
    let id = StoreId::new("agents", &n);
    let s = spec(&n, DeletionPolicy::Retain);
    w.store.ensure(&id, &s).await.unwrap();
    let first = w.secrets.get("agents", &format!("{n}-db")).await.unwrap();
    connect(first.value.expose())
        .await
        .batch_execute("CREATE TABLE kept (v text); INSERT INTO kept VALUES ('still here')")
        .await
        .unwrap();

    assert!(
        w.store
            .release(&id, aap_ports::DeletionPolicy::Delete)
            .await
            .unwrap()
            .retained
    );
    assert_eq!(w.store.retained("agents").await.unwrap().len(), 1);

    // The service comes back; its Secret was collected with it.
    w.secrets.gc("agents", &format!("{n}-db")).await;
    w.store.ensure(&id, &s).await.unwrap();
    let second = w.secrets.get("agents", &format!("{n}-db")).await.unwrap();
    assert_ne!(
        first.value.expose(),
        second.value.expose(),
        "a new password"
    );
    let rows = connect(second.value.expose())
        .await
        .query("SELECT v FROM kept", &[])
        .await
        .unwrap();
    assert_eq!(rows[0].get::<_, String>(0), "still here");
    assert!(
        tokio_postgres::connect(first.value.expose(), tokio_postgres::NoTls)
            .await
            .is_err(),
        "the old password no longer works"
    );

    // Clean up through the retention path.
    w.store
        .release(&id, aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap();
    let purged = w.store.purge(&id).await.unwrap();
    assert!(purged.existed);
}
