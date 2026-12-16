//! The administrator's side: the statements the store sends to the shared cluster, and the one implementation that sends them
//! with `tokio-postgres`.
//!
//! The administrator's connection string is read from a file of the operator's own pod (a Secret the chart mounts), at each
//! connection, so a rotated credential is picked up and the operator never needs a right to read a Secret.

use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;

use crate::sql;

/// Why a call to the cluster failed. The text never holds a password or a connection string.
#[derive(Debug, thiserror::Error)]
pub enum AdminError {
    /// A name or a text that cannot be written as SQL safely.
    #[error("{0}")]
    Refused(String),
    /// The cluster could not be reached, or refused the statement.
    #[error("{0}")]
    Unavailable(String),
}

impl From<sql::SqlError> for AdminError {
    fn from(e: sql::SqlError) -> Self {
        let sql::SqlError::Refused(why) = e;
        Self::Refused(why)
    }
}

/// A password, which no `Debug` or `Display` prints.
#[derive(Clone, PartialEq, Eq)]
pub struct Password(String);

impl Password {
    /// Wrap a password.
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// The text. Only for the statement and the Secret.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(..)")
    }
}

/// One statement the store sends. The ones with a password do not print it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Statement {
    /// `CREATE ROLE <role> LOGIN PASSWORD <password>`.
    CreateRole {
        /// The role.
        role: String,
        /// Its password.
        password: Password,
    },
    /// `ALTER ROLE <role> WITH LOGIN PASSWORD <password>`.
    SetPassword {
        /// The role.
        role: String,
        /// Its new password.
        password: Password,
    },
    /// `CREATE DATABASE <database> OWNER <owner>`.
    CreateDatabase {
        /// The database.
        database: String,
        /// Its owner.
        owner: String,
    },
    /// `REVOKE CONNECT ON DATABASE <database> FROM PUBLIC`.
    RevokeConnect {
        /// The database.
        database: String,
    },
    /// `COMMENT ON DATABASE <database> IS <text>`.
    Comment {
        /// The database.
        database: String,
        /// The comment.
        text: String,
    },
    /// `DROP DATABASE IF EXISTS <database> WITH (FORCE)`.
    DropDatabase {
        /// The database.
        database: String,
    },
    /// `DROP ROLE IF EXISTS <role>`.
    DropRole {
        /// The role.
        role: String,
    },
}

impl Statement {
    /// The SQL text.
    pub fn sql(&self) -> Result<String, sql::SqlError> {
        match self {
            Self::CreateRole { role, password } => sql::create_role(role, password.expose()),
            Self::SetPassword { role, password } => {
                sql::alter_role_password(role, password.expose())
            }
            Self::CreateDatabase { database, owner } => sql::create_database(database, owner),
            Self::RevokeConnect { database } => sql::revoke_connect(database),
            Self::Comment { database, text } => sql::comment_on_database(database, text),
            Self::DropDatabase { database } => sql::drop_database(database),
            Self::DropRole { role } => sql::drop_role(role),
        }
    }
}

/// What the store asks of the shared cluster.
pub trait Admin: Send + Sync {
    /// Whether the role exists.
    fn role_exists(&self, role: &str) -> impl Future<Output = Result<bool, AdminError>> + Send;

    /// The comment of the database: `None` when there is no such database, `Some(None)` when it has no comment.
    fn database_comment(
        &self,
        database: &str,
    ) -> impl Future<Output = Result<Option<Option<String>>, AdminError>> + Send;

    /// Every database that has a comment: its name and the comment.
    fn commented_databases(
        &self,
    ) -> impl Future<Output = Result<Vec<(String, String)>, AdminError>> + Send;

    /// Send one statement, alone: `CREATE DATABASE` and `DROP DATABASE` cannot run in a transaction.
    fn execute(&self, statement: Statement) -> impl Future<Output = Result<(), AdminError>> + Send;
}

