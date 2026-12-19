//! A database the operator makes on a CloudNativePG `Cluster` that someone else made (AD-024, proposed amendment).
//!
//! For `cnpgRef: {cluster}` the operator makes, for the service `<name>`:
//!
//! * the Secret `<name>-db` (`kubernetes.io/basic-auth`: `username`, `password`, `uri`), with a password it generates;
//! * an entry `<name>` in the Cluster's `spec.managed.roles`, whose `passwordSecret` is that Secret, so CloudNativePG makes the role;
//! * the `Database` object `<name>-db`, owned by that role.
//!
//! **Why the role goes through `spec.managed.roles`, not SQL.** SQL needs an administrator credential of the Cluster, which is a Secret
//! the operator has no right to read, or one more credential in its pod for each cluster. `managed.roles` needs only the `get` and
//! `patch` on `clusters` the operator already has. *Verified 2026-12-19* in CloudNativePG `main`, `api/v1/cluster_types.go`:
//! `ManagedConfiguration.Roles` carries no `+listType=map` marker, so server-side apply would treat the list as one value and replace
//! the roles of others. The entry is changed by a merge patch of the whole list, read first and guarded by `resourceVersion`.
//!
//! Only entries and objects that carry this operator's mark are ever changed. Pure functions here, the calls in `lib.rs`.

use aap_ports::{DeletionPolicy, OwnerHandle, StoreId};
use k8s_openapi::api::core::v1::Secret;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{ObjectMeta, OwnerReference};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::cluster::{
    DELETION_POLICY_ANNOTATION, INSTANCE_LABEL, MANAGED_BY_LABEL, MANAGED_BY_VALUE, NAME_LABEL,
};

/// The key of the connection string in the Secret.
pub const URI_KEY: &str = "uri";
const PASSWORD_LEN: usize = 40;
const ALPHABET: &[u8; 62] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
/// Names a service may not take: they are roles or databases of PostgreSQL or CloudNativePG.
const RESERVED: [&str; 7] = [
    "postgres",
    "app",
    "streaming_replica",
    "template0",
    "template1",
    "cnpg_pooler_pgbouncer",
    "pgbouncer",
];

/// The `Database` object, and the Secret, of a service: `<service>-db`.
pub fn object_name(service: &str) -> String {
    format!("{service}-db")
}

/// Why a service may not have a database made for it, if it may not.
pub fn refuse_name(service: &str) -> Option<String> {
    (RESERVED.contains(&service) || service.starts_with("pg-")).then(|| {
        format!(
            "the name {service:?} is reserved by PostgreSQL or CloudNativePG; rename the service"
        )
    })
}

/// A password. No `Debug` prints it.
pub struct Password(String);

impl std::fmt::Debug for Password {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Password(..)")
    }
}

impl Password {
    /// 40 letters and digits (about 238 bits) from the operating system's generator, without modulo bias.
    ///
    /// # Errors
    ///
    /// The generator failed.
    pub fn generate() -> Result<Self, getrandom::Error> {
        let mut out = String::with_capacity(PASSWORD_LEN);
        let mut buf = [0u8; 64];
        while out.len() < PASSWORD_LEN {
            getrandom::getrandom(&mut buf)?;
            for &b in &buf {
                // 248 is the largest multiple of 62 that fits a byte: a larger byte is dropped.
                if b < 248 && out.len() < PASSWORD_LEN {
                    out.push(char::from(ALPHABET[usize::from(b) % ALPHABET.len()]));
                }
            }
        }
        Ok(Self(out))
    }

    /// A password of a test's choosing.
    #[cfg(test)]
    pub fn fixed(text: &str) -> Self {
        Self(text.to_owned())
    }
}

/// The `AgentService` that owns the Secret, from the handle the Kubernetes runtime provider makes.
#[derive(Deserialize)]
struct Owner {
    #[serde(rename = "apiVersion")]
    api_version: String,
    kind: String,
    name: String,
    uid: String,
}

