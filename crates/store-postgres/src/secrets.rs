//! The Secret that holds an agent's connection string: the one object of the operator's with a value in it.
//!
//! The operator may `create` and `delete` Secrets, and nothing else: it cannot `get`, `list` or `watch` one (AD-024, amended). So
//! `create` answers "made" or "there already", and nothing here ever reads a value back. The Secret is owned by the agent's
//! `AgentService`, so the garbage collector deletes it with the service, which needs no right of the operator.

use std::future::Future;

use aap_ports::OwnerHandle;
use k8s_openapi::api::core::v1::Secret;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{ObjectMeta, OwnerReference};
use kube::api::{DeleteParams, PostParams};
use kube::{Api, Client};
use serde::Deserialize;

use crate::admin::Password;

/// The label every Secret of the store carries.
pub const MANAGED_BY_LABEL: &str = "app.kubernetes.io/managed-by";
/// The value of [`MANAGED_BY_LABEL`].
pub const MANAGED_BY_VALUE: &str = "aap-operator";

/// Why a call on a Secret failed. The text is the API server's, which never holds a value.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct SecretsError(pub String);

/// What `create` found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Created {
    /// The Secret was not there, and now is.
    Made,
    /// A Secret of that name is there. Whose it is, and what it holds, is not known: the operator cannot read it.
    AlreadyThere,
}

/// The Secret to make.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretSpec {
    /// Its namespace.
    pub namespace: String,
    /// Its name.
    pub name: String,
    /// The one key it holds.
    pub key: String,
    /// The value of that key: the connection string.
    pub value: Password,
    /// The owner, from the store's [`OwnerHandle`]. `None`: no owner reference (a handle that is not the Kubernetes provider's).
    pub owner: Option<Owner>,
}

/// The `AgentService` that owns a Secret.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Owner {
    /// `agents.vymalo.com/v1alpha1`.
    #[serde(rename = "apiVersion")]
    pub api_version: String,
    /// `AgentService`.
    pub kind: String,
    /// Its name.
    pub name: String,
    /// Its uid.
    pub uid: String,
}

impl Owner {
    /// The owner a handle stands for, in the encoding the Kubernetes runtime provider gives it (a JSON object of the four
    /// members). A handle that is empty, or a test's, stands for no owner.
    pub fn from_handle(handle: &OwnerHandle) -> Option<Self> {
        let owner: Self = serde_json::from_str(handle.token()).ok()?;
        [&owner.api_version, &owner.kind, &owner.name, &owner.uid]
            .iter()
            .all(|s| !s.is_empty())
            .then_some(owner)
    }
}

/// What the store asks of the API server.
pub trait Secrets: Send + Sync {
    /// Make the Secret. A `409` is [`Created::AlreadyThere`].
    fn create(
        &self,
        spec: SecretSpec,
    ) -> impl Future<Output = Result<Created, SecretsError>> + Send;

    /// Delete the Secret. One that is not there is a success.
    fn delete(
        &self,
        namespace: &str,
        name: &str,
    ) -> impl Future<Output = Result<(), SecretsError>> + Send;
}

/// The Secrets of a cluster, over a `kube::Client`.
#[derive(Clone)]
pub struct KubeSecrets {
    client: Client,
}

impl KubeSecrets {
    /// On this client.
    pub fn new(client: Client) -> Self {
        Self { client }
    }
}

/// The object a [`SecretSpec`] stands for.
pub fn render(spec: &SecretSpec) -> Secret {
    Secret {
        metadata: ObjectMeta {
            name: Some(spec.name.clone()),
            namespace: Some(spec.namespace.clone()),
            labels: Some([(MANAGED_BY_LABEL.to_owned(), MANAGED_BY_VALUE.to_owned())].into()),
            // `controller: true` and no `blockOwnerDeletion`: the second needs a right on the owner's finalizers.
            owner_references: spec.owner.as_ref().map(|o| {
                vec![OwnerReference {
                    api_version: o.api_version.clone(),
                    kind: o.kind.clone(),
                    name: o.name.clone(),
                    uid: o.uid.clone(),
                    controller: Some(true),
                    block_owner_deletion: None,
                }]
            }),
            ..ObjectMeta::default()
        },
        type_: Some("Opaque".to_owned()),
        string_data: Some([(spec.key.clone(), spec.value.expose().to_owned())].into()),
        ..Secret::default()
    }
}

fn describe(error: kube::Error) -> SecretsError {
    SecretsError(match error {
        kube::Error::Api(status) => format!(
            "the API server answered {}: {}",
            status.code, status.message
        ),
        other => format!("the API server cannot be reached ({other})"),
    })
}

impl Secrets for KubeSecrets {
    async fn create(&self, spec: SecretSpec) -> Result<Created, SecretsError> {
        let api: Api<Secret> = Api::namespaced(self.client.clone(), &spec.namespace);
        match api.create(&PostParams::default(), &render(&spec)).await {
            Ok(_) => Ok(Created::Made),
            Err(kube::Error::Api(status)) if status.code == 409 => Ok(Created::AlreadyThere),
            Err(e) => Err(describe(e)),
        }
    }

    async fn delete(&self, namespace: &str, name: &str) -> Result<(), SecretsError> {
        let api: Api<Secret> = Api::namespaced(self.client.clone(), namespace);
        match api.delete(name, &DeleteParams::default()).await {
            Ok(_) => Ok(()),
            Err(kube::Error::Api(status)) if status.code == 404 => Ok(()),
            Err(e) => Err(describe(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(owner: Option<Owner>) -> SecretSpec {
        SecretSpec {
            namespace: "agents".into(),
            name: "coder-me-db".into(),
            key: "uri".into(),
            value: Password::new("postgresql://x"),
            owner,
        }
    }

    #[test]
    fn the_secret_holds_one_key_and_is_owned_by_the_service() {
        let owner = Owner {
            api_version: "agents.vymalo.com/v1alpha1".into(),
            kind: "AgentService".into(),
            name: "coder-me".into(),
            uid: "u-1".into(),
        };
        let secret = render(&spec(Some(owner)));
        assert_eq!(secret.metadata.name.as_deref(), Some("coder-me-db"));
        assert_eq!(secret.string_data.as_ref().map(|d| d.len()), Some(1));
        let refs = secret.metadata.owner_references.unwrap();
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].uid, "u-1");
        assert_eq!(refs[0].controller, Some(true));
        assert_eq!(refs[0].block_owner_deletion, None);
    }

    #[test]
    fn a_handle_that_is_not_the_runtime_providers_stands_for_no_owner() {
        assert_eq!(Owner::from_handle(&OwnerHandle::none()), None);
        assert_eq!(Owner::from_handle(&OwnerHandle::new("owner")), None);
        let json = r#"{"apiVersion":"v1","kind":"K","name":"n","uid":"u"}"#;
        assert_eq!(
            Owner::from_handle(&OwnerHandle::new(json)).map(|o| o.uid),
            Some("u".to_owned())
        );
        let empty_uid = r#"{"apiVersion":"v1","kind":"K","name":"n","uid":""}"#;
        assert_eq!(Owner::from_handle(&OwnerHandle::new(empty_uid)), None);
    }
}
