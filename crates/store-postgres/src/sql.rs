//! The SQL the store sends, as pure functions of its inputs: how an identifier and a literal are quoted, which names are
//! refused, the statements, and the connection string.
//!
//! `CREATE ROLE`, `ALTER ROLE` and `COMMENT` are utility statements: PostgreSQL does not take bind parameters for them, so
//! the password and the comment are written as quoted literals. Nothing here is built from a person's text without
//! [`quote_ident`] or [`quote_literal`], and a name is refused before it gets there ([`check_name`]).

use std::fmt::Write as _;

/// The longest identifier PostgreSQL keeps (`NAMEDATALEN - 1`). A longer one is cut silently, so two long names could become
/// one database: they are refused instead.
pub const MAX_IDENTIFIER_BYTES: usize = 63;

/// Why a text cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SqlError {
    /// An identifier or a literal that cannot be written safely.
    #[error("{0}")]
    Refused(String),
}

fn refused<T>(why: impl Into<String>) -> Result<T, SqlError> {
    Err(SqlError::Refused(why.into()))
}

/// An identifier, double-quoted, `"` doubled. Refuses an empty one, one with a NUL, and one over
/// [`MAX_IDENTIFIER_BYTES`].
pub fn quote_ident(name: &str) -> Result<String, SqlError> {
    if name.is_empty() {
        return refused("an identifier is empty");
    }
    if name.contains('\0') {
        return refused("an identifier holds a NUL character");
    }
    if name.len() > MAX_IDENTIFIER_BYTES {
        return refused(format!(
            "an identifier is over {MAX_IDENTIFIER_BYTES} bytes, and PostgreSQL would cut it"
        ));
    }
    Ok(format!("\"{}\"", name.replace('"', "\"\"")))
}

/// A string literal, `'` doubled; when it holds a backslash, the escape form ` E'...'` with the backslash doubled, as libpq's
/// `PQescapeLiteral` does, so the result does not depend on `standard_conforming_strings`. Refuses a NUL.
pub fn quote_literal(text: &str) -> Result<String, SqlError> {
    if text.contains('\0') {
        return refused("a literal holds a NUL character");
    }
    let quoted = text.replace('\'', "''");
    if text.contains('\\') {
        Ok(format!(" E'{}'", quoted.replace('\\', "\\\\")))
    } else {
        Ok(format!("'{quoted}'"))
    }
}

/// Whether `name` may name the database and the role of an agent: a Kubernetes name (lower-case letters, digits and `-`, not
/// starting or ending with `-`), at most [`MAX_IDENTIFIER_BYTES`], and not one PostgreSQL keeps for itself (`postgres`,
/// `template0`, `template1`, and anything starting with `pg_`).
pub fn check_name(name: &str) -> Result<(), SqlError> {
    let bytes = name.as_bytes();
    let edge = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    let ok = !bytes.is_empty()
        && bytes.len() <= MAX_IDENTIFIER_BYTES
        && edge(bytes[0])
        && edge(bytes[bytes.len() - 1])
        && bytes.iter().all(|&b| edge(b) || b == b'-');
    if !ok {
        return refused(format!(
            "{name:?} cannot name a database: it must be a Kubernetes name of at most {MAX_IDENTIFIER_BYTES} characters"
        ));
    }
    if matches!(name, "postgres" | "template0" | "template1") || name.starts_with("pg-") {
        return refused(format!("{name:?} is a name PostgreSQL keeps for itself"));
    }
    Ok(())
}

/// `CREATE ROLE "<role>" LOGIN PASSWORD '<password>'`.
pub fn create_role(role: &str, password: &str) -> Result<String, SqlError> {
    Ok(format!(
        "CREATE ROLE {} LOGIN PASSWORD {}",
        quote_ident(role)?,
        quote_literal(password)?
    ))
}

/// `ALTER ROLE "<role>" WITH LOGIN PASSWORD '<password>'`.
pub fn alter_role_password(role: &str, password: &str) -> Result<String, SqlError> {
    Ok(format!(
        "ALTER ROLE {} WITH LOGIN PASSWORD {}",
        quote_ident(role)?,
        quote_literal(password)?
    ))
}

/// `CREATE DATABASE "<db>" OWNER "<owner>"`.
pub fn create_database(db: &str, owner: &str) -> Result<String, SqlError> {
    Ok(format!(
        "CREATE DATABASE {} OWNER {}",
        quote_ident(db)?,
        quote_ident(owner)?
    ))
}

/// `REVOKE CONNECT ON DATABASE "<db>" FROM PUBLIC`.
pub fn revoke_connect(db: &str) -> Result<String, SqlError> {
    Ok(format!(
        "REVOKE CONNECT ON DATABASE {} FROM PUBLIC",
        quote_ident(db)?
    ))
}

/// `COMMENT ON DATABASE "<db>" IS '<text>'`.
pub fn comment_on_database(db: &str, text: &str) -> Result<String, SqlError> {
    Ok(format!(
        "COMMENT ON DATABASE {} IS {}",
        quote_ident(db)?,
        quote_literal(text)?
    ))
}

/// `DROP DATABASE IF EXISTS "<db>" WITH (FORCE)`: the open sessions of the agent are ended, as the agent is gone.
pub fn drop_database(db: &str) -> Result<String, SqlError> {
    Ok(format!(
        "DROP DATABASE IF EXISTS {} WITH (FORCE)",
        quote_ident(db)?
    ))
}

/// `DROP ROLE IF EXISTS "<role>"`.
pub fn drop_role(role: &str) -> Result<String, SqlError> {
    Ok(format!("DROP ROLE IF EXISTS {}", quote_ident(role)?))
}

/// How an agent's client talks to the cluster, as the `sslmode` of its connection string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SslMode {
    /// No TLS.
    Disable,
    /// TLS, and the server's certificate is checked against the root file and the host name.
    VerifyFull,
}

