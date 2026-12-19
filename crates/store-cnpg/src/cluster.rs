//! The `Cluster` this provisioner makes: its names, its labels, the object that is applied, and the
//! reading of its status. Pure, so tests and tooling can read it.

use aap_ports::{CnpgSpec, DeletionPolicy, StoreId, StoreState};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use kube::api::{ApiResource, GroupVersionKind};
use serde_json::{Value, json};

/// The field manager of every apply and patch: the runtime provider's, so one operator is one manager.
pub const FIELD_MANAGER: &str = "aap-operator";
/// `app.kubernetes.io/managed-by` on the Cluster, and its value: the adoption guard's test.
pub const MANAGED_BY_LABEL: &str = "app.kubernetes.io/managed-by";
/// The value of [`MANAGED_BY_LABEL`] on every object of the operator.
pub const MANAGED_BY_VALUE: &str = "aap-operator";
/// `app.kubernetes.io/instance`: the service the Cluster belongs to.
pub const INSTANCE_LABEL: &str = "app.kubernetes.io/instance";
/// `app.kubernetes.io/name`.
pub const NAME_LABEL: &str = "app.kubernetes.io/name";
/// What a release does to the data (`Retain` or `Delete`), remembered from the last `ensure`: the
/// same annotation the runtime provider writes on its workloads and claims.
pub const DELETION_POLICY_ANNOTATION: &str = "agents.vymalo.com/deletion-policy";

/// When a `Retain` release let go of the Cluster, in seconds since the Unix epoch. Written by `release`, removed by
/// `ensure`: a Cluster that has it belongs to no running service, and is what the retention sweep lists.
pub const RETAINED_AT_ANNOTATION: &str = "agents.vymalo.com/retained-at";

/// The group of CloudNativePG's API.
pub const GROUP: &str = "postgresql.cnpg.io";
/// Its version.
pub const VERSION: &str = "v1";
/// `group/version`, as a discovery request names it.
pub const API_VERSION: &str = "postgresql.cnpg.io/v1";
/// The kind.
pub const KIND: &str = "Cluster";
/// The plural of the kind.
pub const PLURAL: &str = "clusters";

/// `status.phase` of a healthy cluster. *Verified 2026-10-05* as what `kubectl get cluster` shows
/// ("Cluster in healthy state") in the documentation's own examples; its constant in the CloudNativePG
/// source was not read. The cluster test of CI is what holds it against a real operator.
pub const PHASE_HEALTHY: &str = "Cluster in healthy state";

/// The Cluster's name for a service: `<service>-db`, and CloudNativePG names the Secret of its
/// application user `<cluster>-app` ([`aap_ports::cnpg_connection`]).
pub fn cluster_name(service: &str) -> String {
    format!("{service}-db")
}

/// How the dynamic client addresses a `Cluster`.
pub fn api_resource() -> ApiResource {
    ApiResource::from_gvk_with_plural(&GroupVersionKind::gvk(GROUP, VERSION, KIND), PLURAL)
}

/// The Cluster to apply for a service: its instances and storage, and the labels and the annotation
/// that make it ours. **No owner reference**: it is data (§59a, "Owned objects").
pub fn render(id: &StoreId, deletion: DeletionPolicy, spec: &CnpgSpec) -> Value {
    let name = cluster_name(id.name());
    let mut storage = json!({"size": spec.size});
    if let Some(class) = &spec.storage_class {
        storage["storageClass"] = json!(class);
    }
    let mut cluster_spec = json!({
        "instances": spec.instances,
        "storage": storage,
    });
    if let Some(resources) = &spec.resources
        && resources.as_object().is_some_and(|o| !o.is_empty())
    {
        cluster_spec["resources"] = resources.clone();
    }
    if let Some(size) = &spec.wal_size {
        let mut wal = json!({"size": size});
        if let Some(class) = &spec.wal_storage_class {
            wal["storageClass"] = json!(class);
        }
        cluster_spec["walStorage"] = wal;
    }
    if !spec.parameters.is_empty() {
        cluster_spec["postgresql"] = json!({"parameters": spec.parameters});
    }
    json!({
        "apiVersion": API_VERSION,
        "kind": KIND,
        "metadata": {
            "name": name,
            "namespace": id.scope(),
            "labels": {
                NAME_LABEL: name,
                INSTANCE_LABEL: id.name(),
                MANAGED_BY_LABEL: MANAGED_BY_VALUE,
            },
            "annotations": {
                DELETION_POLICY_ANNOTATION: match deletion {
                    DeletionPolicy::Retain => "Retain",
                    DeletionPolicy::Delete => "Delete",
                },
            },
        },
        "spec": cluster_spec,
    })
}

