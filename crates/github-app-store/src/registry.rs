//! An [`AppRegistry`] in Kubernetes ConfigMaps.
//!
//! One ConfigMap for each person and scope, named `github-app-<hash>` after a SHA-256 of both, so the
//! name is a valid object name for any subject. Its one key, `record`, is the [`AppRecord`] as JSON:
//! ids, a slug, an owner login and a path in the secret store, **never a secret**.

use std::future::Future;

use aap_github_app::{AppRecord, AppRegistry, AppScope, RegistryError};
use aws_lc_rs::digest;
use k8s_openapi::api::core::v1::ConfigMap;
use kube::Client;
use kube::api::{Api, ObjectMeta, Patch, PatchParams};

/// The label every ConfigMap of the registry carries.
pub const LABEL: &str = "app.kubernetes.io/component";
/// Its value.
pub const LABEL_VALUE: &str = "github-app-registry";
/// The one key.
pub const KEY: &str = "record";
const FIELD_MANAGER: &str = "aap-github-app";

/// Why a ConfigMap call failed. The text is the API server's, which never holds a value.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct ConfigMapsError(pub String);

/// The two calls the registry needs on ConfigMaps of one namespace.
pub trait ConfigMaps: Send + Sync {
    /// The `record` of the ConfigMap `name`, or `None` when there is none.
    fn get(
        &self,
        name: &str,
    ) -> impl Future<Output = Result<Option<String>, ConfigMapsError>> + Send;

    /// Make or replace the ConfigMap `name` with this `record`.
    fn put(
        &self,
        name: &str,
        record: String,
    ) -> impl Future<Output = Result<(), ConfigMapsError>> + Send;
}

/// The ConfigMaps of a cluster, in one namespace.
#[derive(Clone)]
pub struct KubeConfigMaps {
    api: Api<ConfigMap>,
}

impl KubeConfigMaps {
    /// In `namespace`, over `client`.
    pub fn new(client: Client, namespace: &str) -> Self {
        Self {
            api: Api::namespaced(client, namespace),
        }
    }
}

fn describe(e: kube::Error) -> ConfigMapsError {
    ConfigMapsError(match e {
        kube::Error::Api(status) => format!(
            "the API server answered {}: {}",
            status.code, status.message
        ),
        other => format!("the API server cannot be reached ({other})"),
    })
}

impl ConfigMaps for KubeConfigMaps {
    async fn get(&self, name: &str) -> Result<Option<String>, ConfigMapsError> {
        let found = self.api.get_opt(name).await.map_err(describe)?;
        Ok(found.and_then(|cm| cm.data).and_then(|mut d| d.remove(KEY)))
    }

    async fn put(&self, name: &str, record: String) -> Result<(), ConfigMapsError> {
        let cm = ConfigMap {
            metadata: ObjectMeta {
                name: Some(name.to_owned()),
                labels: Some([(LABEL.to_owned(), LABEL_VALUE.to_owned())].into()),
                ..ObjectMeta::default()
            },
            data: Some([(KEY.to_owned(), record)].into()),
            ..ConfigMap::default()
        };
        // Server-side apply: create or replace in one call, with the rights `create` and `patch`.
        self.api
            .patch(
                name,
                &PatchParams::apply(FIELD_MANAGER).force(),
                &Patch::Apply(&cm),
            )
            .await
            .map_err(describe)?;
        Ok(())
    }
}

/// The registry over a [`ConfigMaps`].
#[derive(Clone)]
pub struct ConfigMapAppRegistry<C> {
    maps: C,
}

impl<C: ConfigMaps> ConfigMapAppRegistry<C> {
    /// On these ConfigMaps.
    pub fn new(maps: C) -> Self {
        Self { maps }
    }
}

/// `github-app-<32 hex>`: of the person and the scope, which cannot collide with another pair
/// because the two are joined with a byte that neither holds.
pub fn name_of(person: &str, scope: &AppScope) -> String {
    let mut input = person.as_bytes().to_vec();
    input.push(0);
    input.extend_from_slice(scope.key().as_bytes());
    let hex: String = digest::digest(&digest::SHA256, &input)
        .as_ref()
        .iter()
        .take(16)
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("github-app-{hex}")
}

fn unavailable(e: &ConfigMapsError) -> RegistryError {
    RegistryError::Unavailable(e.0.clone())
}

impl<C: ConfigMaps> AppRegistry for ConfigMapAppRegistry<C> {
    async fn record(&self, record: AppRecord) -> Result<(), RegistryError> {
        let name = name_of(&record.person, &record.scope);
        let json = serde_json::to_string(&record)
            .map_err(|_| RegistryError::Unavailable("the record cannot be written".into()))?;
        self.maps
            .put(&name, json)
            .await
            .map_err(|e| unavailable(&e))
    }

    async fn find(
        &self,
        person: &str,
        scope: &AppScope,
    ) -> Result<Option<AppRecord>, RegistryError> {
        let Some(json) = self
            .maps
            .get(&name_of(person, scope))
            .await
            .map_err(|e| unavailable(&e))?
        else {
            return Ok(None);
        };
        let record: AppRecord = serde_json::from_str(&json)
            .map_err(|_| RegistryError::Unavailable("a stored record is not readable".into()))?;
        // The name is a hash: what it holds must still be this person's and this scope's.
        if record.person == person && &record.scope == scope {
            Ok(Some(record))
        } else {
            Err(RegistryError::Unavailable(
                "a stored record belongs to another person".into(),
            ))
        }
    }
}
