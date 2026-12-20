//! The provisioner against a fake API server: the requests it makes, in order, and what it does with
//! the answers. What the fake cannot show (CloudNativePG making a database, the garbage collector, the
//! API server's refusals) is `tests/cluster.rs`'s.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use aap_ports::{
    Classify, CnpgRefSpec, CnpgSpec, DeletionPolicy, ErrorClass, OwnerHandle, SecretRef, StoreId,
    StoreKind, StoreProvisioner, StoreSpec, StoreState, cnpg_connection,
};
use aap_store_cnpg::CnpgStore;
use serde_json::{Value, json};
use support::Fake;

const NS: &str = "aap-test";

async fn make() -> Option<CnpgStore> {
    // Each case of the suite has a fake of its own: the ids are unique anyway.
    Some(CnpgStore::new(Fake::new().client()))
}

aap_ports::store_provisioner_conformance!(make);

fn id() -> StoreId {
    StoreId::new(NS, "coder")
}

fn cnpg(deletion: DeletionPolicy) -> StoreSpec {
    StoreSpec {
        owner: OwnerHandle::new("an owner this provisioner must not use"),
        deletion,
        kind: StoreKind::Cnpg(CnpgSpec {
            instances: 2,
            size: "5Gi".to_owned(),
            storage_class: Some("longhorn".to_owned()),
            ..Default::default()
        }),
    }
}

fn setup() -> (Fake, CnpgStore) {
    let fake = Fake::new();
    let store = CnpgStore::new(fake.client());
    (fake, store)
}

fn healthy(ready: u64) -> Value {
    json!({"phase": "Cluster in healthy state", "readyInstances": ready})
}

fn ours(instance: &str, policy: &str) -> Value {
    json!({"metadata": {
        "labels": {"app.kubernetes.io/managed-by": "aap-operator", "app.kubernetes.io/instance": instance},
        "annotations": {"agents.vymalo.com/deletion-policy": policy},
    }, "spec": {"instances": 1}})
}

#[tokio::test]
async fn it_applies_the_cluster_by_server_side_apply_after_asking_the_api_and_the_name() {
    let (fake, store) = setup();
    let status = store
        .ensure(&id(), &cnpg(DeletionPolicy::Retain))
        .await
        .unwrap();
    assert_eq!(status.state, StoreState::ClusterNotReady, "no status yet");
    assert_eq!(status.connection, cnpg_connection("coder"));
    assert_eq!(status.connection, SecretRef::new("coder-db-app", "uri"));

    let calls = fake.calls();
    let shape: Vec<(&str, &str)> = calls
        .iter()
        .map(|c| (c.method.as_str(), c.path.as_str()))
        .collect();
    assert_eq!(
        shape,
        [
            ("GET", "/apis/postgresql.cnpg.io/v1"),
            (
                "GET",
                "/apis/postgresql.cnpg.io/v1/namespaces/aap-test/clusters/coder-db"
            ),
            (
                "PATCH",
                "/apis/postgresql.cnpg.io/v1/namespaces/aap-test/clusters/coder-db"
            ),
        ],
        "discovery, the adoption guard's read, then the write"
    );
    let apply = &calls[2];
    assert!(
        apply.content_type.contains("apply-patch"),
        "{}",
        apply.content_type
    );
    assert!(
        apply.query.contains("fieldManager=aap-operator"),
        "{}",
        apply.query
    );
    assert!(apply.query.contains("force=true"), "{}", apply.query);
    let body = apply.body.as_ref().unwrap();
    assert_eq!(body["apiVersion"], "postgresql.cnpg.io/v1");
    assert_eq!(body["kind"], "Cluster");
    assert_eq!(body["spec"]["instances"], 2);
    assert_eq!(
        body["spec"]["storage"],
        json!({"size": "5Gi", "storageClass": "longhorn"})
    );
    assert_eq!(
        body["metadata"]["labels"]["app.kubernetes.io/managed-by"],
        "aap-operator"
    );
    assert_eq!(
        body["metadata"]["labels"]["app.kubernetes.io/instance"],
        "coder"
    );
    assert_eq!(
        body["metadata"]["annotations"]["agents.vymalo.com/deletion-policy"],
        "Retain"
    );
    assert!(
        body["metadata"].get("ownerReferences").is_none(),
        "a database is data: nothing garbage-collects it with the service"
    );
}

#[tokio::test]
async fn readiness_is_the_clusters_own_status() {
    let (fake, store) = setup();
    let spec = cnpg(DeletionPolicy::Retain);
    store.ensure(&id(), &spec).await.unwrap();

    fake.set_status(NS, "coder-db", healthy(1));
    assert_eq!(
        store.ensure(&id(), &spec).await.unwrap().state,
        StoreState::ClusterNotReady,
        "two instances were asked for and one is ready"
    );
    fake.set_status(NS, "coder-db", healthy(2));
    assert_eq!(
        store.ensure(&id(), &spec).await.unwrap().state,
        StoreState::ClusterReady
    );
    fake.set_status(
        NS,
        "coder-db",
        json!({"phase": "Upgrading cluster", "readyInstances": 2}),
    );
    assert_eq!(
        store.ensure(&id(), &spec).await.unwrap().state,
        StoreState::ClusterNotReady
    );
}