/// Whether a Cluster is this service's and ours: the adoption guard's test.
pub fn is_ours(meta: &ObjectMeta, id: &StoreId) -> bool {
    let label = |k: &str| {
        meta.labels
            .as_ref()
            .and_then(|l| l.get(k))
            .map(String::as_str)
    };
    label(MANAGED_BY_LABEL) == Some(MANAGED_BY_VALUE) && label(INSTANCE_LABEL) == Some(id.name())
}

/// The deletion policy remembered on a Cluster. `Retain` when there is none or it is not read:
/// data stays unless the policy clearly says otherwise.
pub fn policy_of(meta: &ObjectMeta) -> DeletionPolicy {
    match meta
        .annotations
        .as_ref()
        .and_then(|a| a.get(DELETION_POLICY_ANNOTATION))
        .map(String::as_str)
    {
        Some("Delete") => DeletionPolicy::Delete,
        _ => DeletionPolicy::Retain,
    }
}

/// How the Cluster is doing, from the part of the object a `DynamicObject` calls `data` (everything
/// but `metadata`): ready when CloudNativePG says the phase is healthy **and** every instance it was
/// asked for is ready. A Cluster with no status yet (just made) is not ready.
pub fn state_of(data: &Value) -> StoreState {
    let wanted = data["spec"]["instances"].as_u64().unwrap_or(1);
    let ready = data["status"]["readyInstances"].as_u64().unwrap_or(0);
    if data["status"]["phase"].as_str() == Some(PHASE_HEALTHY) && ready >= wanted {
        StoreState::ClusterReady
    } else {
        StoreState::ClusterNotReady
    }
}

/// The kind of CloudNativePG's declarative database.
pub const DATABASE_KIND: &str = "Database";
/// Its plural.
pub const DATABASE_PLURAL: &str = "databases";

/// How the dynamic client addresses a `Database`. *Verified 2026-12-19* in `api/v1/database_types.go` of CloudNativePG
/// (`github.com/cloudnative-pg/cloudnative-pg`, main): `spec.cluster.name`, `status.applied`, `status.observedGeneration`.
pub fn database_api_resource() -> ApiResource {
    ApiResource::from_gvk_with_plural(
        &GroupVersionKind::gvk(GROUP, VERSION, DATABASE_KIND),
        DATABASE_PLURAL,
    )
}

/// The Cluster a `Database` says it is in (`spec.cluster.name`).
pub fn database_cluster(data: &Value) -> Option<&str> {
    data["spec"]["cluster"]["name"].as_str()
}

/// Whether CloudNativePG has applied the current generation of a `Database`: `status.applied` is true and
/// `status.observedGeneration` is the object's `metadata.generation`. No status yet: not applied.
pub fn database_applied(generation: Option<i64>, data: &Value) -> bool {
    data["status"]["applied"].as_bool() == Some(true)
        && data["status"]["observedGeneration"].as_i64() == generation
}

