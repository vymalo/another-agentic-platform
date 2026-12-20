//! `StoreProvisioner`: where an agent's durable run ledger lives.

use std::future::Future;

use serde::{Deserialize, Serialize};

use crate::{DeletionPolicy, OwnerHandle, SecretRef, StoreError, StoreId};

/// The key of the connection string in the Secret CloudNativePG makes for a cluster.
pub const CNPG_URI_KEY: &str = "uri";

/// The Secret that holds the connection string of the operator-owned cluster of a service:
/// `<service>-db-app`, key `uri` (CloudNativePG names the Secret of a cluster `<cluster>-app`, and
/// the cluster is `<service>-db`). One definition, used by `aap-domain` for `DATABASE_URL` and by
/// every provisioner for its status.
pub fn cnpg_connection(service: &str) -> SecretRef {
    SecretRef::new(format!("{service}-db-app"), CNPG_URI_KEY)
}

/// The key of the connection string in the Secret the operator makes for a shared-Postgres store.
pub const SHARED_POSTGRES_URI_KEY: &str = "uri";

/// The Secret the operator makes for the database of a service on the shared PostgreSQL cluster:
/// `<service>-db`, key `uri` (AD-024, amended). One definition, used by `aap-domain` for `DATABASE_URL` and by the
/// provisioner for the Secret it creates.
pub fn shared_postgres_connection(service: &str) -> SecretRef {
    SecretRef::new(format!("{service}-db"), SHARED_POSTGRES_URI_KEY)
}

/// What the controller asks of a provisioner.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreSpec {
    /// Whose store it is.
    pub owner: OwnerHandle,
    /// What a release does to data.
    pub deletion: DeletionPolicy,
    /// Which kind.
    pub kind: StoreKind,
}

impl StoreSpec {
    /// The invariants every provisioner relies on.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidSpec`].
    pub fn check(&self) -> Result<(), StoreError> {
        match &self.kind {
            StoreKind::Secret(s) if s.name.is_empty() || s.key.is_empty() => Err(
                StoreError::InvalidSpec("the Secret reference needs a name and a key".into()),
            ),
            StoreKind::SharedPostgres(s) if s.secret.name.is_empty() || s.secret.key.is_empty() => {
                Err(StoreError::InvalidSpec(
                    "the Secret of a shared-Postgres store needs a name and a key".into(),
                ))
            }
            StoreKind::CnpgRef(r) if r.cluster.is_empty() => Err(StoreError::InvalidSpec(
                "a CloudNativePG reference needs a cluster name".into(),
            )),
            StoreKind::CnpgRef(r)
                if r.database.as_ref().is_some_and(String::is_empty)
                    || r.secret.name.is_empty()
                    || r.secret.key.is_empty() =>
            {
                Err(StoreError::InvalidSpec(
                    "a CloudNativePG reference needs a database name, when it has one, and a Secret name and key".into(),
                ))
            }
            StoreKind::Cnpg(c) if c.instances == 0 => Err(StoreError::InvalidSpec(
                "a cluster needs at least one instance".into(),
            )),
            StoreKind::Cnpg(c) if c.size.is_empty() => Err(StoreError::InvalidSpec(
                "a cluster needs a storage size".into(),
            )),
            _ => Ok(()),
        }
    }
}

/// Which kind of store. Closed on purpose: a new kind must fail to compile in every provisioner.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StoreKind {
    /// A Secret someone else owns holds the connection string. Nothing is made.
    Secret(SecretRef),
    /// An operator-owned CloudNativePG cluster `<service>-db`.
    Cnpg(CnpgSpec),
    /// A database and a role of the service's own on the one shared PostgreSQL cluster the operator is configured with.
    /// The operator makes them and the Secret that holds the connection string (AD-024, amended).
    SharedPostgres(SharedPostgresSpec),
    /// A CloudNativePG `Cluster` that someone else made. With a `database` the provisioner only reads that `Database`. Without
    /// one it makes the `Database`, its role and its Secret on the Cluster (AD-024, proposed amendment).
    CnpgRef(CnpgRefSpec),
}

