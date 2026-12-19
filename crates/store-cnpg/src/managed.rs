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
    format!("{MARK_PREFIX}{}/{}", id.scope(), id.name())
}

const MARK_PREFIX: &str = "aap-operator: ";
const ABSENT_SINCE: &str = "; absent-since=";

/// How long an entry stays `ensure: absent` before it may be removed, in seconds. CloudNativePG writes
/// `status.managedRolesStatus` after the instance manager has read the roles, and that status has no generation. A status written
/// before our patch would still say `reconciled` for a role that is not yet dropped. This is longer than a status refresh.
pub const DROP_GRACE_SECS: i64 = 600;

/// The comment of an entry made `ensure: absent` at `since`: the mark, then when.
fn absent_comment(id: &StoreId, since: i64) -> String {
    format!("{}{ABSENT_SINCE}{since}", role_mark(id))
}

/// Whether `comment` is this service's: its mark alone, or its mark with the time it was made absent.
fn is_ours(comment: &Value, id: &StoreId) -> bool {
    let Some(c) = comment.as_str() else {
        return false;
    };
    let mark = role_mark(id);
    c == mark
        || c.strip_prefix(&mark)
            .is_some_and(|rest| rest.starts_with(ABSENT_SINCE))
}

/// The entry of `spec.managed.roles` for a service while it lives.
pub fn role_entry(id: &StoreId) -> Value {
    json!({
        "name": id.name(),
        "comment": role_mark(id),
        "ensure": "present",
        "login": true,
        "passwordSecret": {"name": object_name(id.name())},
    })
}

/// The entry of a service that is gone: `ensure: absent`, with the time in its comment so a later sweep knows how long it has been.
fn absent_entry(id: &StoreId, since: i64) -> Value {
    let mut entry = role_entry(id);
    entry["ensure"] = json!("absent");
    entry["comment"] = json!(absent_comment(id, since));
    entry
}