impl SslMode {
    /// The libpq spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disable => "disable",
            Self::VerifyFull => "verify-full",
        }
    }
}

/// Percent-encode a userinfo, path or query part of a URI: everything but the unreserved characters.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// `postgresql://<role>:<password>@<host>:<port>/<db>?sslmode=<mode>[&sslrootcert=<path>]`. The host is written as given: a name
/// or an address (an IPv6 address in brackets).
pub fn connection_uri(
    role: &str,
    password: &str,
    host: &str,
    port: u16,
    db: &str,
    ssl: SslMode,
    root_cert: Option<&str>,
) -> String {
    let mut uri = format!(
        "postgresql://{}:{}@{host}:{port}/{}?sslmode={}",
        encode(role),
        encode(password),
        encode(db),
        ssl.as_str()
    );
    if let Some(path) = root_cert.filter(|_| ssl == SslMode::VerifyFull) {
        let _ = write!(uri, "&sslrootcert={}", encode(path));
    }
    uri
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_identifier_is_quoted_and_its_quotes_doubled() {
        assert_eq!(quote_ident("coder-me").unwrap(), r#""coder-me""#);
        assert_eq!(quote_ident(r#"a"b"#).unwrap(), r#""a""b""#);
        // An attempt to close the quote and add a statement stays inside the identifier.
        assert_eq!(
            quote_ident(r#"x"; DROP DATABASE postgres; --"#).unwrap(),
            r#""x""; DROP DATABASE postgres; --""#
        );
    }

    #[test]
    fn an_identifier_that_cannot_be_written_is_refused() {
        assert!(quote_ident("").is_err());
        assert!(quote_ident("a\0b").is_err());
        assert!(quote_ident(&"a".repeat(MAX_IDENTIFIER_BYTES)).is_ok());
        assert!(quote_ident(&"a".repeat(MAX_IDENTIFIER_BYTES + 1)).is_err());
    }

    #[test]
    fn a_literal_has_its_quotes_doubled() {
        assert_eq!(quote_literal("abc").unwrap(), "'abc'");
        assert_eq!(quote_literal("it's").unwrap(), "'it''s'");
        assert_eq!(
            quote_literal("'; DROP ROLE x; --").unwrap(),
            "'''; DROP ROLE x; --'"
        );
    }

    #[test]
    fn a_literal_with_a_backslash_uses_the_escape_form() {
        assert_eq!(quote_literal(r"a\b").unwrap(), r" E'a\\b'");
        assert_eq!(quote_literal(r"\'").unwrap(), r" E'\\'''");
        assert!(quote_literal("a\0b").is_err());
    }

    #[test]
    fn only_a_kubernetes_name_that_is_not_reserved_names_a_database() {
        for ok in ["coder-me", "a", "chat-1", "0abc"] {
            assert!(check_name(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "-a",
            "a-",
            "A",
            "a_b",
            "a.b",
            "a b",
            "a\"b",
            "postgres",
            "template0",
            "template1",
            "pg-catalog",
        ] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
        assert!(check_name(&"a".repeat(64)).is_err());
        assert!(check_name(&"a".repeat(63)).is_ok());
    }

    #[test]
    fn the_statements_are_the_ones_the_design_names() {
        assert_eq!(
            create_role("coder-me", "pw").unwrap(),
            r#"CREATE ROLE "coder-me" LOGIN PASSWORD 'pw'"#
        );
        assert_eq!(
            alter_role_password("coder-me", "pw").unwrap(),
            r#"ALTER ROLE "coder-me" WITH LOGIN PASSWORD 'pw'"#
        );
        assert_eq!(
            create_database("coder-me", "coder-me").unwrap(),
            r#"CREATE DATABASE "coder-me" OWNER "coder-me""#
        );
        assert_eq!(
            revoke_connect("coder-me").unwrap(),
            r#"REVOKE CONNECT ON DATABASE "coder-me" FROM PUBLIC"#
        );
        assert_eq!(
            comment_on_database("coder-me", "x").unwrap(),
            r#"COMMENT ON DATABASE "coder-me" IS 'x'"#
        );
        assert_eq!(
            drop_database("coder-me").unwrap(),
            r#"DROP DATABASE IF EXISTS "coder-me" WITH (FORCE)"#
        );
        assert_eq!(
            drop_role("coder-me").unwrap(),
            r#"DROP ROLE IF EXISTS "coder-me""#
        );
    }

    #[test]
    fn a_statement_with_a_bad_name_is_refused_and_never_built() {
        assert!(create_role("", "pw").is_err());
        assert!(create_database("a", &"b".repeat(64)).is_err());
        assert!(create_role("a", "p\0w").is_err());
    }

    #[test]
    fn the_connection_string_encodes_each_part() {
        assert_eq!(
            connection_uri(
                "coder-me",
                "Ab1",
                "pg.db.svc",
                5432,
                "coder-me",
                SslMode::Disable,
                None
            ),
            "postgresql://coder-me:Ab1@pg.db.svc:5432/coder-me?sslmode=disable"
        );
        // A character that would end the part is encoded.
        assert_eq!(
            connection_uri(
                "a",
                "p@ss/w:rd?#",
                "h",
                1,
                "d",
                SslMode::VerifyFull,
                Some("/etc/ca/ca.crt")
            ),
            "postgresql://a:p%40ss%2Fw%3Ard%3F%23@h:1/d?sslmode=verify-full&sslrootcert=%2Fetc%2Fca%2Fca.crt"
        );
        // The root file means nothing without TLS.
        assert!(
            !connection_uri("a", "p", "h", 1, "d", SslMode::Disable, Some("/x"))
                .contains("sslrootcert")
        );
    }
}