/// A reference to a CloudNativePG `Cluster` (and maybe a `Database`) of the service's own namespace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CnpgRefSpec {
    /// The `Cluster`.
    pub cluster: String,
    /// A `Database` object someone else made, to use as it is. `None`: the operator makes the database, its role and the Secret.
    pub database: Option<String>,
    /// The Secret key that holds the connection string: the one the service names with a `Database`, and without one the
    /// `<service>-db` key `uri` the operator makes ([`shared_postgres_connection`]).
    pub secret: SecretRef,
}

/// A database and role of one service on the shared PostgreSQL cluster. Both are named for the service.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedPostgresSpec {
    /// The Secret key the operator writes the connection string to, and the service reads (`DATABASE_URL`).
    pub secret: SecretRef,
}

/// An operator-owned CloudNativePG cluster.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CnpgSpec {
    /// Instances of the cluster.
    pub instances: u32,
    /// Size of each instance's volume, a quantity string (`5Gi`).
    pub size: String,
    /// Storage class. `None`: the cluster's default.
    pub storage_class: Option<String>,
    /// CPU and memory requests and limits of each instance, as the JSON of a Kubernetes
    /// `ResourceRequirements`. `None`: none.
    #[serde(default)]
    pub resources: Option<serde_json::Value>,
    /// Size of a volume for the write-ahead log. `None`: the log stays on the data volume.
    #[serde(default)]
    pub wal_size: Option<String>,
    /// Storage class of the log's volume. `None`: the cluster's default.
    #[serde(default)]
    pub wal_storage_class: Option<String>,
    /// PostgreSQL parameters (already checked against the allow-list). Empty: CloudNativePG's own.
    #[serde(default)]
    pub parameters: std::collections::BTreeMap<String, String>,
}

/// How a store is doing: the reasons of the `StoreReady` condition that are not errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StoreState {
    /// A Secret is referenced (`SecretReferenced`). The provisioner cannot read Secrets and does
    /// not check that it exists: the kubelet's answer in the pod's status is how the controller
    /// learns.
    SecretReferenced,
    /// The cluster is ready (`ClusterReady`).
    ClusterReady,
    /// The cluster exists and is not ready yet (`ClusterNotReady`).
    ClusterNotReady,
    /// The service's database and role exist on the shared cluster and the Secret holds its connection string
    /// (`DatabaseReady`).
    DatabaseReady,
}

/// What a provisioner says of a store.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreStatus {
    /// How it is doing.
    pub state: StoreState,
    /// The Secret key that holds the connection string (`DATABASE_URL`).
    pub connection: SecretRef,
}

/// What a provisioner can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreCapabilities {
    /// [`StoreKind::Cnpg`] is served. Without it `ensure` of that kind fails with
    /// [`StoreError::Unsupported`]; a provisioner whose backend lacks the CloudNativePG API at run
    /// time fails with [`StoreError::NotInstalled`] instead.
    pub cnpg: bool,
    /// [`StoreKind::SharedPostgres`] is served. Without it `ensure` of that kind fails with
    /// [`StoreError::Unsupported`].
    pub shared_postgres: bool,
}

/// What a release left behind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseOutcome {
    /// There was something to release.
    pub existed: bool,
    /// Data stays, because the deletion policy is `Retain`.
    pub retained: bool,
}

/// A store whose service is gone and whose data was kept (`Retain`), with when it was let go.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetainedStore {
    /// Whose store it was.
    pub id: StoreId,
    /// When the release happened, in seconds since the Unix epoch.
    pub retained_at: i64,
}

/// Makes the store of an agent exist.
///
/// The same conventions as [`RuntimeProvider`](crate::RuntimeProvider): native `async fn`s with a
/// `Send` bound, idempotent, the id is the identity, and the deletion policy of the last `ensure`
/// is what `release` honours.
pub trait StoreProvisioner: Send + Sync {
    /// What this provisioner can do.
    fn capabilities(&self) -> StoreCapabilities;

    /// Make the store match `spec` and say how it is doing.
    ///
    /// # Errors
    ///
    /// `InvalidSpec` when [`StoreSpec::check`] fails, `Unsupported` for a kind the provisioner does
    /// not serve, `NotInstalled` when the backend lacks the API the kind needs.
    fn ensure(
        &self,
        id: &StoreId,
        spec: &StoreSpec,
    ) -> impl Future<Output = Result<StoreStatus, StoreError>> + Send;

