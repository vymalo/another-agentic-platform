//! What the store does, step by step, against a fake cluster and fake Secrets: what is made and in which order, what a retry
//! leaves alone, what a failure undoes, and what a release keeps or drops.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use aap_ports::{
    Classify, DeletionPolicy, ErrorClass, OwnerHandle, SecretRef, SharedPostgresSpec, StoreId,
    StoreKind, StoreProvisioner, StoreSpec, StoreState, shared_postgres_connection,
};
use aap_store_postgres::{SharedPostgresConfig, SharedPostgresStore, SslMode};
use support::{FakeCluster, FakeSecrets};

type Store = SharedPostgresStore<aap_ports::memory::MemoryStore, FakeCluster, FakeSecrets>;

struct Harness {
    store: Store,
    cluster: FakeCluster,
    secrets: FakeSecrets,
}

fn harness() -> Harness {
    let cluster = FakeCluster::default();
    let secrets = FakeSecrets::default();
    let store = SharedPostgresStore::new(
        aap_ports::memory::MemoryStore::new(),
        cluster.clone(),
        secrets.clone(),
        SharedPostgresConfig {
            host: "pg-rw.databases.svc".to_owned(),
            port: 5432,
            ssl: SslMode::Disable,
            root_cert: None,
        },
    );
    Harness {
        store,
        cluster,
        secrets,
    }
}

const NS: &str = "agents";

fn id(name: &str) -> StoreId {
    StoreId::new(NS, name)
}

fn spec(name: &str, deletion: DeletionPolicy) -> StoreSpec {
    StoreSpec {
        owner: OwnerHandle::new(format!(
            r#"{{"apiVersion":"agents.vymalo.com/v1alpha1","kind":"AgentService","name":"{name}","uid":"uid-{name}"}}"#
        )),
        deletion,
        kind: StoreKind::SharedPostgres(SharedPostgresSpec {
            secret: shared_postgres_connection(name),
        }),
    }
}

#[tokio::test]
async fn ensure_makes_the_role_the_database_and_the_secret() {
    let h = harness();
    let status = h
        .store
        .ensure(&id("coder-me"), &spec("coder-me", DeletionPolicy::Delete))
        .await
        .unwrap();
    assert_eq!(status.state, StoreState::DatabaseReady);
    assert_eq!(status.connection, SecretRef::new("coder-me-db", "uri"));

    assert_eq!(
        h.cluster.log().await,
        [
            "create-role",
            "create-database",
            "revoke-connect",
            "comment"
        ]
    );
    let db = h.cluster.database("coder-me").await.unwrap();
    assert_eq!(db.owner, "coder-me");
    assert!(db.connect_revoked, "PUBLIC may not connect");
    assert_eq!(
        db.comment.as_deref(),
        Some("aap-store v1 scope=agents policy=delete")
    );

    let secret = h.secrets.get(NS, "coder-me-db").await.unwrap();
    assert_eq!(secret.key, "uri");
    let password = h.cluster.password_of("coder-me").await.unwrap();
    assert_eq!(
        secret.value.expose(),
        format!(
            "postgresql://coder-me:{password}@pg-rw.databases.svc:5432/coder-me?sslmode=disable"
        )
    );
    assert_eq!(secret.owner.unwrap().uid, "uid-coder-me");
    assert!(password.len() >= 32, "a long random password");
}

#[tokio::test]
async fn a_second_ensure_changes_nothing() {
    let h = harness();
    let s = spec("a", DeletionPolicy::Retain);
    let first = h.store.ensure(&id("a"), &s).await.unwrap();
    let password = h.cluster.password_of("a").await;
    h.cluster.clear_log().await;

    let second = h.store.ensure(&id("a"), &s).await.unwrap();
    assert_eq!(first, second);
    assert_eq!(h.cluster.log().await, Vec::<&str>::new(), "no statement");
    assert_eq!(h.cluster.password_of("a").await, password, "same password");
    assert_eq!(h.secrets.creates().await, 1);
}

