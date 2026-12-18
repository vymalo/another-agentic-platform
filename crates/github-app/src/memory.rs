//! In-memory adapters of the two seams, for tests and for a deployment with nothing better yet.

use std::collections::BTreeMap;
use std::sync::Arc;

use tokio::sync::Mutex;

use crate::ports::{
    AppRecord, AppRegistry, AppScope, AppSecrets, RegistryError, SecretError, SecretPath,
    SecretWriter,
};

/// The fields written at one path.
type Written = BTreeMap<&'static str, String>;

/// A [`SecretWriter`] that keeps what it was given in memory. The seam has no read; this adapter has
/// [`reveal`](Self::reveal) for a test to check what was written, and nothing in this crate calls it.
#[derive(Clone, Default)]
pub struct MemorySecretWriter {
    written: Arc<Mutex<BTreeMap<SecretPath, Written>>>,
    fail: Arc<Mutex<bool>>,
}

impl MemorySecretWriter {
    /// An empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Make the next writes fail as an unavailable store.
    pub async fn unavailable(&self, on: bool) {
        *self.fail.lock().await = on;
    }

    /// The paths written, in order.
    pub async fn paths(&self) -> Vec<SecretPath> {
        self.written.lock().await.keys().cloned().collect()
    }

    /// The webhook secret written at `path`. **For a test**: the seam has no such call.
    pub async fn reveal_webhook(&self, path: &SecretPath) -> Option<String> {
        self.written
            .lock()
            .await
            .get(path)
            .and_then(|f| f.get("webhook_secret").cloned())
    }

    /// The private key written at `path`. **For a test**: the seam has no such call.
    pub async fn reveal(&self, path: &SecretPath) -> Option<String> {
        self.written
            .lock()
            .await
            .get(path)
            .and_then(|f| f.get("private_key").cloned())
    }
}

impl SecretWriter for MemorySecretWriter {
    async fn put(&self, path: &SecretPath, secrets: AppSecrets) -> Result<(), SecretError> {
        if *self.fail.lock().await {
            return Err(SecretError::Unavailable(
                "the memory store was told to fail".into(),
            ));
        }
        let fields: Written = match secrets {
            AppSecrets::Webhook { webhook_secret } => {
                BTreeMap::from([("webhook_secret", webhook_secret.expose().to_owned())])
            }
            AppSecrets::Key {
                private_key_pem,
                client_secret,
            } => BTreeMap::from([
                ("private_key", private_key_pem.expose().to_owned()),
                ("client_secret", client_secret.expose().to_owned()),
            ]),
        };
        self.written.lock().await.insert(path.clone(), fields);
        Ok(())
    }
}

/// An [`AppRegistry`] in memory.
#[derive(Clone, Default)]
pub struct MemoryAppRegistry {
    records: Arc<Mutex<BTreeMap<(String, AppScope), AppRecord>>>,
}

impl MemoryAppRegistry {
    /// An empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Every record.
    pub async fn all(&self) -> Vec<AppRecord> {
        self.records.lock().await.values().cloned().collect()
    }
}

impl AppRegistry for MemoryAppRegistry {
    async fn record(&self, record: AppRecord) -> Result<(), RegistryError> {
        self.records
            .lock()
            .await
            .insert((record.person.clone(), record.scope.clone()), record);
        Ok(())
    }

    async fn find_by_hook(&self, hook: &str) -> Result<Option<AppRecord>, RegistryError> {
        if hook.is_empty() {
            return Ok(None);
        }
        Ok(self
            .records
            .lock()
            .await
            .values()
            .find(|r| r.hook == hook)
            .cloned())
    }

    async fn find(
        &self,
        person: &str,
        scope: &AppScope,
    ) -> Result<Option<AppRecord>, RegistryError> {
        Ok(self
            .records
            .lock()
            .await
            .get(&(person.to_owned(), scope.clone()))
            .cloned())
    }
}
