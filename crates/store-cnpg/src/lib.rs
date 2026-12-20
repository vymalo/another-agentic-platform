//! `StoreProvisioner` for an operator-owned CloudNativePG `Cluster` (§59a, "Secrets and databases",
//! AD-020, AD-024).
//!
//! A service whose `store.postgres.cnpg` is set gets a `postgresql.cnpg.io/v1` `Cluster` named
//! `<service>-db`, applied by **server-side apply** under the field manager `aap-operator`. The
//! connection string is the `uri` key of the Secret CloudNativePG makes for it, `<service>-db-app`
//! ([`aap_ports::cnpg_connection`]): **this crate reports that reference and never reads the Secret**
//! (the operator has no right on Secrets, AD-024). Readiness is read from the Cluster's own `status`.
//!
//! * **No CloudNativePG crate.** The Cluster is a [`DynamicObject`]: the provisioner needs six fields
//!   of it, and a generated type would tie the operator to one CloudNativePG release.
//! * **The API is looked up, not assumed.** Before it writes, `ensure` asks the API server for
//!   `postgresql.cnpg.io/v1`; an answer of `404`, or one without `clusters`, is
//!   [`StoreError::NotInstalled`] (the controller's `StoreReady: False`, reason `CNPGNotInstalled`).
//! * **The Cluster is data**, so it carries no owner reference (§59a, "Owned objects": garbage
//!   collection must not take a database with a service). `release` follows the deletion policy that
//!   `ensure` remembered on the object: `Retain` keeps the Cluster (and strips any owner reference
//!   from it); `Delete` deletes it.
//! * **A referenced Secret is served too** (a provisioner passes the whole suite of
//!   `aap-ports`), by [`aap_store_secret::SecretStore`], so the composition root names one store type.
//!
//! No Kubernetes type is in a signature the ports define.

#![warn(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod cluster;
mod error;
pub mod managed;

use aap_ports::{
    ReleaseOutcome, RetainedStore, StoreCapabilities, StoreError, StoreId, StoreKind,
    StoreProvisioner, StoreSpec, StoreStatus, cnpg_connection,
};
use aap_store_secret::SecretStore;
use k8s_openapi::api::core::v1::Secret;
use kube::api::{DeleteParams, DynamicObject, ListParams, Patch, PatchParams, PostParams};
use kube::{Api, Client};
use serde_json::json;

use crate::cluster::{
    DELETION_POLICY_ANNOTATION, FIELD_MANAGER, INSTANCE_LABEL, MANAGED_BY_LABEL, MANAGED_BY_VALUE,
    RETAINED_AT_ANNOTATION, cluster_name, is_ours,
};
use crate::error::map;

/// The provisioner of operator-owned CloudNativePG clusters (and of referenced Secrets).
///
/// Cheap to clone: every clone shares one client. It needs the right to `get`, `patch`, `create` and
/// `delete` `clusters` of `postgresql.cnpg.io` in the namespaces it serves. **It never touches a
/// Secret.**
pub struct CnpgStore {
    client: Client,
    secrets: SecretStore,
}

impl CnpgStore {
    /// A provisioner on this client.
    pub fn new(client: Client) -> Self {
        Self {
            client,
            secrets: SecretStore::new(),
        }
    }

    fn api(&self, namespace: &str) -> Api<DynamicObject> {
        Api::namespaced_with(self.client.clone(), namespace, &cluster::api_resource())
    }

    /// The Cluster `name`, or `None` when the API server says there is none. **A `404` of any kind is
    /// "none"**: an API server without CloudNativePG answers a request for a `Cluster` with a plain
    /// `404 page not found` that is no `Status` object (seen on 2026-10-05, kube-apiserver v1.35.8), which
    /// `Api::get_opt` does not take for "not found".
    async fn get(
        api: &Api<DynamicObject>,
        name: &str,
    ) -> Result<Option<DynamicObject>, StoreError> {
        match api.get(name).await {
            Ok(found) => Ok(Some(found)),
            Err(kube::Error::Api(status)) if status.code == 404 => Ok(None),
            Err(e) => Err(map(format!("Cluster {name}"), e)),
        }
    }

