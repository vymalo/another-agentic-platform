//! `StoreProvisioner` for a database and a role of the service's own on **one shared PostgreSQL cluster** (AD-024, amended).
//!
//! A service whose `spec.store.postgres.shared` is set gets, on the cluster the operator is configured with:
//!
//! 1. a Secret `<service>-db` (key `uri`) in its namespace, owned by its `AgentService`, that holds the connection string;
//! 2. a role `<service>` that can log in, with the password of that string;
//! 3. a database `<service>` owned by that role, which `PUBLIC` cannot connect to.
//!
//! The store is a wrapper: any other kind goes to the provisioner it wraps (`CnpgStore`, or `SecretStore`).
//!
//! * **The Secret is made first, and is the record of the password.** The operator has a right to `create` and `delete`
//!   Secrets and none to `get` one (AD-024, amended), so it cannot read a password back. `create` answers "made": then the
//!   role gets this password (made, or reset if it exists). `create` answers "already there": the role has the password of that
//!   Secret, and is left alone. A failure after the Secret was made removes it, so the retry starts from nothing.
//! * **The comment of the database is the memory** ([`record`]): whose it is, the deletion policy, and when it was let go. A
//!   database without that comment, or with another namespace's, is never touched.
//! * **A password and a connection string never leave a [`Password`]:** no `Debug`, no log line and no error holds one.
//!
//! The administrator is a [`PgAdmin`]: a connection string read from a file of the operator's own pod, so the operator needs no
//! right on a Secret for it. It needs `CREATEDB` and `CREATEROLE`, and in PostgreSQL 16 or later a membership that lets it make
//! a database owned by a role it made: the cluster's superuser, or `createrole_self_grant = 'set, inherit'` on its own role.

#![warn(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod admin;
pub mod record;
pub mod secrets;
pub mod sql;
mod tls;

use std::time::{SystemTime, UNIX_EPOCH};

use aap_ports::{
    DeletionPolicy, ReleaseOutcome, RetainedStore, StoreCapabilities, StoreError, StoreId,
    StoreKind, StoreProvisioner, StoreSpec, StoreState, StoreStatus,
};

pub use admin::{Admin, AdminError, AdminTarget, Password, PgAdmin, Statement};
pub use record::Record;
pub use secrets::{Created, KubeSecrets, Owner, SecretSpec, Secrets, SecretsError};
pub use sql::SslMode;

/// Where the agents reach the shared cluster, as their connection strings say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedPostgresConfig {
    /// The host of the cluster's read-write service, as an agent's pod resolves it.
    pub host: String,
    /// Its port.
    pub port: u16,
    /// How an agent connects.
    pub ssl: SslMode,
    /// The path of the root certificate **in the agent's pod**, written in the string as `sslrootcert`. Only with
    /// [`SslMode::VerifyFull`].
    pub root_cert: Option<String>,
}

/// The provisioner: `inner` for every kind but [`StoreKind::SharedPostgres`].
pub struct SharedPostgresStore<I, A, S> {
    inner: I,
    shared: Option<Shared<A, S>>,
}

/// What the kind needs: the administrator, the Secrets, and where the agents connect.
struct Shared<A, S> {
    admin: A,
    secrets: S,
    config: SharedPostgresConfig,
}

impl<I, A, S> SharedPostgresStore<I, A, S> {
    /// A store over the administrator `admin` and the Secrets `secrets`.
    pub fn new(inner: I, admin: A, secrets: S, config: SharedPostgresConfig) -> Self {
        Self {
            inner,
            shared: Some(Shared {
                admin,
                secrets,
                config,
            }),
        }
    }

    /// A store of an operator that is not configured for the shared cluster: every kind but the shared one is `inner`'s, and a
    /// service that asks for the shared one is told this operator cannot make it ([`StoreError::Unsupported`]).
    pub fn without_cluster(inner: I) -> Self {
        Self {
            inner,
            shared: None,
        }
    }
}

