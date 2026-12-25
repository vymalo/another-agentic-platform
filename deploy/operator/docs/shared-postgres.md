# The shared PostgreSQL cluster

`sharedPostgres.enabled` lets a service ask for a database of its own on **one** PostgreSQL cluster (`spec.store.postgres.shared: {}`, AD-024
amended). It is off by default, and then no render holds a trace of it. When it is on, the chart adds this and nothing else:

| What | Where |
|---|---|
| One rule on `secrets` with the verbs `create` and `delete` | each watched namespace's `Role`. The operator makes the Secret `<name>-db` (key `uri`) of each such agent, owned by its `AgentService`, and cannot `get`, `list` or `watch` one |
| The administrator's connection string, as a file | `sharedPostgres.adminSecret` mounted at `/var/run/secrets/aap/shared-postgres/uri`, read at each connection |
| A CA bundle, when set | `sharedPostgres.caFile` (a ConfigMap key) mounted at `/etc/aap/shared-postgres/ca/ca.pem`; without it the operator's own connection has no TLS |
| Two egress rules | DNS, and `sharedPostgres.to` on `sharedPostgres.port` |
| The file's `sharedPostgres` section | the host and port agents use, and each agent's `sslmode` and `sslrootcert` |

The administrator needs `CREATEDB` and `CREATEROLE`. In PostgreSQL 16 or later it must also be allowed to make a database owned by a role it made.
The cluster's superuser is, and so is a role with `createrole_self_grant = 'set, inherit'`. `agentSslMode: verify-full` needs a root
certificate the **agent's** pod can read (`agentSslRootCert`, a path in the pod, or `system`); the chart mounts none into agent pods.
A service whose store is `shared` while the section is off is `StoreReady: False`, reason `CNPGNotInstalled`, with the message that this operator
cannot make it.

The values are in [`values.yaml`](../values.yaml) under `sharedPostgres`. The crate is [`aap-store-postgres`](../../../crates/store-postgres/README.md).

## What keeps two agents apart

Each agent logs in with a role of its own, and only that role and the administrator may connect to its database. The job `shared-postgres-e2e`
([`cargo xtask cluster shared-postgres-e2e`](../../../tools/xtask/src/cluster/e2e/shared_postgres.rs)) shows it in kind, with an administrator that is not a superuser.
The server refuses each of two agents the other's database, login and role.

An agent can still see the **names** of the other databases and roles, because PostgreSQL shows `pg_database` and `pg_roles` to every login.
So put nothing private in the name of a service.

## Making it the default store of the Platform API

An agent asks for the shared cluster with `spec.store.postgres.shared: {}`. To make that the store of every agent the Platform API makes, set the
API's default, `api.config.defaults.store`. Say `cnpg: null` beside it: the chart's own default is a CloudNativePG cluster of 5Gi for each agent.

```yaml
sharedPostgres:
  enabled: true
  # ... the administrator, the host and the peers, as above
api:
  config:
    defaults:
      store:
        cnpg: null
        sharedPostgres: {}
```

The chart refuses `store.sharedPostgres` while `sharedPostgres.enabled` is false, because every agent made would have no store (`StoreReady: False`).