#[tokio::test]
async fn a_lost_secret_is_made_again_with_a_new_password() {
    // Retain: the service went and came back. The garbage collector took the Secret; the database and role stayed.
    let h = harness();
    let s = spec("a", DeletionPolicy::Retain);
    h.store.ensure(&id("a"), &s).await.unwrap();
    let old = h.cluster.password_of("a").await.unwrap();
    h.secrets.gc(NS, "a-db").await;
    h.cluster.clear_log().await;

    h.store.ensure(&id("a"), &s).await.unwrap();
    assert_eq!(
        h.cluster.log().await,
        ["set-password"],
        "role and database stay"
    );
    let new = h.cluster.password_of("a").await.unwrap();
    assert_ne!(old, new);
    let secret = h.secrets.get(NS, "a-db").await.unwrap();
    assert!(secret.value.expose().contains(&new));
}

#[tokio::test]
async fn a_database_that_is_not_ours_is_never_touched() {
    let h = harness();
    h.cluster.add_foreign_database("a", None).await;
    let err = h
        .store
        .ensure(&id("a"), &spec("a", DeletionPolicy::Delete))
        .await
        .unwrap_err();
    assert_eq!(err.class(), ErrorClass::Invalid, "{err}");
    assert!(h.cluster.log().await.is_empty());
    assert_eq!(h.secrets.creates().await, 0);

    // Another namespace's database of the same name is not ours either.
    let h = harness();
    h.cluster
        .add_foreign_database("a", Some("aap-store v1 scope=elsewhere policy=delete"))
        .await;
    let err = h
        .store
        .ensure(&id("a"), &spec("a", DeletionPolicy::Delete))
        .await
        .unwrap_err();
    assert_eq!(err.class(), ErrorClass::Invalid, "{err}");
    assert!(h.cluster.log().await.is_empty());
    // And a release of it drops nothing.
    let outcome = h
        .store
        .release(&id("a"), aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap();
    assert!(!outcome.existed);
    assert!(h.cluster.database("a").await.is_some());
}

#[tokio::test]
async fn a_failure_after_the_secret_removes_it_so_the_retry_starts_clean() {
    let h = harness();
    let s = spec("a", DeletionPolicy::Delete);
    h.cluster.fail_next("create-database").await;
    let err = h.store.ensure(&id("a"), &s).await.unwrap_err();
    assert_eq!(err.class(), ErrorClass::Transient, "{err}");
    assert!(
        h.secrets.get(NS, "a-db").await.is_none(),
        "the Secret is removed"
    );

    // The retry: the role exists with a password nobody holds, and is reset.
    let status = h.store.ensure(&id("a"), &s).await.unwrap();
    assert_eq!(status.state, StoreState::DatabaseReady);
    let password = h.cluster.password_of("a").await.unwrap();
    assert!(
        h.secrets
            .get(NS, "a-db")
            .await
            .unwrap()
            .value
            .expose()
            .contains(&password)
    );
    assert!(h.cluster.database("a").await.unwrap().connect_revoked);
}

#[tokio::test]
async fn a_secret_whose_role_is_gone_is_removed_and_the_pass_fails() {
    let h = harness();
    let s = spec("a", DeletionPolicy::Delete);
    h.store.ensure(&id("a"), &s).await.unwrap();
    // Somebody dropped the role by hand.
    h.cluster.0.lock().await.roles.clear();
    let err = h.store.ensure(&id("a"), &s).await.unwrap_err();
    assert_eq!(err.class(), ErrorClass::Transient, "{err}");
    assert!(h.secrets.get(NS, "a-db").await.is_none());
    // The next pass makes everything again.
    h.store.ensure(&id("a"), &s).await.unwrap();
    assert!(h.cluster.password_of("a").await.is_some());
}

#[tokio::test]
async fn an_unreachable_cluster_or_api_server_is_transient() {
    let h = harness();
    h.secrets.0.lock().await.fail_create = true;
    let err = h
        .store
        .ensure(&id("a"), &spec("a", DeletionPolicy::Delete))
        .await
        .unwrap_err();
    assert_eq!(err.class(), ErrorClass::Transient, "{err}");
    assert!(
        h.cluster.log().await.is_empty(),
        "nothing was made before the Secret"
    );
}

#[tokio::test]
async fn a_name_that_cannot_be_a_database_is_refused_before_anything_is_sent() {
    let h = harness();
    for name in ["postgres", "Upper", "a_b", "pg-x", "template1", ""] {
        let err = h
            .store
            .ensure(&id(name), &spec(name, DeletionPolicy::Delete))
            .await
            .unwrap_err();
        assert_eq!(err.class(), ErrorClass::Invalid, "{name}: {err}");
    }
    assert!(h.cluster.log().await.is_empty());
    assert_eq!(h.secrets.creates().await, 0);
}

#[tokio::test]
async fn nothing_it_says_holds_the_password_or_the_uri() {
    let h = harness();
    h.cluster.fail_next("create-database").await;
    let s = spec("a", DeletionPolicy::Delete);
    let err = h.store.ensure(&id("a"), &s).await.unwrap_err();
    let password = h.cluster.password_of("a").await.unwrap();
    let shown = format!("{err} {err:?}");
    assert!(!shown.contains(&password), "{shown}");
    assert!(!shown.contains("postgresql://"), "{shown}");
    let statement = aap_store_postgres::Statement::SetPassword {
        role: "a".into(),
        password: aap_store_postgres::Password::new("hunter2hunter2"),
    };
    assert!(!format!("{statement:?}").contains("hunter2"));
}

#[tokio::test]
async fn release_under_delete_drops_the_database_and_the_role() {
    let h = harness();
    let s = spec("a", DeletionPolicy::Delete);
    h.store.ensure(&id("a"), &s).await.unwrap();
    let outcome = h
        .store
        .release(&id("a"), aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap();
    assert!(outcome.existed && !outcome.retained);
    assert!(h.cluster.database("a").await.is_none());
    assert!(h.cluster.password_of("a").await.is_none());
    assert!(h.secrets.get(NS, "a-db").await.is_none());
    // Releasing what is not there is a success.
    let again = h
        .store
        .release(&id("a"), aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap();
    assert!(!again.existed);
}

#[tokio::test]
async fn release_under_retain_keeps_them_and_marks_the_time_once() {
    let h = harness();
    h.store
        .ensure(&id("a"), &spec("a", DeletionPolicy::Retain))
        .await
        .unwrap();
    let outcome = h
        .store
        .release(&id("a"), aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap();
    assert!(outcome.existed && outcome.retained);
    assert!(h.cluster.database("a").await.is_some());
    assert!(h.cluster.password_of("a").await.is_some());

    let kept = h.store.retained(NS).await.unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].id, id("a"));
    let at = kept[0].retained_at;
    assert!(h.store.retained("other").await.unwrap().is_empty());

    // A second release leaves the mark: or the period would restart at every pass.
    h.store
        .release(&id("a"), aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap();
    assert_eq!(h.store.retained(NS).await.unwrap()[0].retained_at, at);
}

#[tokio::test]
async fn a_service_that_comes_back_claims_its_database_and_clears_the_mark() {
    let h = harness();
    let s = spec("a", DeletionPolicy::Retain);
    h.store.ensure(&id("a"), &s).await.unwrap();
    h.store
        .release(&id("a"), aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap();
    h.secrets.gc(NS, "a-db").await;
    h.store.ensure(&id("a"), &s).await.unwrap();
    assert!(h.store.retained(NS).await.unwrap().is_empty());
    assert_eq!(
        h.cluster.database("a").await.unwrap().comment.as_deref(),
        Some("aap-store v1 scope=agents policy=retain")
    );
}

#[tokio::test]
async fn purge_drops_only_what_is_retained() {
    let h = harness();
    let s = spec("a", DeletionPolicy::Retain);
    h.store.ensure(&id("a"), &s).await.unwrap();
    // A running service's database is never purged.
    let outcome = h.store.purge(&id("a")).await.unwrap();
    assert!(!outcome.existed);
    assert!(h.cluster.database("a").await.is_some());

    h.store
        .release(&id("a"), aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap();
    let outcome = h.store.purge(&id("a")).await.unwrap();
    assert!(outcome.existed && !outcome.retained);
    assert!(h.cluster.database("a").await.is_none());
    assert!(h.cluster.password_of("a").await.is_none());
}

#[tokio::test]
async fn the_other_kinds_are_the_inner_provisioners() {
    let h = harness();
    let secret = StoreSpec {
        owner: OwnerHandle::none(),
        deletion: DeletionPolicy::Retain,
        kind: StoreKind::Secret(SecretRef::new("mine", "uri")),
    };
    let status = h.store.ensure(&id("b"), &secret).await.unwrap();
    assert_eq!(status.state, StoreState::SecretReferenced);
    assert!(h.store.capabilities().shared_postgres);
}

#[tokio::test]
async fn an_operator_without_the_cluster_cannot_make_the_kind_and_still_serves_the_others() {
    let store: SharedPostgresStore<_, FakeCluster, FakeSecrets> =
        SharedPostgresStore::without_cluster(aap_ports::memory::MemoryStore::new());
    assert!(!store.capabilities().shared_postgres);
    let err = store
        .ensure(&id("a"), &spec("a", DeletionPolicy::Delete))
        .await
        .unwrap_err();
    assert_eq!(err.class(), ErrorClass::Unsupported, "{err}");
    // A release of any store does not need the cluster.
    assert!(
        !store
            .release(&id("a"), aap_ports::DeletionPolicy::Delete)
            .await
            .unwrap()
            .existed
    );
    assert!(store.retained(NS).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_kept_shared_database_is_dropped_only_after_a_later_agent_took_it_over() {
    let h = harness();
    h.store
        .ensure(&id("a"), &spec("a", DeletionPolicy::Delete))
        .await
        .unwrap();
    let kept = h
        .store
        .release(&id("a"), aap_ports::DeletionPolicy::Retain)
        .await
        .unwrap();
    assert!(kept.existed && kept.retained);
    // An agent of the same name whose config never resolved: no ensure ran, and `Delete` drops nothing that is marked.
    let again = h
        .store
        .release(&id("a"), aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap();
    assert!(again.existed && again.retained);
    assert!(h.cluster.database("a").await.is_some(), "kept");
    // The later agent is ensured with `Delete` (the mark goes, its policy is written), then released: dropped.
    h.store
        .ensure(&id("a"), &spec("a", DeletionPolicy::Delete))
        .await
        .unwrap();
    assert!(h.store.retained(NS).await.unwrap().is_empty());
    let out = h
        .store
        .release(&id("a"), aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap();
    assert!(out.existed && !out.retained);
    assert!(h.cluster.database("a").await.is_none());
}

/// The contract of `release(id, present)` for the shared cluster, here and not only through the wrapped store's contract run: the present
/// `Retain` wins over the `delete` that the record remembers.
#[tokio::test]
async fn a_present_retain_keeps_the_database_that_the_record_says_to_delete() {
    let h = harness();
    h.store
        .ensure(&id("a"), &spec("a", DeletionPolicy::Delete))
        .await
        .unwrap();
    let out = h
        .store
        .release(&id("a"), aap_ports::DeletionPolicy::Retain)
        .await
        .unwrap();
    assert!(out.existed && out.retained);
    assert!(
        h.cluster.database("a").await.is_some(),
        "the database stays"
    );
    assert_eq!(h.store.retained(NS).await.unwrap().len(), 1);
}