const PASSWORD_LEN: usize = 40;
const ALPHABET: &[u8; 62] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

/// A random password of letters and digits (about 238 bits), from the operating system's generator, without modulo bias.
fn generate_password() -> Result<Password, StoreError> {
    let mut out = String::with_capacity(PASSWORD_LEN);
    let mut buf = [0u8; 64];
    while out.len() < PASSWORD_LEN {
        getrandom::getrandom(&mut buf).map_err(|e| StoreError::Internal(e.to_string().into()))?;
        for &b in &buf {
            // 248 is the largest multiple of 62 that fits a byte: a larger byte is dropped, so every letter is as likely.
            if b < 248 && out.len() < PASSWORD_LEN {
                out.push(char::from(ALPHABET[usize::from(b) % ALPHABET.len()]));
            }
        }
    }
    Ok(Password::new(out))
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(0)
}

fn admin_error(e: AdminError) -> StoreError {
    match e {
        AdminError::Refused(why) => StoreError::InvalidSpec(why),
        AdminError::Unavailable(why) => StoreError::Unavailable(why.into()),
    }
}

fn secrets_error(e: SecretsError) -> StoreError {
    StoreError::Unavailable(e.0.into())
}

impl<A: Admin, S: Secrets> Shared<A, S> {
    /// The record of our database `name`: `None` when there is no such database, or it is not ours.
    async fn ours(&self, id: &StoreId) -> Result<Option<Record>, StoreError> {
        let comment = self
            .admin
            .database_comment(id.name())
            .await
            .map_err(admin_error)?;
        Ok(comment
            .flatten()
            .as_deref()
            .and_then(Record::parse)
            .filter(|r| r.scope == id.scope()))
    }

    async fn run(&self, statement: Statement) -> Result<(), StoreError> {
        self.admin.execute(statement).await.map_err(admin_error)
    }

    async fn comment(&self, name: &str, record: &Record) -> Result<(), StoreError> {
        self.run(Statement::Comment {
            database: name.to_owned(),
            text: record.render(),
        })
        .await
    }

    /// The role with `password`, and the database, as they are not yet.
    async fn provision(
        &self,
        name: &str,
        password: &Password,
        record: &Record,
        database_exists: bool,
    ) -> Result<(), StoreError> {
        let role = name.to_owned();
        if self.admin.role_exists(name).await.map_err(admin_error)? {
            self.run(Statement::SetPassword {
                role: role.clone(),
                password: password.clone(),
            })
            .await?;
        } else {
            self.run(Statement::CreateRole {
                role: role.clone(),
                password: password.clone(),
            })
            .await?;
        }
        if !database_exists {
            self.make_database(name, record).await?;
        }
        Ok(())
    }

    async fn make_database(&self, name: &str, record: &Record) -> Result<(), StoreError> {
        self.run(Statement::CreateDatabase {
            database: name.to_owned(),
            owner: name.to_owned(),
        })
        .await?;
        self.run(Statement::RevokeConnect {
            database: name.to_owned(),
        })
        .await?;
        self.comment(name, record).await
    }

