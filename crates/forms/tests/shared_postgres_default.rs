//! `defaults.store.sharedPostgres`: a new agent gets a database of its own on the one shared PostgreSQL cluster, and the
//! form says nothing else about it: where the cluster is and how to reach it are the operator's configuration.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use aap_forms::StoreDefault;

#[test]
fn shared_postgres_is_read_from_the_file() {
    let store: StoreDefault = serde_yaml::from_str("sharedPostgres: {}").unwrap();
    assert!(matches!(store, StoreDefault::SharedPostgres));
}

#[test]
fn shared_postgres_round_trips() {
    let text = serde_yaml::to_string(&StoreDefault::SharedPostgres).unwrap();
    assert_eq!(text.trim(), "sharedPostgres: {}");
}

#[test]
fn shared_postgres_takes_no_member() {
    // The cluster's address and the admin credential are the operator's, never a form default.
    let err = serde_yaml::from_str::<StoreDefault>("sharedPostgres: { host: db }").unwrap_err();
    assert!(err.to_string().contains("host"), "{err}");
}

#[test]
fn exactly_one_store_kind_is_still_required() {
    let err = serde_yaml::from_str::<StoreDefault>(
        "sharedPostgres: {}\nsecretRef: { name: '{name}-db', key: uri }",
    )
    .unwrap_err();
    assert!(err.to_string().contains("exactly one of"), "{err}");
}
