//! `StoreProvisioner` for a referenced Secret (§59a, "Secrets and databases", AD-024).
//!
//! A service whose `store.postgres.secretRef` names a Secret key needs nothing made: someone else
//! owns the Secret and the database behind it. This provisioner checks the reference is well formed
//! and reports it, so the controller can say `StoreReady: SecretReferenced` and `aap-domain` can
//! hand the same reference to the pod as `DATABASE_URL`.
//!
//! **It never reads a Secret, and it has no client of any kind.** The operator has no right on
//! Secrets (AD-024: a `get` returns the values, and a `list` of keys does not exist), so whether the
//! Secret and its key exist is the kubelet's to say: a pod that references a missing one stays in
//! `CreateContainerConfigError`, which the runtime provider reports as the issue `MissingSecret` and
//! the controller as `RuntimeReady: False`, reason `MissingSecret`. That is why [`StoreState`] has
//! `SecretReferenced` and not a `SecretFound`.
//!
//! A cluster kind is refused as [`StoreError::Unsupported`]: it is `store-cnpg`'s (S6).

#![warn(missing_docs)]

use std::collections::BTreeSet;
use tokio::sync::Mutex;

use aap_ports::{
    ReleaseOutcome, StoreCapabilities, StoreError, StoreId, StoreKind, StoreProvisioner, StoreSpec,
    StoreState, StoreStatus,
};

/// The provisioner of referenced Secrets. It keeps the ids it was asked about (so that releasing
/// what it never saw says `existed: false`, as the contract wants) and nothing else.
#[derive(Debug, Default)]
pub struct SecretStore {
    known: Mutex<BTreeSet<StoreId>>,
}

impl SecretStore {
    /// A provisioner that has seen nothing yet.
    pub fn new() -> Self {
        Self::default()
    }
}

impl StoreProvisioner for SecretStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities {
            cnpg: false,
            shared_postgres: false,
        }
    }

    async fn ensure(&self, id: &StoreId, spec: &StoreSpec) -> Result<StoreStatus, StoreError> {
        spec.check()?;
        match &spec.kind {
            StoreKind::Secret(reference) => {
                self.known.lock().await.insert(id.clone());
                Ok(StoreStatus {
                    state: StoreState::SecretReferenced,
                    connection: reference.clone(),
                })
            }
            StoreKind::Cnpg(_) => Err(StoreError::Unsupported(
                "an operator-owned CloudNativePG cluster (store-cnpg is not built into this operator)",
            )),
            StoreKind::CnpgRef(_) => Err(StoreError::Unsupported(
                "a CloudNativePG reference (store-cnpg is not built into this operator)",
            )),
            StoreKind::SharedPostgres(_) => Err(StoreError::Unsupported(
                "a database on the shared PostgreSQL cluster (store-postgres is not built into this operator)",
            )),
        }
    }

    async fn release(
        &self,
        id: &StoreId,
        _present: aap_ports::DeletionPolicy,
    ) -> Result<ReleaseOutcome, StoreError> {
        // A Secret someone else owns holds no data of ours: nothing is retained and nothing deleted,
        // whatever the deletion policy says.
        let existed = self.known.lock().await.remove(id);
        Ok(ReleaseOutcome {
            existed,
            retained: false,
        })
    }
}

#[cfg(feature = "testkit")]
impl aap_ports::testkit::StoreUnderTest for SecretStore {
    async fn materialised(&self, _id: &StoreId) -> Vec<String> {
        // It writes nothing anywhere.
        Vec::new()
    }
}