#[tokio::test]
async fn a_second_ensure_changes_what_the_spec_changed_and_keeps_the_status() {
    let (fake, store) = setup();
    store
        .ensure(&id(), &cnpg(DeletionPolicy::Retain))
        .await
        .unwrap();
    fake.set_status(NS, "coder-db", healthy(3));
    let mut spec = cnpg(DeletionPolicy::Delete);
    if let StoreKind::Cnpg(c) = &mut spec.kind {
        c.instances = 3;
    }
    let status = store.ensure(&id(), &spec).await.unwrap();
    assert_eq!(status.state, StoreState::ClusterReady);
    let object = fake.get(NS, "coder-db").unwrap();
    assert_eq!(object["spec"]["instances"], 3);
    assert_eq!(
        object["metadata"]["annotations"]["agents.vymalo.com/deletion-policy"], "Delete",
        "the policy of the last ensure is what a release reads back"
    );
}

#[tokio::test]
async fn without_cloudnativepg_it_is_not_installed_and_writes_nothing() {
    let (fake, store) = setup();
    fake.set_installed(false);
    let err = store
        .ensure(&id(), &cnpg(DeletionPolicy::Retain))
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            aap_ports::StoreError::NotInstalled {
                what: "CloudNativePG"
            }
        ),
        "{err:?}"
    );
    assert_eq!(err.class(), ErrorClass::Unsupported);
    assert!(fake.writes().is_empty());
    assert_eq!(fake.calls().len(), 1, "only the discovery");
}

#[tokio::test]
async fn an_api_group_without_clusters_is_not_installed_either() {
    // A group that exists but does not serve `clusters` (an older or partial install).
    let (fake, store) = setup();
    fake.set_serves_clusters(false);
    let err = store
        .ensure(&id(), &cnpg(DeletionPolicy::Retain))
        .await
        .unwrap_err();
    assert_eq!(err.class(), ErrorClass::Unsupported);
    assert!(fake.writes().is_empty());
}

