//! `defaults.store.cnpgRef` (AD-024, proposed): a new agent gets a database on a CloudNativePG `Cluster` that someone else made.
//! Without `database` the operator makes the agent's database, role and Secret. With it, a `Database` named for the agent is
//! used, and the Secret key that holds its connection string is named too. The rules are the CRD's.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use aap_api::{CnpgRef, SecretKeyRef};
use aap_forms::{AgentKind, CnpgRefDefault, SecretPattern, StoreDefault, to_resources};
use support::{NS, coder_form, defaults};

fn read(text: &str) -> StoreDefault {
    serde_yaml::from_str(text).unwrap()
}

fn given() -> CnpgRefDefault {
    CnpgRefDefault {
        cluster: "pg".to_owned(),
        database: Some("{name}".to_owned()),
        secret_ref: Some(SecretPattern {
            name: "{name}-owner".to_owned(),
            key: "uri".to_owned(),
        }),
    }
}

fn with(store: CnpgRefDefault) -> Vec<String> {
    let mut d = defaults();
    d.store = StoreDefault::CnpgRef(store);
    d.check()
}

#[test]
fn a_cluster_alone_is_read_from_the_file_and_round_trips() {
    let store = read("cnpgRef: { cluster: pg }");
    let StoreDefault::CnpgRef(r) = &store else {
        panic!("{store:?}")
    };
    assert_eq!(r.cluster, "pg");
    assert!(r.database.is_none() && r.secret_ref.is_none());
    assert_eq!(
        serde_yaml::to_string(&store).unwrap().trim(),
        "cnpgRef:\n  cluster: pg"
    );
}

#[test]
fn a_database_and_its_secret_are_read_and_round_trip() {
    let text = "cnpgRef:\n  cluster: pg\n  database: '{name}'\n  secretRef:\n    name: '{name}-owner'\n    key: uri";
    let store = read(text);
    assert_eq!(store, StoreDefault::CnpgRef(given()));
    assert_eq!(read(&serde_yaml::to_string(&store).unwrap()), store);
}

#[test]
fn a_typo_and_a_second_store_kind_are_refused() {
    let err =
        serde_yaml::from_str::<StoreDefault>("cnpgRef: { cluster: pg, databse: x }").unwrap_err();
    assert!(err.to_string().contains("databse"), "{err}");
    let err = serde_yaml::from_str::<StoreDefault>("cnpgRef: { cluster: pg }\nsharedPostgres: {}")
        .unwrap_err();
    assert!(err.to_string().contains("exactly one of"), "{err}");
    assert!(err.to_string().contains("store.cnpgRef"), "{err}");
}

#[test]
fn a_new_agent_gets_the_cluster_and_the_operator_makes_its_database() {
    let mut d = defaults();
    d.store = read("cnpgRef: { cluster: pg }");
    let deployment = d.deployment_for(AgentKind::Coder, "coder-me");
    let pg = deployment.store.postgres;
    assert_eq!(
        pg.cnpg_ref,
        Some(CnpgRef {
            cluster: "pg".to_owned(),
            database: None,
            secret_ref: None
        })
    );
    assert!(pg.secret_ref.is_none() && pg.cnpg.is_none() && pg.shared.is_none());
}

#[test]
fn a_new_agent_gets_its_own_database_and_secret_from_the_name() {
    let mut d = defaults();
    d.store = StoreDefault::CnpgRef(given());
    let deployment = d.deployment_for(AgentKind::Coder, "coder-me");
    assert_eq!(
        deployment.store.postgres.cnpg_ref,
        Some(CnpgRef {
            cluster: "pg".to_owned(),
            database: Some("coder-me".to_owned()),
            secret_ref: Some(SecretKeyRef {
                name: "coder-me-owner".to_owned(),
                key: "uri".to_owned()
            }),
        })
    );
    // It reaches the objects as the CRD's member.
    let r = to_resources(&coder_form("coder-me"), &deployment, NS);
    let spec = serde_json::to_value(&r.service.spec.store).unwrap();
    assert_eq!(spec["postgres"]["cnpgRef"]["database"], "coder-me");
    assert_eq!(
        spec["postgres"]["cnpgRef"]["secretRef"]["name"],
        "coder-me-owner"
    );
}

#[test]
fn the_defaults_are_checked_by_the_crds_rules() {
    assert_eq!(
        with(CnpgRefDefault {
            cluster: "pg".into(),
            database: None,
            secret_ref: None
        }),
        Vec::<String>::new()
    );
    assert_eq!(with(given()), Vec::<String>::new());
    let all = |s| with(s).join("\n");
    let mut r = given();
    r.cluster.clear();
    assert!(all(r).contains("cnpgRef.cluster"));
    let mut r = given();
    r.secret_ref = None;
    assert!(all(r).contains("secretRef is required with database, and only then"));
    let mut r = given();
    r.database = None;
    assert!(all(r).contains("secretRef is required with database, and only then"));
    let mut r = given();
    r.database = Some(String::new());
    assert!(all(r).contains("cnpgRef.database is a database name"));
}

#[test]
fn a_database_every_agent_would_share_is_refused() {
    let mut r = given();
    r.database = Some("shared".to_owned());
    assert!(
        with(r)
            .join("\n")
            .contains("every agent would share one database")
    );
    let mut r = given();
    r.secret_ref = Some(SecretPattern {
        name: "owner".to_owned(),
        key: "uri".to_owned(),
    });
    assert!(
        with(r)
            .join("\n")
            .contains("every agent would share one ledger")
    );
}
