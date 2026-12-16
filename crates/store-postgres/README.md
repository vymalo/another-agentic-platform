# aap-store-postgres

`StoreProvisioner` for **a database and a role of an agent's own on one shared PostgreSQL cluster** (AD-024, amended). It is the store
of a service with `spec.store.postgres.shared`. For a service `<name>` in the namespace `<ns>`, the operator makes:

1. the Secret `<name>-db` in `<ns>` (key `uri`), owned by the `AgentService`, that holds the connection string;
2. the role `<name>` (`LOGIN`, a random 40-character password);
3. the database `<name>`, owned by that role, with `CONNECT` revoked from `PUBLIC`, and a comment that records whose it is.

```rust
let store = SharedPostgresStore::new(inner, PgAdmin::new(target), KubeSecrets::new(client), config);
let status = store.ensure(&id, &spec).await?;   // StoreStatus { state: DatabaseReady, connection: <name>-db / uri }
```

The store wraps the provisioner it is given (`CnpgStore`, or `SecretStore`): every other kind is that one's. Without a cluster
(`SharedPostgresStore::without_cluster`) it serves nothing new, and a service that asks is told this operator cannot make it.

## How it stays true to "no right on Secrets"

The operator has `create` and `delete` on Secrets, and **no `get`, `list` or `watch`**. It cannot read a password back, so:

| `create` of the Secret answers | Then |
|---|---|
| made | the role gets this password: `CREATE ROLE`, or `ALTER ROLE ... PASSWORD` if it exists. The database is made if it is not there. A failure in these steps deletes the Secret, so the retry starts from nothing |
| already there | its password is the role's, and nothing is changed. If the role is gone, the Secret is deleted and the pass fails (Transient): the next one makes everything |

So a second `ensure` sends no statement. A Secret lost with its service (`Retain`) is made again with a **new** password, which
replaces the role's.

The garbage collector deletes the Secret with its `AgentService`. The owner reference has `controller: true` and no
`blockOwnerDeletion`, because that would need a right on the owner's finalizers.

The store does **not** detect a Secret of that name that it did not make, because the operator cannot read it. Keep the name
`<name>-db` for this store only.

## The comment is the memory

`aap-store v1 scope=<namespace> policy=retain|delete [retained=<unix seconds>]`, as the comment of the database. A database without it
is never written to (`InvalidSpec`). Neither is one with another scope. Two namespaces with a service of the same name do not share a database.

| Call | Does |
|---|---|
| `release` under `Delete` | `DROP DATABASE ... WITH (FORCE)`, `DROP ROLE`, and the Secret deleted at once |
| `release` under `Retain` | keeps both, and writes `retained=<now>` once (a second release leaves the mark) |
| `retained(scope)` | the databases of that scope that carry the mark |
| `purge(id)` | drops a database that carries the mark; never one a service runs on |
| `ensure` of a retained database | the mark is cleared with the next comment |

The store refuses a name before it sends anything, unless the name is a Kubernetes name of at most 63 characters. It also refuses `postgres`,
`template0`, `template1` and any name that starts with `pg-`. Identifiers and literals are quoted ([`sql`](src/sql.rs)), because `CREATE ROLE` takes no bind parameter.

**No password or connection string is logged or put in an error**: `Password` has no `Display`, and a statement's `Debug` hides it.

## The administrator

`PgAdmin` reads its connection string from a file of the operator's own pod, at each connection. The chart mounts a Secret key there. A rotated
credential is picked up. It opens one connection for each call.

With a CA file the connection uses TLS (rustls on aws-lc-rs) and checks the server. Without one, there is no TLS.

The role needs `CREATEDB` and `CREATEROLE`. In PostgreSQL 16 or later it must also be able to `SET ROLE` to the roles it makes. The superuser can,
and so can a role with `createrole_self_grant = 'set, inherit'`.

## Tests

Run `cargo test -p aap-store-postgres`. It runs:

- the SQL as text;
- the steps against a fake cluster and fake Secrets (`tests/flow.rs`);
- the conformance suite of `aap-ports` (`tests/conformance.rs`);
- two cases against a real server (`tests/postgres.rs`). An agent logs in to its own database and to no other. A second `ensure` keeps the
  password. `Delete` leaves nothing. `Retain` keeps the data and makes a lost Secret again.

The real-server cases need `AAP_TEST_PG_ADMIN_URI`, a superuser's string such as `postgresql://postgres:...@127.0.0.1:5432/postgres`.
Without it they skip and say so. With `AAP_TEST_REQUIRE_BACKEND=1` (CI job `store-postgres`), a missing variable fails them.
