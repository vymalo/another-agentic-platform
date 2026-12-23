# Use a CloudNativePG cluster for an agent's database

An agent can use a CloudNativePG `Cluster` that you made in its namespace. AD-092 decides it (see [the amendment to AD-024](../../architecture/09a-cnpg-ref.md)).

## Let the operator make the database

```yaml
spec:
  store:
    postgres:
      cnpgRef:
        cluster: pg
```

For an agent named `orders` the operator makes:

- the Secret `orders-db` with a password it generates. Nobody types or sees it;
- a role `orders` in the Cluster's `spec.managed.roles`;
- the `Database` object `orders-db`, owned by that role.

The pod reads `DATABASE_URL` from the Secret `orders-db`, key `uri`. The deletion policy decides what a delete does to the data: `Delete` drops the database, the role and the Secret. `Retain` keeps them for the retention period.

**How kept data is taken over or removed.** The policy the agent has when it is deleted goes to the store. Data is dropped only if that policy and the one the store remembers both say `Delete`. Kept data is marked, and a delete never drops marked data. A later agent of the same name takes it over. Until then only `purge`, after the retention period, removes it.

Turn it on with `storeCnpgDatabases: true` in the chart. That adds `create`, `patch`, `list` and `delete` on `databases`, and `create` and `delete` on Secrets. The operator still cannot read a Secret.

## Use a `Database` someone else made

```yaml
      cnpgRef:
        cluster: pg
        database: orders
        secretRef: {name: orders-owner, key: uri}
```

The operator only reads the `Database`. CloudNativePG makes no Secret for its owner role, so `secretRef` is required here and refused without `database`.

## Set it as the default

The Platform API can give every new agent a `cnpgRef`. Say it in `api.config.defaults.store`, and null `cnpg` beside it:

```yaml
api:
  config:
    defaults:
      store:
        cnpg: null
        cnpgRef: {cluster: pg}
```

This needs `storeCnpgDatabases: true`, so the operator can make each agent's database. To use a `Database` per agent that you made, add both names, each with `{name}`:

```yaml
        cnpgRef:
          cluster: pg
          database: "{name}"
          secretRef: {name: "{name}-owner", key: uri}
```

The chart and the API refuse a `database` or `secretRef` without the other, and a name without `{name}`, which would share one database.

## When it is not ready

| Case | Result |
|---|---|
| The `Cluster` or `Database` is missing | `ConfigInvalid`, naming it. Nothing is written |
| A role, `Database` or name is not the operator's | `ConfigInvalid`. Nothing is changed |
| The cluster is not healthy, or the `Database` is not applied | `StoreReady: False`, reason `ClusterNotReady` |
| CloudNativePG is not installed | `StoreReady: False`, reason `CNPGNotInstalled` |

A deleted agent leaves its role entry in the Cluster as `ensure: absent`, so CloudNativePG drops the role. The retention sweep removes the entry once the role is gone and 10 minutes have passed. It touches only entries with the operator's mark. The service names `postgres`, `app` and `pg-*` are refused.
