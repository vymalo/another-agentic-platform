# Use a CloudNativePG database you made

An agent can use a CloudNativePG `Cluster`, or one `Database`, that you made in its namespace. The operator only reads them. It never writes, adopts or deletes them. This is a proposal under AD-024 (see [decisions](../../architecture/09-architecture-decisions.md)).

## A cluster's application database

```yaml
spec:
  store:
    postgres:
      cnpgRef:
        cluster: pg
```

The pod reads `DATABASE_URL` from the Secret `pg-app`, key `uri`. CloudNativePG makes that Secret.

## A `Database` object

```yaml
spec:
  store:
    postgres:
      cnpgRef:
        cluster: pg
        database: orders
        secretRef: {name: orders-owner, key: uri}
```

CloudNativePG makes no Secret for the owner role of a `Database`. You supply `secretRef`. It is required with `database`, and refused without it.

## When it is not ready

| Case | Result |
|---|---|
| The `Cluster` or `Database` is missing, or the `Database` is of another cluster | `ConfigInvalid`, naming the object. Nothing is written |
| The cluster is not healthy, or the `Database` is not applied | `StoreReady: False`, reason `ClusterNotReady` |
| CloudNativePG is not installed | `StoreReady: False`, reason `CNPGNotInstalled` |

The operator has no right on Secrets, so it cannot check that the Secret exists. The kubelet reports a missing one in the pod's status.
The chart adds one rule: `get` on `databases` of `postgresql.cnpg.io`, with `storeCnpg` on.