    /// Whether the API server serves `postgresql.cnpg.io/v1` `Cluster`.
    async fn installed(&self) -> Result<bool, StoreError> {
        match self
            .client
            .list_api_group_resources(cluster::API_VERSION)
            .await
        {
            Ok(list) => Ok(list.resources.iter().any(|r| r.name == cluster::PLURAL)),
            Err(kube::Error::Api(status)) if status.code == 404 => Ok(false),
            Err(e) => Err(map("the CloudNativePG API", e)),
        }
    }

    async fn ensure_cluster(
        &self,
        id: &StoreId,
        spec: &StoreSpec,
        cnpg: &aap_ports::CnpgSpec,
    ) -> Result<StoreStatus, StoreError> {
        if !self.installed().await? {
            return Err(StoreError::NotInstalled {
                what: "CloudNativePG",
            });
        }
        let name = cluster_name(id.name());
        let api = self.api(id.scope());
        // The adoption guard, as the runtime provider's: a Cluster of this name that is not ours is
        // never written to.
        let existing = Self::get(&api, &name).await?;
        if existing.as_ref().is_some_and(|c| !is_ours(&c.metadata, id)) {
            return Err(StoreError::InvalidSpec(format!(
                "a Cluster {name} exists and is not managed by {FIELD_MANAGER} for this service; nothing was changed (rename the service, or remove that Cluster)"
            )));
        }
        // A service that comes back claims its database again: the retention mark is gone before anything else.
        if existing
            .as_ref()
            .and_then(|c| c.metadata.annotations.as_ref())
            .is_some_and(|a| a.contains_key(RETAINED_AT_ANNOTATION))
        {
            self.patch_annotation(&api, &name, None).await?;
        }
        let object = cluster::render(id, spec.deletion, cnpg);
        let applied = api
            .patch(
                &name,
                // The one writer of the fields it sets: a field another manager holds is taken back.
                &PatchParams::apply(FIELD_MANAGER).force(),
                &Patch::Apply(&object),
            )
            .await
            .map_err(|e| map(format!("Cluster {name}"), e))?;
        Ok(StoreStatus {
            state: cluster::state_of(&applied.data),
            connection: cnpg_connection(id.name()),
        })
    }

    /// A Cluster (and a Database) that someone else made: read, never written. A missing object, or a Database of another
    /// cluster, is `InvalidSpec` naming it, so the service is never ready on a store that is not there (fail closed). The Secret is
    /// a reference the kubelet resolves, as for `StoreKind::Secret`: the operator has no right to read it (AD-024).
    async fn ensure_ref(
        &self,
        id: &StoreId,
        spec: &StoreSpec,
        r: &aap_ports::CnpgRefSpec,
    ) -> Result<StoreStatus, StoreError> {
        if !self.installed().await? {
            return Err(StoreError::NotInstalled {
                what: "CloudNativePG",
            });
        }
        let clusters = self.api(id.scope());
        if r.database.is_none() {
            return self.ensure_managed(id, spec, r, &clusters).await;
        }
        let Some(found) = Self::get(&clusters, &r.cluster).await? else {
            return Err(StoreError::InvalidSpec(format!(
                "the Cluster {} of cnpgRef is not in the namespace {}; nothing was changed",
                r.cluster,
                id.scope()
            )));
        };
        let mut state = cluster::state_of(&found.data);
        if let Some(name) = &r.database {
            let databases = self.databases(id.scope());
            let database = match databases.get(name).await {
                Ok(d) => d,
                Err(kube::Error::Api(status)) if status.code == 404 => {
                    return Err(StoreError::InvalidSpec(format!(
                        "the Database {name} of cnpgRef is not in the namespace {}; nothing was changed",
                        id.scope()
                    )));
                }
                Err(e) => return Err(map(format!("Database {name}"), e)),
            };
            // Fail closed: a Database that names no Cluster is refused like one of another Cluster.
            match cluster::database_cluster(&database.data) {
                Some(c) if c == r.cluster => {}
                Some(other) => {
                    return Err(StoreError::InvalidSpec(format!(
                        "the Database {name} is of the Cluster {other}, not {}",
                        r.cluster
                    )));
                }
                None => {
                    return Err(StoreError::InvalidSpec(format!(
                        "the Database {name} names no Cluster, so it is not of {}",
                        r.cluster
                    )));
                }
            }
            if !cluster::database_applied(database.metadata.generation, &database.data) {
                state = aap_ports::StoreState::ClusterNotReady;
            }
        }
        Ok(StoreStatus {
            state,
            connection: r.secret.clone(),
        })
    }