/// The roles of the Cluster with the service's entry set, or `None` when nothing changes. `present` false makes the entry
/// `ensure: absent`, stamped `now`; an entry that is absent already keeps its first stamp.
///
/// # Errors
///
/// An entry of that name that does not carry this service's mark: it is someone else's, and is never changed.
pub fn with_role(
    roles: &[Value],
    id: &StoreId,
    present: bool,
    now: i64,
) -> Result<Option<Vec<Value>>, String> {
    let entry = if present {
        role_entry(id)
    } else {
        absent_entry(id, now)
    };
    let mut out = roles.to_vec();
    match roles.iter().position(|r| r["name"] == id.name()) {
        Some(i) if !is_ours(&roles[i]["comment"], id) => Err(format!(
            "the Cluster already has a managed role {:?} that is not this operator's; nothing was changed (rename the service)",
            id.name()
        )),
        Some(i) if roles[i] == entry => Ok(None),
        // Stamped already: it keeps its first stamp. An entry made absent before the stamp existed has the bare mark, and is stamped now.
        Some(i)
            if !present
                && roles[i]["ensure"] == "absent"
                && roles[i]["comment"] != json!(role_mark(id)) =>
        {
            Ok(None)
        }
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

/// An entry this operator made `ensure: absent`: whose it is, and since when.
fn absent_stamp(entry: &Value) -> Option<(&str, &str, i64)> {
    if entry["ensure"] != "absent" {
        return None;
    }
    let rest = entry["comment"].as_str()?.strip_prefix(MARK_PREFIX)?;
    let (who, since) = rest.split_once(ABSENT_SINCE)?;
    let (scope, name) = who.split_once('/')?;
    (entry["name"] == name).then_some((scope, name, since.parse().ok()?))
}

/// Whether CloudNativePG has dropped the role `name`, from the Cluster's `status.managedRolesStatus`.
///
/// *Verified 2026-12-19* in CloudNativePG `main` (`internal/management/controller/roles/roles.go`, `evaluateNextRoleActions`): a
/// role that is in the database and in the spec with `ensure: absent` is `pending-reconciliation` (action `DELETE`); a role in the
/// spec as `absent` and not in the database is `reconciled`; a delete that fails (a role that owns objects) is in
/// `cannotReconcile`. So `reconciled`, and neither of the others, means the role is gone. `status.managedRolesStatus.passwordStatus`
/// is never cleaned of a dropped role, so it says nothing.
pub fn role_dropped(cluster: &Value, name: &str) -> bool {
    let status = &cluster["status"]["managedRolesStatus"];
    let listed = |key: &str| {
        status["byStatus"][key]
            .as_array()
            .is_some_and(|names| names.iter().any(|n| n == name))
    };
    listed("reconciled")
        && !listed("pending-reconciliation")
        && status["cannotReconcile"].get(name).is_none()
}

/// The roles of `cluster` (a Cluster of `scope`) with each `ensure: absent` entry that has this operator's bare mark and no time
/// stamped `now`, or `None` when there is none. Such an entry was made absent by an operator that did not stamp it; its age is unknown,
/// so the grace runs from now. An entry with another comment is not ours and is left alone.
pub fn with_stamps(cluster: &Value, scope: &str, now: i64) -> Option<Vec<Value>> {
    let roles = cluster["spec"]["managed"]["roles"].as_array()?;
    let mut changed = false;
    let out: Vec<Value> = roles
        .iter()
        .map(|r| {
            let bare = r["name"].as_str().is_some_and(|name| {
                r["ensure"] == "absent"
                    && r["comment"].as_str() == Some(&format!("{MARK_PREFIX}{scope}/{name}"))
            });
            if !bare {
                return r.clone();
            }
            changed = true;
            let mut r = r.clone();
            r["comment"] = json!(format!(
                "{}{ABSENT_SINCE}{now}",
                r["comment"].as_str().unwrap_or_default()
            ));
            r
        })
        .collect();
    changed.then_some(out)
}

/// The roles of `cluster` (a Cluster of `scope`) without the entries this operator made absent that CloudNativePG has dropped, or
/// `None` when there are none. An entry stays when it is not ours (no mark, or the mark of another namespace), when it is younger
/// than [`DROP_GRACE_SECS`], or when the role is not reported dropped.
pub fn without_dropped(cluster: &Value, scope: &str, now: i64) -> Option<Vec<Value>> {
    let roles = cluster["spec"]["managed"]["roles"].as_array()?;
    let keep: Vec<Value> = roles
        .iter()
        .filter(|r| match absent_stamp(r) {
            Some((s, name, since)) => {
                !(s == scope
                    && now.saturating_sub(since) >= DROP_GRACE_SECS
                    && role_dropped(cluster, name))
            }
            None => true,
        })
        .cloned()
        .collect();
    (keep.len() != roles.len()).then_some(keep)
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
        let added = with_role(std::slice::from_ref(&other), &id(), true, 0)
            .unwrap()
            .unwrap();
        assert_eq!(added.len(), 2);
        assert_eq!(added[0], other, "the roles of others are kept as they were");
        assert!(
            with_role(&added, &id(), true, 0).unwrap().is_none(),
            "nothing to change"
        );
        let gone = with_role(&added, &id(), false, 100).unwrap().unwrap();
        assert_eq!(gone[1]["ensure"], "absent");
        assert_eq!(
            gone[1]["comment"],
            "aap-operator: ns/orders; absent-since=100"
        );
        assert!(
            with_role(&gone, &id(), false, 999).unwrap().is_none(),
            "an entry that is absent already keeps its first stamp"
        );
        let back = with_role(&gone, &id(), true, 999).unwrap().unwrap();
        assert_eq!(
            back[1],
            role_entry(&id()),
            "a service that comes back is present again, with no stamp"
        );
        assert!(
            with_role(&[other], &id(), false, 0).unwrap().is_none(),
            "no entry, nothing to drop"
        );
        let foreign = json!({"name": "orders", "comment": "someone else"});
        assert!(
            with_role(&[foreign], &id(), true, 0)
                .unwrap_err()
                .contains("not this operator's")
        );
    }

    fn cluster(roles: &[Value], status: Value) -> Value {
        json!({"spec": {"managed": {"roles": roles}}, "status": {"managedRolesStatus": status}})
    }

    fn absent(name: &str, scope: &str, since: i64) -> Value {
        absent_entry(&StoreId::new(scope, name), since)
    }

    #[test]
    fn a_role_is_dropped_only_when_cloudnativepg_reports_it_reconciled_and_not_pending() {
        let c = |status| cluster(&[], status);
        assert!(role_dropped(
            &c(json!({"byStatus": {"reconciled": ["orders"]}})),
            "orders"
        ));
        assert!(!role_dropped(&c(json!({})), "orders"), "no status yet");
        assert!(!role_dropped(
            &c(json!({"byStatus": {"reconciled": ["x"]}})),
            "orders"
        ));
        assert!(
            !role_dropped(
                &c(json!({"byStatus": {"pending-reconciliation": ["orders"]}})),
                "orders"
            ),
            "still in the database"
        );
        assert!(
            !role_dropped(
                &c(
                    json!({"byStatus": {"reconciled": ["orders"]}, "cannotReconcile": {"orders": ["owns objects"]}})
                ),
                "orders"
            ),
            "CloudNativePG could not drop it"
        );
    }

    #[test]
    fn only_our_own_old_dropped_entries_are_removed() {
        let done = json!({"byStatus": {"reconciled": ["orders", "young", "elsewhere", "theirs"]}});
        let foreign = json!({"name": "theirs", "ensure": "absent", "comment": "someone else"});
        let roles = [
            json!({"name": "keep", "ensure": "present"}),
            absent("orders", "ns", 0),
            absent("young", "ns", 1_000),
            absent("elsewhere", "other-ns", 0),
            foreign.clone(),
            absent("pending", "ns", 0),
        ];
        let now = 1_000 + DROP_GRACE_SECS - 1;
        let left = without_dropped(&cluster(&roles, done.clone()), "ns", now).unwrap();
        let names: Vec<_> = left.iter().map(|r| r["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["keep", "young", "elsewhere", "theirs", "pending"]);
        assert_eq!(left[3], foreign, "a foreign entry is never touched");
        assert!(
            without_dropped(&cluster(&left, done), "ns", now).is_none(),
            "nothing more to remove"
        );
    }

    fn bare(name: &str, scope: &str) -> Value {
        json!({"name": name, "ensure": "absent", "comment": format!("aap-operator: {scope}/{name}"), "login": true})
    }

    #[test]
    fn an_entry_made_absent_before_the_stamp_is_stamped_once_and_then_reaped() {
        let foreign = json!({"name": "theirs", "ensure": "absent", "comment": "someone else"});
        let done = json!({"byStatus": {"reconciled": ["orders", "theirs", "elsewhere"]}});
        let roles = [
            bare("orders", "ns"),
            foreign.clone(),
            bare("elsewhere", "other-ns"),
            absent("old", "ns", 5),
        ];
        let c = cluster(&roles, done.clone());
        // Never reaped as it is: its age is unknown.
        assert!(without_dropped(&c, "ns", i64::MAX / 2).is_none());
        let stamped = with_stamps(&c, "ns", 1_000).unwrap();
        assert_eq!(
            stamped[0]["comment"],
            "aap-operator: ns/orders; absent-since=1000"
        );
        assert_eq!(stamped[1], foreign, "a foreign entry is never touched");
        assert_eq!(
            stamped[2], roles[2],
            "another namespace's mark is not ours here"
        );
        assert_eq!(stamped[3], roles[3], "a stamped entry keeps its stamp");
        assert!(
            with_stamps(&cluster(&stamped, done.clone()), "ns", 2_000).is_none(),
            "stamped once"
        );
        // Then the normal rule: not before the grace, after it.
        let c = cluster(&stamped, done);
        assert!(without_dropped(&c, "ns", 1_000 + DROP_GRACE_SECS - 1).is_none());
        let left = without_dropped(&c, "ns", 1_000 + DROP_GRACE_SECS).unwrap();
        assert!(left.iter().all(|r| r["name"] != "orders"));
    }

    #[test]
    fn deleting_again_stamps_a_bare_absent_entry() {
        let roles = [bare("orders", "ns")];
        let out = with_role(&roles, &id(), false, 77).unwrap().unwrap();
        assert_eq!(
            out[0]["comment"],
            "aap-operator: ns/orders; absent-since=77"
        );
        assert!(with_role(&out, &id(), false, 99).unwrap().is_none());
    }

    #[test]
    fn a_present_entry_with_our_mark_is_never_removed() {
        let live = role_entry(&id());
        let c = cluster(
            std::slice::from_ref(&live),
            json!({"byStatus": {"reconciled": ["orders"]}}),
        );
        assert!(without_dropped(&c, "ns", i64::MAX).is_none());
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
