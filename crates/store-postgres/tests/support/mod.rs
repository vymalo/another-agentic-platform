//! Fakes of the two things the store talks to: the shared cluster and the API server's Secrets. They keep their state in a
//! `tokio` mutex (no `std::sync` primitive anywhere, AD-081) and interpret the store's statements.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::sync::Arc;

use aap_store_postgres::{
    Admin, AdminError, Created, Password, SecretSpec, Secrets, SecretsError, Statement,
};
use tokio::sync::Mutex;

#[derive(Clone, Debug, Default)]
pub struct Db {
    pub owner: String,
    pub comment: Option<String>,
    pub connect_revoked: bool,
}

#[derive(Debug, Default)]
pub struct ClusterState {
    pub roles: BTreeMap<String, String>,
    pub databases: BTreeMap<String, Db>,
    /// The kind of every statement that ran, in order (`create-role`, ...), never a password.
    pub log: Vec<&'static str>,
    /// The next statement of this kind fails.
    pub fail: Option<&'static str>,
}

#[derive(Clone, Default)]
pub struct FakeCluster(pub Arc<Mutex<ClusterState>>);

fn kind(s: &Statement) -> &'static str {
    match s {
        Statement::CreateRole { .. } => "create-role",
        Statement::SetPassword { .. } => "set-password",
        Statement::CreateDatabase { .. } => "create-database",
        Statement::RevokeConnect { .. } => "revoke-connect",
        Statement::Comment { .. } => "comment",
        Statement::DropDatabase { .. } => "drop-database",
        Statement::DropRole { .. } => "drop-role",
    }
}

impl FakeCluster {
    pub async fn log(&self) -> Vec<&'static str> {
        self.0.lock().await.log.clone()
    }

    pub async fn clear_log(&self) {
        self.0.lock().await.log.clear();
    }

    pub async fn fail_next(&self, kind: &'static str) {
        self.0.lock().await.fail = Some(kind);
    }

    pub async fn password_of(&self, role: &str) -> Option<String> {
        self.0.lock().await.roles.get(role).cloned()
    }

    pub async fn database(&self, name: &str) -> Option<Db> {
        self.0.lock().await.databases.get(name).cloned()
    }

    /// A database somebody else made: no comment of ours.
    pub async fn add_foreign_database(&self, name: &str, comment: Option<&str>) {
        self.0.lock().await.databases.insert(
            name.to_owned(),
            Db {
                owner: "someone".into(),
                comment: comment.map(str::to_owned),
                connect_revoked: false,
            },
        );
    }
}

impl Admin for FakeCluster {
    async fn role_exists(&self, role: &str) -> Result<bool, AdminError> {
        Ok(self.0.lock().await.roles.contains_key(role))
    }

    async fn database_comment(&self, database: &str) -> Result<Option<Option<String>>, AdminError> {
        Ok(self
            .0
            .lock()
            .await
            .databases
            .get(database)
            .map(|d| d.comment.clone()))
    }

    async fn commented_databases(&self) -> Result<Vec<(String, String)>, AdminError> {
        Ok(self
            .0
            .lock()
            .await
            .databases
            .iter()
            .filter_map(|(n, d)| Some((n.clone(), d.comment.clone()?)))
            .collect())
    }

    async fn execute(&self, statement: Statement) -> Result<(), AdminError> {
        // What the real statement would refuse as SQL, the fake refuses too.
        statement
            .sql()
            .map_err(|e| AdminError::Refused(e.to_string()))?;
        let mut s = self.0.lock().await;
        let k = kind(&statement);
        if s.fail == Some(k) {
            s.fail = None;
            return Err(AdminError::Unavailable(format!("{k} failed")));
        }
        s.log.push(k);
        match statement {
            Statement::CreateRole { role, password } => {
                if s.roles.contains_key(&role) {
                    return Err(AdminError::Unavailable("the role exists".into()));
                }
                s.roles.insert(role, password.expose().to_owned());
            }
            Statement::SetPassword { role, password } => {
                let Some(p) = s.roles.get_mut(&role) else {
                    return Err(AdminError::Unavailable("no such role".into()));
                };
                *p = password.expose().to_owned();
            }
            Statement::CreateDatabase { database, owner } => {
                if s.databases.contains_key(&database) {
                    return Err(AdminError::Unavailable("the database exists".into()));
                }
                s.databases.insert(
                    database,
                    Db {
                        owner,
                        ..Db::default()
                    },
                );
            }
            Statement::RevokeConnect { database } => {
                if let Some(d) = s.databases.get_mut(&database) {
                    d.connect_revoked = true;
                }
            }
            Statement::Comment { database, text } => {
                if let Some(d) = s.databases.get_mut(&database) {
                    d.comment = Some(text);
                }
            }
            Statement::DropDatabase { database } => {
                s.databases.remove(&database);
            }
            Statement::DropRole { role } => {
                s.roles.remove(&role);
            }
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct SecretsState {
    /// `(namespace, name)` to the spec as made.
    pub made: BTreeMap<(String, String), SecretSpec>,
    pub creates: usize,
    pub fail_create: bool,
}

#[derive(Clone, Default)]
pub struct FakeSecrets(pub Arc<Mutex<SecretsState>>);

impl FakeSecrets {
    pub async fn get(&self, namespace: &str, name: &str) -> Option<SecretSpec> {
        self.0
            .lock()
            .await
            .made
            .get(&(namespace.to_owned(), name.to_owned()))
            .cloned()
    }

    /// The garbage collector deleting it with its service.
    pub async fn gc(&self, namespace: &str, name: &str) {
        self.0
            .lock()
            .await
            .made
            .remove(&(namespace.to_owned(), name.to_owned()));
    }

    /// Somebody else's Secret of that name.
    pub async fn add_foreign(&self, namespace: &str, name: &str) {
        self.0.lock().await.made.insert(
            (namespace.to_owned(), name.to_owned()),
            SecretSpec {
                namespace: namespace.to_owned(),
                name: name.to_owned(),
                key: "uri".into(),
                value: Password::new("not-ours"),
                owner: None,
            },
        );
    }

    pub async fn creates(&self) -> usize {
        self.0.lock().await.creates
    }
}

impl Secrets for FakeSecrets {
    async fn create(&self, spec: SecretSpec) -> Result<Created, SecretsError> {
        let mut s = self.0.lock().await;
        if s.fail_create {
            return Err(SecretsError("the API server answered 503".into()));
        }
        let key = (spec.namespace.clone(), spec.name.clone());
        if s.made.contains_key(&key) {
            return Ok(Created::AlreadyThere);
        }
        s.creates += 1;
        s.made.insert(key, spec);
        Ok(Created::Made)
    }

    async fn delete(&self, namespace: &str, name: &str) -> Result<(), SecretsError> {
        self.0
            .lock()
            .await
            .made
            .remove(&(namespace.to_owned(), name.to_owned()));
        Ok(())
    }
}