/// Where the administrator's connection string is, and how to reach the cluster over TLS.
#[derive(Clone, Debug)]
pub struct AdminTarget {
    /// The file that holds the connection string (`postgresql://user:password@host:port/postgres`).
    pub uri_file: PathBuf,
    /// The file of root certificates to trust. `Some`: the connection uses TLS and checks the server. `None`: no TLS.
    pub ca_file: Option<PathBuf>,
}

/// The administrator, over `tokio-postgres`: one short connection for each call (the store makes a handful of calls for an
/// agent, once).
#[derive(Clone, Debug)]
pub struct PgAdmin {
    target: Arc<AdminTarget>,
}

impl PgAdmin {
    /// An administrator that reads `target` at each call.
    pub fn new(target: AdminTarget) -> Self {
        Self {
            target: Arc::new(target),
        }
    }

    async fn connect(&self) -> Result<tokio_postgres::Client, AdminError> {
        let unavailable = |why: &str| AdminError::Unavailable(why.to_owned());
        let text = tokio::fs::read_to_string(&self.target.uri_file)
            .await
            .map_err(|_| unavailable("the administrator's connection file cannot be read"))?;
        let config = tokio_postgres::Config::from_str(text.trim())
            .map_err(|_| unavailable("the administrator's connection string is not valid"))?;
        let client = match &self.target.ca_file {
            None => {
                let (client, connection) = config
                    .connect(tokio_postgres::NoTls)
                    .await
                    .map_err(describe)?;
                spawn_connection(connection);
                client
            }
            Some(ca) => {
                let tls = crate::tls::connector(ca).map_err(AdminError::Unavailable)?;
                let (client, connection) = config.connect(tls).await.map_err(describe)?;
                spawn_connection(connection);
                client
            }
        };
        Ok(client)
    }
}

fn spawn_connection<C>(connection: C)
where
    C: Future<Output = Result<(), tokio_postgres::Error>> + Send + 'static,
{
    tokio::spawn(async move {
        if let Err(e) = connection.await {
            tracing::debug!(error = %describe(e), "the connection to the shared PostgreSQL cluster ended");
        }
    });
}

/// The error of the driver as text without the connection string: the server's message and SQLSTATE, or the kind of failure.
fn describe(error: tokio_postgres::Error) -> AdminError {
    let text = match error.as_db_error() {
        Some(db) => format!(
            "the shared PostgreSQL cluster answered {}: {}",
            db.code().code(),
            db.message()
        ),
        None => format!(
            "the shared PostgreSQL cluster cannot be reached ({})",
            error
                .source()
                .map_or_else(|| "no detail".to_owned(), ToString::to_string)
        ),
    };
    AdminError::Unavailable(text)
}

use std::error::Error as _;

impl Admin for PgAdmin {
    async fn role_exists(&self, role: &str) -> Result<bool, AdminError> {
        let client = self.connect().await?;
        let rows = client
            .query("SELECT 1 FROM pg_roles WHERE rolname = $1", &[&role])
            .await
            .map_err(describe)?;
        Ok(!rows.is_empty())
    }

    async fn database_comment(&self, database: &str) -> Result<Option<Option<String>>, AdminError> {
        let client = self.connect().await?;
        let rows = client
            .query(
                "SELECT shobj_description(oid, 'pg_database') FROM pg_database WHERE datname = $1",
                &[&database],
            )
            .await
            .map_err(describe)?;
        Ok(rows.first().map(|row| row.get::<_, Option<String>>(0)))
    }

    async fn commented_databases(&self) -> Result<Vec<(String, String)>, AdminError> {
        let client = self.connect().await?;
        let rows = client
            .query(
                "SELECT datname::text, shobj_description(oid, 'pg_database') FROM pg_database",
                &[],
            )
            .await
            .map_err(describe)?;
        Ok(rows
            .iter()
            .filter_map(|row| Some((row.get::<_, String>(0), row.get::<_, Option<String>>(1)?)))
            .collect())
    }

    async fn execute(&self, statement: Statement) -> Result<(), AdminError> {
        let text = statement.sql()?;
        let client = self.connect().await?;
        client.simple_query(&text).await.map_err(describe)?;
        Ok(())
    }
}