fn owner_of(handle: &OwnerHandle) -> Option<Owner> {
    let o: Owner = serde_json::from_str(handle.token()).ok()?;
    [&o.api_version, &o.kind, &o.name, &o.uid]
        .iter()
        .all(|s| !s.is_empty())
        .then_some(o)
}

/// The Secret to create. It is owned by the `AgentService` (no `blockOwnerDeletion`: that needs a right on its finalizers), so the
/// garbage collector deletes it with the service.
pub fn secret(id: &StoreId, owner: &OwnerHandle, cluster: &str, password: &Password) -> Secret {
    let service = id.name();
    let uri = format!(
        "postgresql://{service}:{}@{cluster}-rw.{}.svc:5432/{service}",
        password.0,
        id.scope()
    );
    Secret {
        metadata: ObjectMeta {
            name: Some(object_name(service)),
            namespace: Some(id.scope().to_owned()),
            labels: Some([(MANAGED_BY_LABEL.to_owned(), MANAGED_BY_VALUE.to_owned())].into()),
            owner_references: owner_of(owner).map(|o| {
                vec![OwnerReference {
                    api_version: o.api_version,
                    kind: o.kind,
                    name: o.name,
                    uid: o.uid,
                    controller: Some(true),
                    block_owner_deletion: None,
                }]
            }),
            ..ObjectMeta::default()
        },
        type_: Some("kubernetes.io/basic-auth".to_owned()),
        string_data: Some(
            [
                ("username".to_owned(), service.to_owned()),
                ("password".to_owned(), password.0.clone()),
                (URI_KEY.to_owned(), uri),
            ]
            .into(),
        ),
        ..Secret::default()
    }
}

/// The mark in the comment of a role entry: whose it is.
pub fn role_mark(id: &StoreId) -> String {
    format!("aap-operator: {}/{}", id.scope(), id.name())
}

/// The entry of `spec.managed.roles` for a service; `present` false makes it `ensure: absent`.
pub fn role_entry(id: &StoreId, present: bool) -> Value {
    json!({
        "name": id.name(),
        "comment": role_mark(id),
        "ensure": if present { "present" } else { "absent" },
        "login": true,
        "passwordSecret": {"name": object_name(id.name())},
    })
}

/// The roles of the Cluster with the service's entry set, or `None` when nothing changes.
///
/// # Errors
///
/// An entry of that name that does not carry this service's mark: it is someone else's, and is never changed.
pub fn with_role(
    roles: &[Value],
    id: &StoreId,
    present: bool,
) -> Result<Option<Vec<Value>>, String> {
    let entry = role_entry(id, present);
    let mut out = roles.to_vec();
    match roles.iter().position(|r| r["name"] == id.name()) {
        Some(i) if roles[i]["comment"] != json!(role_mark(id)) => Err(format!(
            "the Cluster already has a managed role {:?} that is not this operator's; nothing was changed (rename the service)",
            id.name()
        )),
        Some(i) if roles[i] == entry => Ok(None),
        Some(i) => {
            out[i] = entry;
            Ok(Some(out))
        }
        None if present => {
            out.push(entry);
            Ok(Some(out))
        }
        None => Ok(None),
    }
}