    async fn ensure_shared(
        &self,
        id: &StoreId,
        spec: &StoreSpec,
        secret: &aap_ports::SecretRef,
    ) -> Result<StoreStatus, StoreError> {
        let name = id.name();
        sql::check_name(name).map_err(|e| StoreError::InvalidSpec(e.to_string()))?;
        let record = Record::live(id.scope(), spec.deletion);

        // The adoption guard: a database of this name that is not ours is never written to.
        let existing = self
            .admin
            .database_comment(name)
            .await
            .map_err(admin_error)?;
        let database_exists = existing.is_some();
        if let Some(comment) = &existing {
            let ours = comment
                .as_deref()
                .and_then(Record::parse)
                .is_some_and(|r| r.scope == id.scope());
            if !ours {
                return Err(StoreError::InvalidSpec(format!(
                    "a database {name} exists on the shared PostgreSQL cluster and is not this store's for the namespace {}; nothing was changed (rename the service, or remove that database)",
                    id.scope()
                )));
            }
        }

        let password = generate_password()?;
        let uri = sql::connection_uri(
            name,
            password.expose(),
            &self.config.host,
            self.config.port,
            name,
            self.config.ssl,
            self.config.root_cert.as_deref(),
        );
        let made = self
            .secrets
            .create(SecretSpec {
                namespace: id.scope().to_owned(),
                name: secret.name.clone(),
                key: secret.key.clone(),
                value: Password::new(uri),
                owner: Owner::from_handle(&spec.owner),
            })
            .await
            .map_err(secrets_error)?;

        match made {
            Created::Made => {
                if let Err(e) = self
                    .provision(name, &password, &record, database_exists)
                    .await
                {
                    // The Secret holds a password the role does not: take it back, so the next pass starts from nothing.
                    if let Err(undo) = self.secrets.delete(id.scope(), &secret.name).await {
                        tracing::warn!(store = %name, error = %undo, "the Secret of a failed store could not be removed");
                    }
                    return Err(e);
                }
            }
            Created::AlreadyThere => {
                // Its password is the role's, and cannot be read back. A role that is gone has no password to match.
                if !self.admin.role_exists(name).await.map_err(admin_error)? {
                    self.secrets
                        .delete(id.scope(), &secret.name)
                        .await
                        .map_err(secrets_error)?;
                    return Err(StoreError::Unavailable(
                        format!("the role {name} is gone from the shared PostgreSQL cluster; its Secret was removed and is made again at the next pass").into(),
                    ));
                }
                if !database_exists {
                    self.make_database(name, &record).await?;
                }
            }
        }

        // The policy may have changed, and a service that comes back claims its database again: the mark is cleared.
        let current = existing.flatten();
        if database_exists && current.as_deref() != Some(record.render().as_str()) {
            self.comment(name, &record).await?;
        }
        Ok(StoreStatus {
            state: StoreState::DatabaseReady,
            connection: secret.clone(),
        })
    }

    async fn drop_all(&self, id: &StoreId) -> Result<(), StoreError> {
        self.run(Statement::DropDatabase {
            database: id.name().to_owned(),
        })
        .await?;
        self.run(Statement::DropRole {
            role: id.name().to_owned(),
        })
        .await
    }

    async fn release_shared(
        &self,
        id: &StoreId,
        present: DeletionPolicy,
    ) -> Result<ReleaseOutcome, StoreError> {
        let Some(record) = self.ours(id).await? else {
            return Ok(ReleaseOutcome::default());
        };
        // The database goes only if the policy of the record (the last `ensure`) and the one the service has now both say `Delete`, and
        // never when the record carries the retention mark: the mark means no `ensure` of a later agent has taken the database over
        // (an `ensure` rewrites the record without it).
        let policy = match (record.policy, present, record.retained_at) {
            (DeletionPolicy::Delete, DeletionPolicy::Delete, None) => DeletionPolicy::Delete,
            _ => DeletionPolicy::Retain,
        };
        match policy {
            DeletionPolicy::Delete => {
                self.drop_all(id).await?;
                // The garbage collector takes the Secret with the service; this is for a release with the service still there.
                let secret = aap_ports::shared_postgres_connection(id.name());
                if let Err(e) = self.secrets.delete(id.scope(), &secret.name).await {
                    tracing::warn!(store = %id.name(), error = %e, "the Secret of a dropped store could not be removed");
                }
                Ok(ReleaseOutcome {
                    existed: true,
                    retained: false,
                })
            }
            DeletionPolicy::Retain => {
                // Stamped once: a release that finds the mark leaves it, or every pass over a retained store would
                // restart its retention period and it would never fall due.
                if record.retained_at.is_none() {
                    self.comment(id.name(), &record.retained(unix_now()))
                        .await?;
                }
                Ok(ReleaseOutcome {
                    existed: true,
                    retained: true,
                })
            }
        }
    }
}