    /// Let go of the store, deleting its data only when the deletion policy is `Delete`. Releasing
    /// what is not there is a success with `existed: false`.
    ///
    /// `present` is the policy the service has NOW, read from the object itself. The provisioner also remembers the policy of its
    /// last `ensure`, which may be older (a person changed `Delete` to `Retain` and deleted at once, or the config did not
    /// resolve, so no `ensure` carried the change). **Data is dropped only if both say `Delete`**: either `Retain` keeps it, and
    /// the present one always wins. A kept store is marked and its data objects are set to keep it (a reclaim policy that
    /// would drop the data later is turned to retain).
    ///
    /// # Errors
    ///
    /// `Unavailable` when the backend cannot be reached.
    fn release(
        &self,
        id: &StoreId,
        present: DeletionPolicy,
    ) -> impl Future<Output = Result<ReleaseOutcome, StoreError>> + Send;

    /// The stores of `scope` whose data was kept by a `release` with `Retain` and not claimed since, with the time of
    /// that release. A store of a running service is never in it: `ensure` clears the mark. The default is none,
    /// for a provisioner that keeps nothing of its own.
    ///
    /// # Errors
    ///
    /// `Unavailable` when the backend cannot be reached.
    fn retained(
        &self,
        scope: &str,
    ) -> impl Future<Output = Result<Vec<RetainedStore>, StoreError>> + Send {
        let _ = scope;
        async { Ok(Vec::new()) }
    }

    /// Delete the data of a retained store (the retention period ran out). Refuses, with
    /// `existed: false`, a store that is not retained: a running service's data is never purged here.
    ///
    /// # Errors
    ///
    /// `Unavailable` when the backend cannot be reached.
    fn purge(
        &self,
        id: &StoreId,
    ) -> impl Future<Output = Result<ReleaseOutcome, StoreError>> + Send {
        let _ = id;
        async { Ok(ReleaseOutcome::default()) }
    }

    /// Remove what a released store left in an object of someone else, once the backend has finished with it (`now` is seconds
    /// since the Unix epoch). The retention sweep calls it for each scope. It returns `namespace/name` of each leftover removed. The
    /// default removes none, for a provisioner that leaves nothing behind.
    ///
    /// # Errors
    ///
    /// `Unavailable` when the backend cannot be reached; `Conflict` when another writer changed the object each time it was tried.
    fn clean_up(
        &self,
        scope: &str,
        now: i64,
    ) -> impl Future<Output = Result<Vec<String>, StoreError>> + Send {
        let _ = (scope, now);
        async { Ok(Vec::new()) }
    }
}

/// An `Arc` of a provisioner is a provisioner: every call is the one it wraps. It is how a composition root hands
/// the same provisioner to several controllers (the operator holds one shard per namespace, K6b) when the
/// provisioner is not `Clone` itself, and it changes nothing of what a call does.
impl<T: StoreProvisioner + ?Sized> StoreProvisioner for std::sync::Arc<T> {
    fn capabilities(&self) -> StoreCapabilities {
        (**self).capabilities()
    }

    fn ensure(
        &self,
        id: &StoreId,
        spec: &StoreSpec,
    ) -> impl Future<Output = Result<StoreStatus, StoreError>> + Send {
        (**self).ensure(id, spec)
    }

    fn release(
        &self,
        id: &StoreId,
        present: DeletionPolicy,
    ) -> impl Future<Output = Result<ReleaseOutcome, StoreError>> + Send {
        (**self).release(id, present)
    }

    fn retained(
        &self,
        scope: &str,
    ) -> impl Future<Output = Result<Vec<RetainedStore>, StoreError>> + Send {
        (**self).retained(scope)
    }

    fn purge(
        &self,
        id: &StoreId,
    ) -> impl Future<Output = Result<ReleaseOutcome, StoreError>> + Send {
        (**self).purge(id)
    }

    fn clean_up(
        &self,
        scope: &str,
        now: i64,
    ) -> impl Future<Output = Result<Vec<String>, StoreError>> + Send {
        (**self).clean_up(scope, now)
    }
}