/// The `Database` to apply. It is data, so it has no owner reference; `deletion` becomes its `databaseReclaimPolicy`.
pub fn database(id: &StoreId, deletion: DeletionPolicy, cluster: &str) -> Value {
    let name = object_name(id.name());
    let (policy, label) = match deletion {
        DeletionPolicy::Delete => ("delete", "Delete"),
        DeletionPolicy::Retain => ("retain", "Retain"),
    };
    json!({
        "apiVersion": crate::cluster::API_VERSION,
        "kind": crate::cluster::DATABASE_KIND,
        "metadata": {
            "name": name,
            "namespace": id.scope(),
            "labels": {
                NAME_LABEL: name,
                INSTANCE_LABEL: id.name(),
                MANAGED_BY_LABEL: MANAGED_BY_VALUE,
            },
            "annotations": {DELETION_POLICY_ANNOTATION: label},
        },
        "spec": {
            "cluster": {"name": cluster},
            "name": id.name(),
            "owner": id.name(),
            "ensure": "present",
            "databaseReclaimPolicy": policy,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id() -> StoreId {
        StoreId::new("ns", "orders")
    }

    #[test]
    fn a_password_is_forty_letters_and_digits_and_never_printed() {
        let p = Password::generate().unwrap();
        assert_eq!(p.0.len(), 40);
        assert!(p.0.bytes().all(|b| b.is_ascii_alphanumeric()));
        assert_ne!(p.0, Password::generate().unwrap().0);
        assert_eq!(format!("{p:?}"), "Password(..)");
    }

    #[test]
    fn the_secret_is_basic_auth_with_a_uri_on_the_clusters_read_write_service() {
        let s = secret(&id(), &OwnerHandle::new("x"), "pg", &Password::fixed("pw"));
        assert_eq!(s.type_.as_deref(), Some("kubernetes.io/basic-auth"));
        let data = s.string_data.unwrap();
        assert_eq!(data["username"], "orders");
        assert_eq!(
            data["uri"],
            "postgresql://orders:pw@pg-rw.ns.svc:5432/orders"
        );
        assert!(
            s.metadata.owner_references.is_none(),
            "a handle that is not the provider's has no owner"
        );
    }

    #[test]
    fn the_owner_handle_of_the_runtime_provider_becomes_an_owner_reference() {
        let handle = OwnerHandle::new(
            r#"{"apiVersion":"agents.vymalo.com/v1alpha1","kind":"AgentService","name":"orders","uid":"u1"}"#,
        );
        let s = secret(&id(), &handle, "pg", &Password::fixed("pw"));
        let refs = s.metadata.owner_references.unwrap();
        assert_eq!(
            (refs[0].kind.as_str(), refs[0].uid.as_str()),
            ("AgentService", "u1")
        );
    }

    #[test]
    fn the_role_is_added_changed_and_made_absent_and_a_foreign_one_is_refused() {
        let other = json!({"name": "other", "ensure": "present"});
        let added = with_role(std::slice::from_ref(&other), &id(), true)
            .unwrap()
            .unwrap();
        assert_eq!(added.len(), 2);
        assert_eq!(added[0], other, "the roles of others are kept as they were");
        assert!(
            with_role(&added, &id(), true).unwrap().is_none(),
            "nothing to change"
        );
        let gone = with_role(&added, &id(), false).unwrap().unwrap();
        assert_eq!(gone[1]["ensure"], "absent");
        assert!(
            with_role(&[other], &id(), false).unwrap().is_none(),
            "no entry, nothing to drop"
        );
        let foreign = json!({"name": "orders", "comment": "someone else"});
        assert!(
            with_role(&[foreign], &id(), true)
                .unwrap_err()
                .contains("not this operator's")
        );
    }

    #[test]
    fn the_database_is_owned_by_the_role_and_follows_the_deletion_policy() {
        let d = database(&id(), DeletionPolicy::Delete, "pg");
        assert_eq!(d["spec"]["owner"], "orders");
        assert_eq!(d["spec"]["cluster"]["name"], "pg");
        assert_eq!(d["spec"]["databaseReclaimPolicy"], "delete");
        assert_eq!(
            database(&id(), DeletionPolicy::Retain, "pg")["spec"]["databaseReclaimPolicy"],
            "retain"
        );
        assert!(d["metadata"].get("ownerReferences").is_none());
        assert!(
            refuse_name("postgres").is_some()
                && refuse_name("pg-x").is_some()
                && refuse_name("orders").is_none()
        );
    }
}