#[tokio::test]
async fn a_cluster_that_is_not_ours_is_never_written_to() {
    let (fake, store) = setup();
    fake.put(
        NS,
        "coder-db",
        json!({"metadata": {"labels": {"app.kubernetes.io/managed-by": "Helm"}}, "spec": {"instances": 1}}),
    );
    let before = fake.get(NS, "coder-db").unwrap();
    let err = store
        .ensure(&id(), &cnpg(DeletionPolicy::Delete))
        .await
        .unwrap_err();
    assert_eq!(err.class(), ErrorClass::Invalid, "{err}");
    assert!(err.to_string().contains("coder-db"), "{err}");
    assert!(fake.writes().is_empty());
    assert_eq!(fake.get(NS, "coder-db").unwrap(), before);

    // Nor does a release touch it, whatever the policy.
    let outcome = store
        .release(&id(), aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap();
    assert!(!outcome.existed && !outcome.retained);
    assert!(fake.writes().is_empty());
    assert!(fake.get(NS, "coder-db").is_some());
}

#[tokio::test]
async fn another_services_cluster_is_not_ours_for_this_one() {
    let (fake, store) = setup();
    fake.put(NS, "coder-db", ours("someone-else", "Retain"));
    let err = store
        .ensure(&id(), &cnpg(DeletionPolicy::Retain))
        .await
        .unwrap_err();
    assert_eq!(err.class(), ErrorClass::Invalid);
    assert!(fake.writes().is_empty());
}

#[tokio::test]
async fn retain_keeps_the_cluster_and_strips_owners_and_delete_removes_it() {
    let (fake, store) = setup();
    // Retain: ours, with an owner reference somebody added.
    let mut kept = ours("coder", "Retain");
    kept["metadata"]["ownerReferences"] = json!([{"apiVersion": "agents.vymalo.com/v1alpha1",
        "kind": "AgentService", "name": "coder", "uid": "u"}]);
    fake.put(NS, "coder-db", kept);
    let outcome = store
        .release(&id(), aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap();
    assert!(outcome.existed && outcome.retained);
    let object = fake.get(NS, "coder-db").unwrap();
    assert!(
        object["metadata"].get("ownerReferences").is_none(),
        "{object}"
    );
    assert!(fake.calls().iter().all(|c| c.method != "DELETE"));

    // A second release of a retained Cluster says the same and writes nothing more.
    fake.clear_calls();
    let again = store
        .release(&id(), aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap();
    assert!(again.existed && again.retained);
    assert!(fake.writes().is_empty(), "{:?}", fake.writes());

    // Delete.
    fake.put(NS, "coder-db", ours("coder", "Delete"));
    let outcome = store
        .release(&id(), aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap();
    assert!(outcome.existed && !outcome.retained);
    assert!(fake.get(NS, "coder-db").is_none());
    assert!(
        !store
            .release(&id(), aap_ports::DeletionPolicy::Delete)
            .await
            .unwrap()
            .existed,
        "the second release finds nothing"
    );
}

#[tokio::test]
async fn a_policy_that_is_not_read_keeps_the_data() {
    let (fake, store) = setup();
    let mut cluster = ours("coder", "garbage");
    cluster["metadata"]["annotations"] = json!({});
    fake.put(NS, "coder-db", cluster);
    let outcome = store
        .release(&id(), aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap();
    assert!(outcome.existed && outcome.retained);
    assert!(fake.get(NS, "coder-db").is_some());
}

#[tokio::test]
async fn releasing_without_the_api_is_a_success_with_nothing_there() {
    let (fake, store) = setup();
    fake.set_installed(false);
    let outcome = store
        .release(&id(), aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap();
    assert!(!outcome.existed && !outcome.retained);
    assert!(fake.writes().is_empty());
}

#[tokio::test]
async fn a_referenced_secret_is_served_with_no_call_at_all() {
    let (fake, store) = setup();
    let spec = StoreSpec {
        owner: OwnerHandle::none(),
        deletion: DeletionPolicy::Delete,
        kind: StoreKind::Secret(SecretRef::new("coder-db-uri", "uri")),
    };
    let status = store.ensure(&id(), &spec).await.unwrap();
    assert_eq!(status.state, StoreState::SecretReferenced);
    assert_eq!(status.connection, SecretRef::new("coder-db-uri", "uri"));
    let outcome = store
        .release(&id(), aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap();
    assert!(outcome.existed && !outcome.retained);
    // Only the release looks for a Cluster of that name; nothing is written.
    assert!(fake.writes().is_empty());
}

#[tokio::test]
async fn a_failing_api_server_is_transient_and_a_refusal_is_invalid() {
    let (fake, store) = setup();
    fake.fail_with(Some(503));
    let err = store
        .ensure(&id(), &cnpg(DeletionPolicy::Retain))
        .await
        .unwrap_err();
    assert_eq!(err.class(), ErrorClass::Transient, "{err}");
    let err = store
        .release(&id(), aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap_err();
    assert_eq!(err.class(), ErrorClass::Transient, "{err}");
    fake.fail_with(Some(403));
    let err = store
        .ensure(&id(), &cnpg(DeletionPolicy::Retain))
        .await
        .unwrap_err();
    assert_eq!(
        err.class(),
        ErrorClass::Transient,
        "a missing right is retried like an outage"
    );
}

#[tokio::test]
async fn nothing_it_writes_names_a_secret_value() {
    let (_fake, store) = setup();
    store
        .ensure(&id(), &cnpg(DeletionPolicy::Retain))
        .await
        .unwrap();
    let text = store.plain_text(&id()).await.unwrap();
    assert!(text.contains(&"coder-db".to_owned()));
    // The connection Secret is a reference in the status the controller reports, never in the Cluster.
    assert!(!text.iter().any(|t| t.contains("coder-db-app")), "{text:?}");
    assert!(!text.contains(&"managedFields".to_owned()));
}

fn reference(database: Option<&str>, secret: SecretRef) -> StoreSpec {
    StoreSpec {
        owner: OwnerHandle::new("an owner this provisioner must not use"),
        deletion: DeletionPolicy::Delete,
        kind: StoreKind::CnpgRef(CnpgRefSpec {
            cluster: "pg".to_owned(),
            database: database.map(str::to_owned),
            secret,
        }),
    }
}

#[tokio::test]
async fn a_missing_cluster_fails_closed_and_names_it() {
    let (fake, store) = setup();
    let err = store
        .ensure(
            &id(),
            &reference(None, aap_ports::shared_postgres_connection("coder")),
        )
        .await
        .unwrap_err();
    assert_eq!(err.class(), ErrorClass::Invalid);
    assert!(err.to_string().contains("Cluster pg"), "{err}");
    assert!(fake.writes().is_empty());
}

#[tokio::test]
async fn a_database_is_ready_when_cloudnativepg_applied_it_and_names_the_secret_it_was_given() {
    let (fake, store) = setup();
    fake.put(NS, "pg", json!({"spec": {"instances": 1}}));
    fake.set_status(NS, "pg", healthy(1));
    let secret = SecretRef::new("orders-owner", "uri");
    let spec = reference(Some("orders"), secret.clone());

    let err = store.ensure(&id(), &spec).await.unwrap_err();
    assert_eq!(err.class(), ErrorClass::Invalid, "no such Database");
    assert!(err.to_string().contains("Database orders"), "{err}");

    fake.put_database(NS, "orders", "pg", false);
    let status = store.ensure(&id(), &spec).await.unwrap();
    assert_eq!(status.state, StoreState::ClusterNotReady, "not applied yet");
    assert_eq!(status.connection, secret);

    fake.put_database(NS, "orders", "pg", true);
    assert_eq!(
        store.ensure(&id(), &spec).await.unwrap().state,
        StoreState::ClusterReady
    );
    assert!(fake.writes().is_empty());
}

#[tokio::test]
async fn a_database_of_another_cluster_is_refused() {
    let (fake, store) = setup();
    fake.put(NS, "pg", json!({"spec": {"instances": 1}}));
    fake.put_database(NS, "orders", "other", true);
    let err = store
        .ensure(
            &id(),
            &reference(Some("orders"), SecretRef::new("s", "uri")),
        )
        .await
        .unwrap_err();
    assert_eq!(err.class(), ErrorClass::Invalid);
    assert!(err.to_string().contains("other"), "{err}");
}

#[tokio::test]
async fn a_database_that_names_no_cluster_is_refused() {
    let (fake, store) = setup();
    fake.put(NS, "pg", json!({"spec": {"instances": 1}}));
    fake.put_database_without_cluster(NS, "orders");
    let err = store
        .ensure(
            &id(),
            &reference(Some("orders"), SecretRef::new("s", "uri")),
        )
        .await
        .unwrap_err();
    assert_eq!(err.class(), ErrorClass::Invalid);
    assert!(err.to_string().contains("names no Cluster"), "{err}");
    assert!(fake.writes().is_empty());
}

const OWNER: &str = r#"{"apiVersion":"agents.vymalo.com/v1alpha1","kind":"AgentService","name":"coder","uid":"u-1"}"#;

fn made(deletion: DeletionPolicy) -> StoreSpec {
    let mut spec = reference(None, aap_ports::shared_postgres_connection("coder"));
    spec.owner = OwnerHandle::new(OWNER);
    spec.deletion = deletion;
    spec
}

fn with_cluster(fake: &Fake) {
    fake.put(NS, "pg", json!({"spec": {"instances": 1, "managed": {"roles": [{"name": "other", "ensure": "present"}]}}}));
    fake.set_status(NS, "pg", healthy(1));
}

#[tokio::test]
async fn the_operator_makes_the_secret_the_role_and_the_database_and_never_reads_a_secret() {
    let (fake, store) = setup();
    with_cluster(&fake);
    let status = store
        .ensure(&id(), &made(DeletionPolicy::Retain))
        .await
        .unwrap();
    assert_eq!(
        status.state,
        StoreState::ClusterNotReady,
        "the Database is not applied yet"
    );
    assert_eq!(status.connection, SecretRef::new("coder-db", "uri"));

    let secret = fake.secret(NS, "coder-db").unwrap();
    assert_eq!(secret["type"], "kubernetes.io/basic-auth");
    assert_eq!(secret["metadata"]["ownerReferences"][0]["uid"], "u-1");
    let password = secret["stringData"]["password"].as_str().unwrap();
    assert_eq!(password.len(), 40);
    assert_eq!(
        secret["stringData"]["uri"],
        format!("postgresql://coder:{password}@pg-rw.aap-test.svc:5432/coder")
    );

    let cluster = fake.get(NS, "pg").unwrap();
    let roles = cluster["spec"]["managed"]["roles"].as_array().unwrap();
    assert_eq!(roles[0]["name"], "other", "the roles of others stay");
    assert_eq!(roles[1]["name"], "coder");
    assert_eq!(roles[1]["passwordSecret"]["name"], "coder-db");
    assert_eq!(roles[1]["ensure"], "present");

    let db = fake.database(NS, "coder-db").unwrap();
    assert_eq!(db["spec"]["cluster"]["name"], "pg");
    assert_eq!(db["spec"]["owner"], "coder");
    assert_eq!(db["spec"]["databaseReclaimPolicy"], "retain");
    assert!(db["metadata"].get("ownerReferences").is_none());

    // Nothing the provisioner sent or the errors say holds the password.
    for call in fake
        .calls()
        .iter()
        .filter(|c| !c.path.ends_with("/secrets"))
    {
        assert!(
            !format!("{:?}", call.body).contains(password),
            "{}",
            call.path
        );
    }
    assert!(
        fake.calls()
            .iter()
            .all(|c| !(c.method == "GET" && c.path.contains("/secrets"))),
        "no Secret is read"
    );
}

#[tokio::test]
async fn a_second_ensure_keeps_the_secret_and_the_role_and_is_ready_when_cloudnativepg_says_so() {
    let (fake, store) = setup();
    with_cluster(&fake);
    let spec = made(DeletionPolicy::Retain);
    store.ensure(&id(), &spec).await.unwrap();
    let password = fake.secret(NS, "coder-db").unwrap()["stringData"]["password"].clone();
    fake.clear_calls();
    fake.set_database_applied(NS, "coder-db");
    let status = store.ensure(&id(), &spec).await.unwrap();
    assert_eq!(status.state, StoreState::ClusterReady);
    assert_eq!(
        fake.secret(NS, "coder-db").unwrap()["stringData"]["password"],
        password
    );
    assert!(
        !fake.writes().iter().any(|c| c.path.contains("/clusters/")),
        "the role entry is already there: the Cluster is not written again"
    );
}

#[tokio::test]
async fn a_missing_cluster_creates_nothing() {
    let (fake, store) = setup();
    let err = store
        .ensure(&id(), &made(DeletionPolicy::Retain))
        .await
        .unwrap_err();
    assert_eq!(err.class(), ErrorClass::Invalid);
    assert!(fake.writes().is_empty());
    assert!(fake.secret(NS, "coder-db").is_none());
}

#[tokio::test]
async fn a_foreign_role_database_or_reserved_name_is_refused_before_anything_is_written() {
    let (fake, store) = setup();
    with_cluster(&fake);
    // A managed role of that name that is not ours.
    fake.put(
        NS,
        "pg",
        json!({"spec": {"managed": {"roles": [{"name": "coder", "comment": "not ours"}]}}}),
    );
    let err = store
        .ensure(&id(), &made(DeletionPolicy::Delete))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not this operator's"), "{err}");
    assert!(fake.writes().is_empty());
    // A Database of that name that is not ours.
    with_cluster(&fake);
    fake.put_database(NS, "coder-db", "pg", true);
    let err = store
        .ensure(&id(), &made(DeletionPolicy::Delete))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not managed by"), "{err}");
    assert!(fake.writes().is_empty());
    // A reserved name.
    let err = store
        .ensure(&StoreId::new(NS, "postgres"), &made(DeletionPolicy::Delete))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("reserved"), "{err}");
    assert!(fake.writes().is_empty());
}

#[tokio::test]
async fn delete_drops_the_database_the_role_and_the_secret_and_leaves_the_roles_of_others() {
    let (fake, store) = setup();
    with_cluster(&fake);
    let spec = made(DeletionPolicy::Delete);
    store.ensure(&id(), &spec).await.unwrap();
    let out = store
        .release(&id(), aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap();
    assert!(out.existed && !out.retained);
    assert!(fake.database(NS, "coder-db").is_none());
    assert!(fake.secret(NS, "coder-db").is_none());
    let roles = fake.get(NS, "pg").unwrap()["spec"]["managed"]["roles"].clone();
    assert_eq!(roles[0], json!({"name": "other", "ensure": "present"}));
    assert_eq!(roles[1]["ensure"], "absent");
    assert!(
        !store
            .release(&id(), aap_ports::DeletionPolicy::Delete)
            .await
            .unwrap()
            .existed,
        "a second release finds nothing"
    );
}

#[tokio::test]
async fn retain_keeps_all_and_marks_it_and_purge_drops_it_only_when_marked() {
    let (fake, store) = setup();
    with_cluster(&fake);
    let spec = made(DeletionPolicy::Retain);
    store.ensure(&id(), &spec).await.unwrap();
    assert!(
        !store.purge(&id()).await.unwrap().existed,
        "a running service's database is never purged"
    );
    let out = store
        .release(&id(), aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap();
    assert!(out.existed && out.retained);
    assert!(fake.database(NS, "coder-db").is_some());
    let kept = store.retained(NS).await.unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].id, id());
    // Coming back claims it again.
    store.ensure(&id(), &spec).await.unwrap();
    assert!(store.retained(NS).await.unwrap().is_empty());
    store
        .release(&id(), aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap();
    let out = store.purge(&id()).await.unwrap();
    assert!(out.existed);
    assert!(fake.database(NS, "coder-db").is_none());
    assert!(fake.secret(NS, "coder-db").is_none());
}

#[tokio::test]
async fn a_database_of_someone_else_is_never_released() {
    let (fake, store) = setup();
    with_cluster(&fake);
    fake.put_database(NS, "coder-db", "pg", true);
    assert!(
        !store
            .release(&id(), aap_ports::DeletionPolicy::Delete)
            .await
            .unwrap()
            .existed
    );
    assert!(fake.database(NS, "coder-db").is_some());
    assert!(fake.writes().is_empty());
}

// The cleanup of the `ensure: absent` role entries a deleted agent leaves in a Cluster of someone else.

/// A Cluster that holds the entry of the deleted service `coder` as `ensure: absent`, and the entry of `other`. Returns when
/// the entry was made absent.
async fn with_absent_role(fake: &Fake, store: &CnpgStore) -> i64 {
    with_cluster(fake);
    store
        .ensure(&id(), &made(DeletionPolicy::Delete))
        .await
        .unwrap();
    store
        .release(&id(), aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap();
    since_of(fake)
}

fn roles(fake: &Fake) -> Vec<Value> {
    fake.get(NS, "pg").unwrap()["spec"]["managed"]["roles"]
        .as_array()
        .unwrap()
        .clone()
}

/// When the entry of `coder` was made absent, from its comment.
fn since_of(fake: &Fake) -> i64 {
    let roles = roles(fake);
    let comment = roles[1]["comment"].as_str().unwrap();
    comment.rsplit('=').next().unwrap().parse().unwrap()
}

fn dropped(fake: &Fake) {
    let mut cluster = healthy(1);
    cluster["managedRolesStatus"] = json!({"byStatus": {"reconciled": ["other", "coder"]}});
    fake.set_status(NS, "pg", cluster);
}

const LATER: i64 = 600;

#[tokio::test]
async fn an_absent_entry_that_is_still_listed_as_pending_is_kept() {
    let (fake, store) = setup();
    let since = with_absent_role(&fake, &store).await;
    let mut status = healthy(1);
    status["managedRolesStatus"] =
        json!({"byStatus": {"pending-reconciliation": ["coder"], "reconciled": ["other"]}});
    fake.set_status(NS, "pg", status);
    fake.clear_calls();
    assert!(store.clean_up(NS, since + LATER).await.unwrap().is_empty());
    assert_eq!(roles(&fake).len(), 2);
    assert!(fake.writes().is_empty());
}

#[tokio::test]
async fn a_role_that_could_not_be_dropped_keeps_its_entry() {
    let (fake, store) = setup();
    let since = with_absent_role(&fake, &store).await;
    let mut status = healthy(1);
    status["managedRolesStatus"] = json!({"byStatus": {"reconciled": ["coder"]}, "cannotReconcile": {"coder": ["role owns objects"]}});
    fake.set_status(NS, "pg", status);
    assert!(store.clean_up(NS, since + LATER).await.unwrap().is_empty());
    assert_eq!(roles(&fake).len(), 2);
}

#[tokio::test]
async fn a_dropped_role_loses_its_entry_after_the_grace_and_the_roles_of_others_stay() {
    let (fake, store) = setup();
    let since = with_absent_role(&fake, &store).await;
    dropped(&fake);
    fake.clear_calls();
    assert!(
        store
            .clean_up(NS, since + LATER - 1)
            .await
            .unwrap()
            .is_empty(),
        "a status written before the change may be old"
    );
    assert!(fake.writes().is_empty());
    assert_eq!(
        store.clean_up(NS, since + LATER).await.unwrap(),
        [format!("{NS}/coder")]
    );
    assert_eq!(
        roles(&fake),
        [json!({"name": "other", "ensure": "present"})]
    );
    let patch = &fake.writes()[0];
    assert!(
        patch.content_type.contains("merge-patch"),
        "{}",
        patch.content_type
    );
    assert!(
        patch.body.as_ref().unwrap()["metadata"]["resourceVersion"].is_string(),
        "guarded by the version that was read"
    );
    fake.clear_calls();
    assert!(store.clean_up(NS, since + LATER).await.unwrap().is_empty());
    assert!(fake.writes().is_empty(), "nothing left to remove");
}

#[tokio::test]
async fn a_cluster_that_is_not_healthy_keeps_its_entries() {
    let (fake, store) = setup();
    let since = with_absent_role(&fake, &store).await;
    let mut status = json!({"phase": "Setting up primary", "readyInstances": 0});
    status["managedRolesStatus"] = json!({"byStatus": {"reconciled": ["coder"]}});
    fake.set_status(NS, "pg", status);
    assert!(store.clean_up(NS, since + LATER).await.unwrap().is_empty());
    assert_eq!(roles(&fake).len(), 2);
}

#[tokio::test]
async fn an_entry_that_is_not_ours_is_never_touched() {
    let (fake, store) = setup();
    let mut status = healthy(1);
    status["managedRolesStatus"] =
        json!({"byStatus": {"reconciled": ["theirs", "unmarked", "elsewhere", "fake"]}});
    let foreign = vec![
        json!({"name": "theirs", "ensure": "absent", "comment": "someone else"}),
        json!({"name": "unmarked", "ensure": "absent"}),
        // Our mark, but for a service of another namespace.
        json!({"name": "elsewhere", "ensure": "absent", "comment": "aap-operator: other-ns/elsewhere; absent-since=0"}),
        // Our mark on another name.
        json!({"name": "fake", "ensure": "absent", "comment": "aap-operator: aap-test/coder; absent-since=0"}),
        json!({"name": "live", "ensure": "present", "comment": "aap-operator: aap-test/live"}),
    ];
    fake.put(
        NS,
        "pg",
        json!({"spec": {"instances": 1, "managed": {"roles": foreign}}}),
    );
    fake.set_status(NS, "pg", status);
    assert!(store.clean_up(NS, i64::MAX / 2).await.unwrap().is_empty());
    assert_eq!(roles(&fake).len(), 5);
    assert!(fake.writes().is_empty());
}

#[tokio::test]
async fn a_conflict_is_read_again_and_retried_and_a_third_is_returned() {
    let (fake, store) = setup();
    let since = with_absent_role(&fake, &store).await;
    dropped(&fake);
    fake.conflict_next_patches(1);
    fake.clear_calls();
    assert_eq!(
        store.clean_up(NS, since + LATER).await.unwrap(),
        [format!("{NS}/coder")]
    );
    let patches = fake.writes().len();
    assert_eq!(patches, 2, "the first was refused, the second went through");
    assert_eq!(roles(&fake).len(), 1);

    let (fake, store) = setup();
    let since = with_absent_role(&fake, &store).await;
    dropped(&fake);
    fake.conflict_next_patches(3);
    let err = store.clean_up(NS, since + LATER).await.unwrap_err();
    assert_eq!(err.class(), ErrorClass::Conflict);
    assert_eq!(
        roles(&fake).len(),
        2,
        "nothing was removed; the next sweep tries again"
    );
}

#[tokio::test]
async fn without_cloudnativepg_there_is_nothing_to_clean() {
    let (fake, store) = setup();
    fake.set_installed(false);
    assert!(store.clean_up(NS, i64::MAX / 2).await.unwrap().is_empty());
    assert!(fake.writes().is_empty());
}

#[tokio::test]
async fn an_entry_made_absent_before_the_stamp_is_stamped_then_reaped_and_a_foreign_one_is_left() {
    let (fake, store) = setup();
    with_cluster(&fake);
    let foreign = json!({"name": "theirs", "ensure": "absent", "comment": "someone else"});
    fake.put(NS, "pg", json!({"spec": {"instances": 1, "managed": {"roles": [
        {"name": "other", "ensure": "present"},
        {"name": "coder", "ensure": "absent", "comment": "aap-operator: aap-test/coder", "login": true},
        foreign,
    ]}}}));
    let mut status = healthy(1);
    status["managedRolesStatus"] = json!({"byStatus": {"reconciled": ["coder", "theirs"]}});
    fake.set_status(NS, "pg", status);
    // First sweep: it only stamps, and nothing is removed.
    assert!(store.clean_up(NS, 5_000).await.unwrap().is_empty());
    assert_eq!(
        roles(&fake)[1]["comment"],
        "aap-operator: aap-test/coder; absent-since=5000"
    );
    assert_eq!(roles(&fake).len(), 3);
    // Within the grace: still there. After it: reaped; the foreign entry stays.
    assert!(store.clean_up(NS, 5_000 + 599).await.unwrap().is_empty());
    assert_eq!(
        store.clean_up(NS, 5_000 + 600).await.unwrap(),
        [format!("{NS}/coder")]
    );
    let left = roles(&fake);
    assert_eq!(left.len(), 2);
    assert_eq!(left[1]["name"], "theirs");
    assert_eq!(left[1]["comment"], "someone else");
}

#[tokio::test]
async fn a_present_retain_keeps_the_database_and_turns_its_reclaim_policy_to_retain() {
    // Applied with `Delete`, released with the policy the service has now: `Retain`. The Database stays, and what CloudNativePG reads
    // when the object goes later says `retain` too, or the data would still be dropped.
    let (fake, store) = setup();
    with_cluster(&fake);
    store
        .ensure(&id(), &made(DeletionPolicy::Delete))
        .await
        .unwrap();
    assert_eq!(
        fake.database(NS, "coder-db").unwrap()["spec"]["databaseReclaimPolicy"],
        "delete"
    );
    let out = store.release(&id(), DeletionPolicy::Retain).await.unwrap();
    assert!(out.existed && out.retained);
    let db = fake.database(NS, "coder-db").unwrap();
    assert_eq!(db["spec"]["databaseReclaimPolicy"], "retain");
    assert_eq!(
        db["metadata"]["annotations"]["agents.vymalo.com/deletion-policy"],
        "Retain"
    );
    assert!(db["metadata"]["annotations"]["agents.vymalo.com/retained-at"].is_string());
}

#[tokio::test]
async fn a_present_retain_keeps_a_cluster_that_was_applied_with_delete() {
    let (fake, store) = setup();
    store
        .ensure(&id(), &cnpg(DeletionPolicy::Delete))
        .await
        .unwrap();
    let out = store.release(&id(), DeletionPolicy::Retain).await.unwrap();
    assert!(out.existed && out.retained);
    assert!(fake.get(NS, "coder-db").is_some(), "the Cluster stays");
}

#[tokio::test]
async fn a_present_delete_does_not_drop_what_was_applied_with_retain() {
    // The remembered policy still counts: both must say `Delete`.
    let (fake, store) = setup();
    with_cluster(&fake);
    store
        .ensure(&id(), &made(DeletionPolicy::Retain))
        .await
        .unwrap();
    let out = store.release(&id(), DeletionPolicy::Delete).await.unwrap();
    assert!(out.retained);
    assert!(fake.database(NS, "coder-db").is_some());
}

#[tokio::test]
async fn a_kept_cluster_carries_retain_and_is_dropped_only_after_a_later_agent_took_it_over() {
    let (fake, store) = setup();
    store
        .ensure(&id(), &cnpg(DeletionPolicy::Delete))
        .await
        .unwrap();
    store.release(&id(), DeletionPolicy::Retain).await.unwrap();
    let c = fake.get(NS, "coder-db").unwrap();
    assert_eq!(
        c["metadata"]["annotations"]["agents.vymalo.com/deletion-policy"],
        "Retain"
    );
    assert!(c["metadata"]["annotations"]["agents.vymalo.com/retained-at"].is_string());
    // An agent of the same name whose config never resolved: no ensure ran, and `Delete` drops nothing that is marked.
    let again = store.release(&id(), DeletionPolicy::Delete).await.unwrap();
    assert!(again.existed && again.retained);
    assert!(fake.get(NS, "coder-db").is_some(), "kept");
    // The later agent is ensured with `Delete`: it writes its policy and takes the mark off. Then it is deleted: gone.
    store
        .ensure(&id(), &cnpg(DeletionPolicy::Delete))
        .await
        .unwrap();
    let c = fake.get(NS, "coder-db").unwrap();
    assert_eq!(
        c["metadata"]["annotations"]["agents.vymalo.com/deletion-policy"],
        "Delete"
    );
    assert!(
        c["metadata"]["annotations"]
            .get("agents.vymalo.com/retained-at")
            .is_none_or(Value::is_null)
    );
    let out = store.release(&id(), DeletionPolicy::Delete).await.unwrap();
    assert!(out.existed && !out.retained);
    assert!(fake.get(NS, "coder-db").is_none());
}

#[tokio::test]
async fn a_kept_database_carries_retain_in_one_write_with_its_mark_and_is_dropped_only_after_a_later_agent_took_it_over()
 {
    let (fake, store) = setup();
    with_cluster(&fake);
    store
        .ensure(&id(), &made(DeletionPolicy::Delete))
        .await
        .unwrap();
    fake.clear_calls();
    store.release(&id(), DeletionPolicy::Retain).await.unwrap();
    // The policy, the reclaim policy and the mark are in the same write, so that a stop between two writes cannot leave a mark with a
    // `Delete` beside it, or a `Retain` with no mark.
    let writes: Vec<_> = fake
        .writes()
        .into_iter()
        .filter(|c| c.path.contains("/databases/"))
        .collect();
    assert_eq!(writes.len(), 1, "{writes:?}");
    let body = writes[0].body.clone().unwrap();
    assert_eq!(body["spec"]["databaseReclaimPolicy"], "retain");
    assert_eq!(
        body["metadata"]["annotations"]["agents.vymalo.com/deletion-policy"],
        "Retain"
    );
    assert!(body["metadata"]["annotations"]["agents.vymalo.com/retained-at"].is_string());
    // No ensure in between: a release with `Delete` leaves it.
    let again = store.release(&id(), DeletionPolicy::Delete).await.unwrap();
    assert!(again.retained);
    assert!(fake.database(NS, "coder-db").is_some());
    // Taken over by an ensure with `Delete`, then released: gone.
    store
        .ensure(&id(), &made(DeletionPolicy::Delete))
        .await
        .unwrap();
    let db = fake.database(NS, "coder-db").unwrap();
    assert_eq!(db["spec"]["databaseReclaimPolicy"], "delete");
    assert!(
        db["metadata"]["annotations"]
            .get("agents.vymalo.com/retained-at")
            .is_none_or(Value::is_null)
    );
    store.release(&id(), DeletionPolicy::Delete).await.unwrap();
    assert!(fake.database(NS, "coder-db").is_none());
}

#[tokio::test]
async fn the_mark_beside_the_note_delete_keeps_a_cluster_and_a_database() {
    // The note says `Delete`, and the mark says that no later agent has taken the data over: the mark wins, so a store that ignores the
    // mark (its note is the only thing it reads) is red here. A note of `Retain` would hide it.
    let (fake, store) = setup();
    let mut cluster = ours("coder", "Delete");
    cluster["metadata"]["annotations"]["agents.vymalo.com/retained-at"] = json!("1");
    fake.put(NS, "coder-db", cluster);
    let out = store.release(&id(), DeletionPolicy::Delete).await.unwrap();
    assert!(out.existed && out.retained, "the marked Cluster is kept");
    assert!(fake.get(NS, "coder-db").is_some());

    let (fake, store) = setup();
    with_cluster(&fake);
    fake.put_database_object(
        NS,
        "coder-db",
        json!({
            "metadata": {
                "name": "coder-db", "namespace": NS, "generation": 1,
                "labels": {"app.kubernetes.io/managed-by": "aap-operator", "app.kubernetes.io/instance": "coder"},
                "annotations": {
                    "agents.vymalo.com/deletion-policy": "Delete",
                    "agents.vymalo.com/retained-at": "1",
                },
            },
            "spec": {"cluster": {"name": "pg"}, "name": "coder", "owner": "coder", "databaseReclaimPolicy": "delete"},
        }),
    );
    let out = store.release(&id(), DeletionPolicy::Delete).await.unwrap();
    assert!(out.existed && out.retained, "the marked Database is kept");
    assert!(fake.database(NS, "coder-db").is_some());
}