impl<I: StoreProvisioner, A: Admin, S: Secrets> StoreProvisioner for SharedPostgresStore<I, A, S> {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities {
            shared_postgres: self.shared.is_some(),
            ..self.inner.capabilities()
        }
    }

    async fn ensure(&self, id: &StoreId, spec: &StoreSpec) -> Result<StoreStatus, StoreError> {
        match &spec.kind {
            StoreKind::SharedPostgres(shared) => {
                spec.check()?;
                let Some(cluster) = &self.shared else {
                    return Err(StoreError::Unsupported(
                        "a database on the shared PostgreSQL cluster (this operator has no `sharedPostgres` configuration)",
                    ));
                };
                cluster.ensure_shared(id, spec, &shared.secret).await
            }
            _ => self.inner.ensure(id, spec).await,
        }
    }

    async fn release(
        &self,
        id: &StoreId,
        present: DeletionPolicy,
    ) -> Result<ReleaseOutcome, StoreError> {
        // The wrapped provisioner first: it answers from the objects of the API server, and a service that was never on the
        // shared cluster does not make this one connect.
        let outcome = self.inner.release(id, present).await?;
        match &self.shared {
            Some(cluster) if !outcome.existed => cluster.release_shared(id, present).await,
            _ => Ok(outcome),
        }
    }

    async fn retained(&self, scope: &str) -> Result<Vec<RetainedStore>, StoreError> {
        let mut kept = self.inner.retained(scope).await?;
        if let Some(cluster) = &self.shared {
            kept.extend(cluster.retained_shared(scope).await?);
        }
        Ok(kept)
    }

    async fn purge(&self, id: &StoreId) -> Result<ReleaseOutcome, StoreError> {
        let outcome = self.inner.purge(id).await?;
        match &self.shared {
            Some(cluster) if !outcome.existed => cluster.purge_shared(id).await,
            _ => Ok(outcome),
        }
    }

    async fn clean_up(&self, scope: &str, now: i64) -> Result<Vec<String>, StoreError> {
        self.inner.clean_up(scope, now).await
    }
}

impl<A: Admin, S: Secrets> Shared<A, S> {
    async fn retained_shared(&self, scope: &str) -> Result<Vec<RetainedStore>, StoreError> {
        let databases = self
            .admin
            .commented_databases()
            .await
            .map_err(admin_error)?;
        Ok(databases
            .into_iter()
            .filter_map(|(name, comment)| {
                let record = Record::parse(&comment).filter(|r| r.scope == scope)?;
                Some(RetainedStore {
                    id: StoreId::new(scope, name),
                    retained_at: record.retained_at?,
                })
            })
            .collect())
    }

    async fn purge_shared(&self, id: &StoreId) -> Result<ReleaseOutcome, StoreError> {
        match self.ours(id).await? {
            Some(record) if record.retained_at.is_some() => {
                self.drop_all(id).await?;
                Ok(ReleaseOutcome {
                    existed: true,
                    retained: false,
                })
            }
            _ => Ok(ReleaseOutcome::default()),
        }
    }
}

#[cfg(feature = "testkit")]
impl<I, A, S> aap_ports::testkit::StoreUnderTest for SharedPostgresStore<I, A, S>
where
    I: StoreProvisioner + aap_ports::testkit::StoreUnderTest,
    A: Admin + 'static,
    S: Secrets + 'static,
{
    async fn materialised(&self, id: &StoreId) -> Vec<String> {
        // The Secret's value is a connection string; the role and the database are named for the service. Nothing else is
        // written in plain text.
        let mut v = self.inner.materialised(id).await;
        v.push(id.name().to_owned());
        v
    }
}