    fn databases(&self, namespace: &str) -> Api<DynamicObject> {
        Api::namespaced_with(
            self.client.clone(),
            namespace,
            &cluster::database_api_resource(),
        )
    }

    /// `cnpgRef: {cluster}`: the operator makes the Secret, the role entry and the `Database` of the service on a Cluster that is
    /// not its own (see [`managed`]). Everything is checked before anything is written, and a Secret is only ever created: the
    /// operator cannot read one back.
    async fn ensure_managed(
        &self,
        id: &StoreId,
        spec: &StoreSpec,
        r: &aap_ports::CnpgRefSpec,
        clusters: &Api<DynamicObject>,
    ) -> Result<StoreStatus, StoreError> {
        if let Some(why) = managed::refuse_name(id.name()) {
            return Err(StoreError::InvalidSpec(why));
        }
        let Some(found) = Self::get(clusters, &r.cluster).await? else {
            return Err(StoreError::InvalidSpec(format!(
                "the Cluster {} of cnpgRef is not in the namespace {}; nothing was changed",
                r.cluster,
                id.scope()
            )));
        };
        let name = managed::object_name(id.name());
        let databases = self.databases(id.scope());
        let existing = Self::get(&databases, &name).await?;
        if existing.as_ref().is_some_and(|d| !is_ours(&d.metadata, id)) {
            return Err(StoreError::InvalidSpec(format!(
                "a Database {name} exists and is not managed by {FIELD_MANAGER} for this service; nothing was changed (rename the service, or remove that Database)"
            )));
        }
        if let Some(d) = existing
            .as_ref()
            .and_then(|d| cluster::database_cluster(&d.data))
            && d != r.cluster
        {
            return Err(StoreError::InvalidSpec(format!(
                "the Database {name} is of the Cluster {d}, not {}; nothing was changed",
                r.cluster
            )));
        }
        let roles = found.data["spec"]["managed"]["roles"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let new_roles = managed::with_role(&roles, id, true, 0).map_err(StoreError::InvalidSpec)?;

        // 1. The Secret: created, never read. One that is there keeps its password.
        let secrets: Api<Secret> = Api::namespaced(self.client.clone(), id.scope());
        let password = managed::Password::generate()
            .map_err(|e| StoreError::Internal(e.to_string().into()))?;
        let secret = managed::secret(id, &spec.owner, &r.cluster, &password);
        match secrets.create(&PostParams::default(), &secret).await {
            Ok(_) => {}
            Err(kube::Error::Api(status)) if status.code == 409 => {}
            Err(e) => return Err(map(format!("Secret {name}"), e)),
        }
        // 2. The role, in the Cluster's list; the resourceVersion makes a concurrent writer a Conflict, retried.
        if let Some(roles) = new_roles {
            self.patch_roles(clusters, &r.cluster, &found, roles)
                .await?;
        }
        // 3. The Database.
        if existing
            .as_ref()
            .and_then(|d| d.metadata.annotations.as_ref())
            .is_some_and(|a| a.contains_key(RETAINED_AT_ANNOTATION))
        {
            self.patch_annotation(&databases, &name, None).await?;
        }
        let applied = databases
            .patch(
                &name,
                &PatchParams::apply(FIELD_MANAGER).force(),
                &Patch::Apply(&managed::database(id, spec.deletion, &r.cluster)),
            )
            .await
            .map_err(|e| map(format!("Database {name}"), e))?;
        let ready = cluster::state_of(&found.data) == aap_ports::StoreState::ClusterReady
            && cluster::database_applied(applied.metadata.generation, &applied.data);
        Ok(StoreStatus {
            state: if ready {
                aap_ports::StoreState::ClusterReady
            } else {
                aap_ports::StoreState::ClusterNotReady
            },
            connection: r.secret.clone(),
        })
    }

    /// Replace `spec.managed.roles` of a Cluster that is not ours, on the version that was read.
    async fn patch_roles(
        &self,
        clusters: &Api<DynamicObject>,
        cluster_name: &str,
        found: &DynamicObject,
        roles: Vec<serde_json::Value>,
    ) -> Result<(), StoreError> {
        let body = json!({
            "metadata": {"resourceVersion": found.metadata.resource_version},
            "spec": {"managed": {"roles": roles}},
        });
        let params = PatchParams {
            field_manager: Some(FIELD_MANAGER.to_owned()),
            ..PatchParams::default()
        };
        clusters
            .patch(cluster_name, &params, &Patch::Merge(body))
            .await
            .map_err(|e| map(format!("Cluster {cluster_name}"), e))?;
        Ok(())
    }

    /// Let go of the `Database` this operator made. `Delete`: the Database goes (CloudNativePG drops the data by its reclaim policy),
    /// the role entry becomes `ensure: absent`, and the Secret is deleted. `Retain`: all stay, marked with the time. Only objects with
    /// this service's labels are touched.
    async fn release_managed(
        &self,
        id: &StoreId,
        present: aap_ports::DeletionPolicy,
    ) -> Result<ReleaseOutcome, StoreError> {
        let name = managed::object_name(id.name());
        let databases = self.databases(id.scope());
        let Some(found) = Self::get(&databases, &name)
            .await?
            .filter(|d| is_ours(&d.metadata, id))
        else {
            return Ok(ReleaseOutcome::default());
        };
        // What carries the retention mark is KEPT, whatever its annotation says: the mark means no `ensure` of a later agent has taken it
        // over and written its own policy on it (an `ensure` takes the mark off), so a delete of an agent that never got that far, with
        // an old `Delete` beside the mark, must not drop it.
        let marked = found
            .metadata
            .annotations
            .as_ref()
            .is_some_and(|a| a.contains_key(RETAINED_AT_ANNOTATION));
        let policy = if marked {
            aap_ports::DeletionPolicy::Retain
        } else {
            effective(cluster::policy_of(&found.metadata), present)
        };
        match policy {
            aap_ports::DeletionPolicy::Delete => {
                self.drop_managed(id, &databases, &name, &found).await?;
                Ok(ReleaseOutcome {
                    existed: true,
                    retained: false,
                })
            }
            aap_ports::DeletionPolicy::Retain => {
                // ONE write: the policy `Retain`, the reclaim policy CloudNativePG reads when the object goes (a `delete` there would still
                // drop the data later), and the mark. A stop between two writes would leave a mark beside a `Delete`, or a `Retain` with no
                // mark. Nothing is written when it is all there already.
                let policy_is_retain =
                    cluster::policy_of(&found.metadata) == aap_ports::DeletionPolicy::Retain;
                if !marked || !policy_is_retain {
                    let mut annotations = json!({DELETION_POLICY_ANNOTATION: "Retain"});
                    if !marked {
                        // Stamped once: a release that finds the mark leaves it, or the retention period would restart at every pass.
                        annotations[RETAINED_AT_ANNOTATION] = json!(unix_now().to_string());
                    }
                    databases
                        .patch(
                            &name,
                            &PatchParams {
                                field_manager: Some(FIELD_MANAGER.to_owned()),
                                ..PatchParams::default()
                            },
                            &Patch::Merge(json!({
                                "metadata": {"annotations": annotations},
                                "spec": {"databaseReclaimPolicy": "retain"},
                            })),
                        )
                        .await
                        .map_err(|e| map(format!("Database {name}"), e))?;
                }
                Ok(ReleaseOutcome {
                    existed: true,
                    retained: true,
                })
            }
        }
    }

    async fn drop_managed(
        &self,
        id: &StoreId,
        databases: &Api<DynamicObject>,
        name: &str,
        found: &DynamicObject,
    ) -> Result<(), StoreError> {
        match databases.delete(name, &DeleteParams::background()).await {
            Ok(_) => {}
            Err(kube::Error::Api(status)) if status.code == 404 => {}
            Err(e) => return Err(map(format!("Database {name}"), e)),
        }
        // The role: `ensure: absent` on our own entry, when the Cluster is still there.
        if let Some(cluster_name) = cluster::database_cluster(&found.data)
            && let Some(cl) = Self::get(&self.api(id.scope()), cluster_name).await?
        {
            let roles = cl.data["spec"]["managed"]["roles"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            // A foreign entry of that name is left alone: it is not ours to drop.
            if let Ok(Some(roles)) = managed::with_role(&roles, id, false, unix_now()) {
                self.patch_roles(&self.api(id.scope()), cluster_name, &cl, roles)
                    .await?;
            }
        }
        let secrets: Api<Secret> = Api::namespaced(self.client.clone(), id.scope());
        match secrets
            .delete(&managed::object_name(id.name()), &DeleteParams::default())
            .await
        {
            Ok(_) => Ok(()),
            Err(kube::Error::Api(status)) if status.code == 404 => Ok(()),
            Err(e) => Err(map(
                format!("Secret {}", managed::object_name(id.name())),
                e,
            )),
        }
    }

    /// One Cluster of `clean_up`: the names of the role entries removed.
    async fn reap_roles(
        &self,
        api: &Api<DynamicObject>,
        ns: &str,
        name: &str,
        mut found: DynamicObject,
        now: i64,
    ) -> Result<Vec<String>, StoreError> {
        let mut tries = 0;
        loop {
            tries += 1;
            // A Cluster that is not healthy has a status that may be old: nothing is removed from it.
            if cluster::state_of(&found.data) != aap_ports::StoreState::ClusterReady {
                return Ok(Vec::new());
            }
            // An entry made absent before the stamp existed is stamped now; the rest follows the normal rule on the result.
            let stamped = managed::with_stamps(&found.data, ns, now);
            let mut view = found.data.clone();
            if let Some(roles) = &stamped {
                view["spec"]["managed"]["roles"] = serde_json::Value::Array(roles.clone());
            }
            let Some(keep) = managed::without_dropped(&view, ns, now).or(stamped) else {
                return Ok(Vec::new());
            };
            let before = role_names(&found.data);
            let after: Vec<String> = keep
                .iter()
                .filter_map(|r| r["name"].as_str().map(str::to_owned))
                .collect();
            match self.patch_roles(api, name, &found, keep).await {
                Ok(()) => return Ok(before.into_iter().filter(|n| !after.contains(n)).collect()),
                Err(StoreError::Conflict(_)) if tries < ROLE_TRIES => {
                    // Another writer changed the Cluster: what it holds now decides again.
                    let Some(again) = Self::get(api, name).await? else {
                        return Ok(Vec::new());
                    };
                    found = again;
                }
                Err(e) => return Err(e),
            }
        }
    }

    async fn release_cluster(
        &self,
        id: &StoreId,
        present: aap_ports::DeletionPolicy,
    ) -> Result<ReleaseOutcome, StoreError> {
        let name = cluster_name(id.name());
        let api = self.api(id.scope());
        // A missing API is a missing Cluster: there is nothing to release.
        let Some(found) = Self::get(&api, &name)
            .await?
            .filter(|c| is_ours(&c.metadata, id))
        else {
            return Ok(ReleaseOutcome::default());
        };
        // What carries the retention mark is KEPT, whatever its annotation says (see `release_managed`).
        let marked = found
            .metadata
            .annotations
            .as_ref()
            .is_some_and(|a| a.contains_key(RETAINED_AT_ANNOTATION));
        let policy = if marked {
            aap_ports::DeletionPolicy::Retain
        } else {
            effective(cluster::policy_of(&found.metadata), present)
        };
        match policy {
            aap_ports::DeletionPolicy::Delete => {
                match api.delete(&name, &DeleteParams::background()).await {
                    Ok(_) => {}
                    Err(kube::Error::Api(status)) if status.code == 404 => {
                        return Ok(ReleaseOutcome::default());
                    }
                    Err(e) => return Err(map(format!("Cluster {name}"), e)),
                }
                Ok(ReleaseOutcome {
                    existed: true,
                    retained: false,
                })
            }
            aap_ports::DeletionPolicy::Retain => {
                // The policy `Retain` and the mark in one write, BEFORE the owner references go: a stop between two writes leaves the
                // safe state (the owners stay, and the finalizer holds the service until this release has gone through).
                let policy_is_retain =
                    cluster::policy_of(&found.metadata) == aap_ports::DeletionPolicy::Retain;
                if !marked || !policy_is_retain {
                    let mut annotations = json!({DELETION_POLICY_ANNOTATION: "Retain"});
                    if !marked {
                        // Stamped once: a release that finds the mark leaves it, or every reconcile of a retained store would restart
                        // its retention period and it would never fall due.
                        annotations[RETAINED_AT_ANNOTATION] = json!(unix_now().to_string());
                    }
                    api.patch(
                        &name,
                        &PatchParams {
                            field_manager: Some(FIELD_MANAGER.to_owned()),
                            ..PatchParams::default()
                        },
                        &Patch::Merge(json!({"metadata": {"annotations": annotations}})),
                    )
                    .await
                    .map_err(|e| map(format!("Cluster {name}"), e))?;
                }
                self.strip_owners(&api, &name, &found).await?;
                Ok(ReleaseOutcome {
                    existed: true,
                    retained: true,
                })
            }
        }
    }

    /// Set (or, with `None`, remove) the retention mark of a Cluster.
    async fn patch_annotation(
        &self,
        api: &Api<DynamicObject>,
        name: &str,
        value: Option<&str>,
    ) -> Result<(), StoreError> {
        let params = PatchParams {
            field_manager: Some(FIELD_MANAGER.to_owned()),
            ..PatchParams::default()
        };
        api.patch(
            name,
            &params,
            &Patch::Merge(json!({"metadata": {"annotations": {RETAINED_AT_ANNOTATION: value}}})),
        )
        .await
        .map_err(|e| map(format!("Cluster {name}"), e))?;
        Ok(())
    }

    /// A kept Cluster keeps nothing that would let the garbage collector take it.
    async fn strip_owners(
        &self,
        api: &Api<DynamicObject>,
        name: &str,
        found: &DynamicObject,
    ) -> Result<(), StoreError> {
        if found
            .metadata
            .owner_references
            .as_ref()
            .is_none_or(Vec::is_empty)
        {
            return Ok(());
        }
        let params = PatchParams {
            field_manager: Some(FIELD_MANAGER.to_owned()),
            ..PatchParams::default()
        };
        api.patch(
            name,
            &params,
            &Patch::Merge(json!({"metadata": {"ownerReferences": null}})),
        )
        .await
        .map_err(|e| map(format!("Cluster {name}"), e))?;
        Ok(())
    }

    /// Every plain-text value of the Cluster applied for `id`, as the conformance suite reads them:
    /// names, labels, annotations and spec. The server's bookkeeping (`managedFields`) is left out.
    ///
    /// # Errors
    ///
    /// Any failure of the API server.
    pub async fn plain_text(&self, id: &StoreId) -> Result<Vec<String>, StoreError> {
        let name = cluster_name(id.name());
        let found = Self::get(&self.api(id.scope()), &name).await?;
        Ok(found
            .and_then(|c| serde_json::to_value(c).ok())
            .map(|mut doc| {
                if let Some(meta) = doc.get_mut("metadata").and_then(|m| m.as_object_mut()) {
                    meta.remove("managedFields");
                }
                let mut out = Vec::new();
                cluster::collect_strings(&doc, &mut out);
                out
            })
            .unwrap_or_default())
    }
}

/// How many times `clean_up` reads and writes a Cluster whose roles others change at the same time.
const ROLE_TRIES: u32 = 3;

fn role_names(cluster: &serde_json::Value) -> Vec<String> {
    cluster["spec"]["managed"]["roles"]
        .as_array()
        .map(|roles| {
            roles
                .iter()
                .filter_map(|r| r["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn has_absent_entry(cluster: &serde_json::Value) -> bool {
    cluster["spec"]["managed"]["roles"]
        .as_array()
        .is_some_and(|roles| roles.iter().any(|r| r["ensure"] == "absent"))
}

/// The policy that governs a release: data is dropped only if the policy the provisioner remembers (the last `ensure`) and the one the
/// service has now both say `Delete`. The present `Retain` always wins, and so does a remembered one.
fn effective(
    remembered: aap_ports::DeletionPolicy,
    present: aap_ports::DeletionPolicy,
) -> aap_ports::DeletionPolicy {
    match (remembered, present) {
        (aap_ports::DeletionPolicy::Delete, aap_ports::DeletionPolicy::Delete) => {
            aap_ports::DeletionPolicy::Delete
        }
        _ => aap_ports::DeletionPolicy::Retain,
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

impl StoreProvisioner for CnpgStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities {
            cnpg: true,
            shared_postgres: false,
        }
    }

    async fn ensure(&self, id: &StoreId, spec: &StoreSpec) -> Result<StoreStatus, StoreError> {
        spec.check()?;
        match &spec.kind {
            StoreKind::Secret(_) => self.secrets.ensure(id, spec).await,
            StoreKind::Cnpg(cnpg) => self.ensure_cluster(id, spec, cnpg).await,
            StoreKind::CnpgRef(r) => self.ensure_ref(id, spec, r).await,
            StoreKind::SharedPostgres(_) => Err(StoreError::Unsupported(
                "a database on the shared PostgreSQL cluster (it is served by aap-store-postgres, which wraps this store)",
            )),
        }
    }

    async fn release(
        &self,
        id: &StoreId,
        present: aap_ports::DeletionPolicy,
    ) -> Result<ReleaseOutcome, StoreError> {
        let secret = self.secrets.release(id, present).await?;
        let cluster = self.release_cluster(id, present).await?;
        let database = self.release_managed(id, present).await?;
        Ok(ReleaseOutcome {
            existed: secret.existed || cluster.existed || database.existed,
            retained: cluster.retained || database.retained,
        })
    }

    async fn retained(&self, scope: &str) -> Result<Vec<RetainedStore>, StoreError> {
        // A missing CloudNativePG API is no Cluster: nothing is retained.
        if !self.installed().await? {
            return Ok(Vec::new());
        }
        let api: Api<DynamicObject> = if scope.is_empty() {
            Api::all_with(self.client.clone(), &cluster::api_resource())
        } else {
            self.api(scope)
        };
        let ours = ListParams::default().labels(&format!("{MANAGED_BY_LABEL}={MANAGED_BY_VALUE}"));
        let mut items = api
            .list(&ours)
            .await
            .map_err(|e| map("the Clusters of the operator", e))?
            .items;
        let databases: Api<DynamicObject> = if scope.is_empty() {
            Api::all_with(self.client.clone(), &cluster::database_api_resource())
        } else {
            self.databases(scope)
        };
        // Without the right to list Databases (`storeCnpgDatabases` off) there are none of ours to find.
        match databases.list(&ours).await {
            Ok(list) => items.extend(list.items),
            Err(kube::Error::Api(status)) if status.code == 403 || status.code == 404 => {}
            Err(e) => return Err(map("the Databases of the operator", e)),
        }
        Ok(items
            .into_iter()
            .filter_map(|c| {
                let meta = &c.metadata;
                let at = meta.annotations.as_ref()?.get(RETAINED_AT_ANNOTATION)?;
                Some(RetainedStore {
                    id: StoreId::new(
                        meta.namespace.clone()?,
                        meta.labels.as_ref()?.get(INSTANCE_LABEL)?.clone(),
                    ),
                    retained_at: at.parse().ok()?,
                })
            })
            .collect())
    }

    /// Remove the `ensure: absent` role entries this operator left in Clusters of someone else, once CloudNativePG has dropped the
    /// role (see [`managed::without_dropped`]). Each Cluster is read, changed on the version read, and read again when another
    /// writer got there first, up to [`ROLE_TRIES`] times. A failure on one Cluster does not stop the others; the first is returned.
    async fn clean_up(&self, scope: &str, now: i64) -> Result<Vec<String>, StoreError> {
        if !self.installed().await? {
            return Ok(Vec::new());
        }
        let api: Api<DynamicObject> = if scope.is_empty() {
            Api::all_with(self.client.clone(), &cluster::api_resource())
        } else {
            self.api(scope)
        };
        let clusters = api
            .list(&ListParams::default())
            .await
            .map_err(|e| map("the Clusters", e))?
            .items;
        let (mut removed, mut failed) = (Vec::new(), None);
        for listed in clusters {
            let (Some(ns), Some(name)) = (
                listed.metadata.namespace.clone(),
                listed.metadata.name.clone(),
            ) else {
                continue;
            };
            // Only a Cluster with an entry of ours that is absent is read again; most have none.
            if !has_absent_entry(&listed.data) {
                continue;
            }
            match self
                .reap_roles(&self.api(&ns), &ns, &name, listed, now)
                .await
            {
                Ok(names) => removed.extend(names.into_iter().map(|n| format!("{ns}/{n}"))),
                Err(e) => failed = failed.or(Some(e)),
            }
        }
        failed.map_or(Ok(removed), Err)
    }

    async fn purge(&self, id: &StoreId) -> Result<ReleaseOutcome, StoreError> {
        let name = cluster_name(id.name());
        let api = self.api(id.scope());
        // Read again: only a Cluster that is ours and still carries the mark is deleted. A running service's does not.
        let marked = |c: &DynamicObject| {
            is_ours(&c.metadata, id)
                && c.metadata
                    .annotations
                    .as_ref()
                    .is_some_and(|a| a.contains_key(RETAINED_AT_ANNOTATION))
        };
        // A database made on a Cluster of someone else: its data is dropped by the reclaim policy `delete`, set just before.
        let databases = self.databases(id.scope());
        let db_name = managed::object_name(id.name());
        if let Some(found) = Self::get(&databases, &db_name).await?.filter(marked) {
            databases
                .patch(
                    &db_name,
                    &PatchParams {
                        field_manager: Some(FIELD_MANAGER.to_owned()),
                        ..PatchParams::default()
                    },
                    &Patch::Merge(json!({"spec": {"databaseReclaimPolicy": "delete"}})),
                )
                .await
                .map_err(|e| map(format!("Database {db_name}"), e))?;
            self.drop_managed(id, &databases, &db_name, &found).await?;
            return Ok(ReleaseOutcome {
                existed: true,
                retained: false,
            });
        }
        let Some(found) = Self::get(&api, &name).await?.filter(marked) else {
            return Ok(ReleaseOutcome::default());
        };
        let _ = found;
        match api.delete(&name, &DeleteParams::background()).await {
            Ok(_) => Ok(ReleaseOutcome {
                existed: true,
                retained: false,
            }),
            Err(kube::Error::Api(status)) if status.code == 404 => Ok(ReleaseOutcome::default()),
            Err(e) => Err(map(format!("Cluster {name}"), e)),
        }
    }
}

#[cfg(feature = "testkit")]
impl aap_ports::testkit::StoreUnderTest for CnpgStore {
    #[allow(clippy::panic)]
    async fn materialised(&self, id: &StoreId) -> Vec<String> {
        self.plain_text(id)
            .await
            .unwrap_or_else(|e| panic!("reading the Cluster of {id}: {e}"))
    }
}