/// Every string of a document, keys included.
pub fn collect_strings(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(items) => items.iter().for_each(|i| collect_strings(i, out)),
        Value::Object(map) => {
            for (k, child) in map {
                out.push(k.clone());
                collect_strings(child, out);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> CnpgSpec {
        CnpgSpec {
            instances: 2,
            size: "5Gi".to_owned(),
            storage_class: Some("longhorn".to_owned()),
            ..CnpgSpec::default()
        }
    }

    #[test]
    fn an_unset_sizing_adds_nothing_and_a_set_one_is_rendered() {
        let id = StoreId::new("ns", "coder");
        let bare = render(&id, DeletionPolicy::Retain, &spec());
        assert_eq!(
            bare["spec"],
            json!({"instances": 2, "storage": {"size": "5Gi", "storageClass": "longhorn"}})
        );
        let mut sized = spec();
        sized.resources = Some(json!({"requests": {"memory": "1Gi"}, "limits": {"memory": "1Gi"}}));
        sized.wal_size = Some("2Gi".to_owned());
        sized.wal_storage_class = Some("fast".to_owned());
        sized
            .parameters
            .insert("max_connections".to_owned(), "50".to_owned());
        let s = render(&id, DeletionPolicy::Retain, &sized)["spec"].clone();
        assert_eq!(s["resources"]["limits"]["memory"], "1Gi");
        assert_eq!(
            s["walStorage"],
            json!({"size": "2Gi", "storageClass": "fast"})
        );
        assert_eq!(s["postgresql"]["parameters"]["max_connections"], "50");
    }

    #[test]
    fn the_cluster_is_named_after_the_service_and_the_secret_follows_cloudnativepg() {
        assert_eq!(cluster_name("coder"), "coder-db");
        // `<cluster>-app`: the one definition of it is `aap_ports::cnpg_connection`.
        assert_eq!(aap_ports::cnpg_connection("coder").name, "coder-db-app");
    }

    #[test]
    fn the_rendered_cluster_is_ours_and_has_no_owner() {
        let id = StoreId::new("ns", "coder");
        let object = render(&id, DeletionPolicy::Delete, &spec());
        assert_eq!(object["apiVersion"], "postgresql.cnpg.io/v1");
        assert_eq!(object["kind"], "Cluster");
        assert_eq!(object["metadata"]["name"], "coder-db");
        assert_eq!(object["metadata"]["namespace"], "ns");
        assert_eq!(object["spec"]["instances"], 2);
        assert_eq!(object["spec"]["storage"]["size"], "5Gi");
        assert_eq!(object["spec"]["storage"]["storageClass"], "longhorn");
        assert!(object["metadata"].get("ownerReferences").is_none());
        let meta: ObjectMeta = serde_json::from_value(object["metadata"].clone()).unwrap();
        assert!(is_ours(&meta, &id));
        assert!(!is_ours(&meta, &StoreId::new("ns", "other")));
        assert_eq!(policy_of(&meta), DeletionPolicy::Delete);
    }

    #[test]
    fn no_storage_class_is_the_clusters_default() {
        let mut s = spec();
        s.storage_class = None;
        let object = render(&StoreId::new("ns", "a"), DeletionPolicy::Retain, &s);
        assert!(object["spec"]["storage"].get("storageClass").is_none());
    }

    #[test]
    fn only_both_labels_make_a_cluster_ours_and_the_default_policy_keeps_data() {
        let id = StoreId::new("ns", "svc");
        let meta = |labels: &[(&str, &str)]| ObjectMeta {
            labels: Some(
                labels
                    .iter()
                    .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                    .collect(),
            ),
            ..ObjectMeta::default()
        };
        assert!(is_ours(
            &meta(&[(MANAGED_BY_LABEL, "aap-operator"), (INSTANCE_LABEL, "svc")]),
            &id
        ));
        assert!(!is_ours(
            &meta(&[(MANAGED_BY_LABEL, "Helm"), (INSTANCE_LABEL, "svc")]),
            &id
        ));
        assert!(!is_ours(&meta(&[(MANAGED_BY_LABEL, "aap-operator")]), &id));
        assert!(!is_ours(&ObjectMeta::default(), &id));
        assert_eq!(policy_of(&ObjectMeta::default()), DeletionPolicy::Retain);
    }

    #[test]
    fn a_database_is_applied_only_for_its_current_generation() {
        let status = |applied: bool, seen: i64| json!({"status": {"applied": applied, "observedGeneration": seen}});
        assert!(database_applied(Some(2), &status(true, 2)));
        assert!(
            !database_applied(Some(3), &status(true, 2)),
            "a newer spec is not applied yet"
        );
        assert!(!database_applied(Some(2), &status(false, 2)));
        assert!(!database_applied(Some(1), &json!({})), "no status yet");
        assert_eq!(
            database_cluster(&json!({"spec": {"cluster": {"name": "pg"}}})),
            Some("pg")
        );
    }

    #[test]
    fn ready_means_healthy_and_every_instance_ready() {
        let status = |phase: &str, ready: u64, wanted: u64| {
            state_of(&json!({"spec": {"instances": wanted},
                             "status": {"phase": phase, "readyInstances": ready}}))
        };
        assert_eq!(status(PHASE_HEALTHY, 2, 2), StoreState::ClusterReady);
        assert_eq!(status(PHASE_HEALTHY, 1, 2), StoreState::ClusterNotReady);
        assert_eq!(
            status("Setting up primary", 0, 1),
            StoreState::ClusterNotReady
        );
        assert_eq!(
            status("Upgrading cluster", 1, 1),
            StoreState::ClusterNotReady
        );
        assert_eq!(
            state_of(&json!({"spec": {"instances": 1}})),
            StoreState::ClusterNotReady,
            "no status yet"
        );
    }
}
