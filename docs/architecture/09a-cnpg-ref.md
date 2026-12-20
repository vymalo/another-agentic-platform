# 09a. Proposed amendment to AD-024: `store.postgres.cnpgRef`

Part of [decisions](09-architecture-decisions.md).

**Status: Proposed.** This is a draft for the owner, under the accepted AD-024. It adds a field to `AgentService`, so it is an API change.

### Context

The owner asked (2026-12-19) that the CRD be able to use CloudNativePG's `Cluster` or `Database` object. The operator makes the database and its Secret, "so that no-one knows the secret".

### Decision

A fourth member, `store.postgres.cnpgRef`, in two forms. Both name a `Cluster` of the service's namespace that someone else made.

- `cnpgRef: {cluster}`: the operator makes three things for the agent `<name>`. First, the Secret `<name>-db`, key `uri`. Its password comes from the operating system's generator and is never logged or put in a status or event. Second, an entry `<name>` in the Cluster's `spec.managed.roles`. Third, the `Database` `<name>-db`, owned by that role. The pod reads the Secret.
- `cnpgRef: {cluster, database, secretRef}`: a `Database` someone else made. The operator only reads it. It is kept because a database made by GitOps has a Secret the operator does not know.

The role goes through `spec.managed.roles`, not SQL. SQL needs an administrator credential for each cluster, which is a Secret the operator may not read. `managed.roles` needs only `get` and `patch` on `clusters`, which the operator has. The list is replaced whole, read first and guarded by `resourceVersion`, because it is not a keyed list (see Source read). Only an entry that carries this operator's mark in its `comment` is changed.

Lifecycle: `Delete` deletes the `Database` (its `databaseReclaimPolicy` is `delete`), sets the role to `ensure: absent` and deletes the Secret. `Retain` keeps all three, marks the `Database` with the time, and `purge` drops them after the retention period. A `Database`, role or Secret that is not marked as this service's is refused and never touched. A missing `Cluster` is `ConfigInvalid`. The names `postgres`, `app` and `pg-*` are refused.

### Amended 2026-12-19: the cleanup of the `ensure: absent` entry (owner decision Q219)

The retention sweep removes the entry later. Each sweep lists the Clusters and removes an entry only when all of this holds:

- The entry carries this operator's mark. Making an entry absent adds `; absent-since=<unix seconds>` to the mark in its `comment`. The service's own namespace must match the Cluster's.
- The Cluster is healthy.
- CloudNativePG lists the role as `reconciled` in `status.managedRolesStatus.byStatus`, and not as `pending-reconciliation` or in `cannotReconcile`.
- At least 10 minutes have passed since `absent-since`. The status has no generation, so an older status could still say `reconciled` for a role that is not yet dropped.

The change is the same merge patch of the whole list, guarded by `resourceVersion`. On a conflict the Cluster is read again, three times at most. An entry without the mark is never changed. The sweep runs this also when the retention period is off, because it deletes no data. It needs `list` on `clusters`, which the retained-Cluster sweep needs too.

### Amended 2026-12-19: the Platform API's default store (owner decision Q219)

`defaults.store` of the Platform API takes a fourth member, `cnpgRef`, with the CRD's rules: `cluster`, and `database` with `secretRef` or neither. A new agent gets the member with `{name}` replaced by its name. A `database` or `secretRef` name without `{name}` is refused, because every agent would share one database. The chart refuses `cnpgRef` without `storeCnpg`, and without `database` also without `storeCnpgDatabases`, because every agent made would have no store. An agent that exists keeps its store: a save never moves it.

### Amended 2026-12-19: rights on Secrets and on databases

AD-024 gave the operator no right on Secrets, and its shared-Postgres amendment added `create` and `delete`. This one reuses that, behind the chart value `storeCnpgDatabases`. When it is on, the Role gains `create` and `delete` on Secrets. It also gains `list`, `create`, `patch` and `delete` on `databases` of `postgresql.cnpg.io`. It is off by default. The operator still has no `get`, `list` or `watch` on Secrets. A cluster-wide guard is the labels: it changes only objects that carry its mark.

### Not chosen

- SQL for the role, as the shared mode does. It needs a credential for each cluster.
- Server-side apply of `managed.roles`. The list has no key, so an apply would replace the roles of others.
- Reading `<cluster>-app` as the agent's database. A `secretRef` to it does the same.

### Consequences

- Bad: the Cluster keeps an `ensure: absent` entry for a deleted agent until the cleanup below removes it. Removing it at once would stop CloudNativePG dropping the role.
- Bad: a Secret deleted by hand is made again with a new password. Whether CloudNativePG picks that up is *unverified*.

### Source read

Read on 2026-12-19 in CloudNativePG `main` (`github.com/cloudnative-pg/cloudnative-pg`). The documentation site was not readable from here.

- `api/v1/database_types.go`: `spec.cluster.name`, `spec.name`, `spec.owner`, `spec.databaseReclaimPolicy`, `status.applied`, `status.observedGeneration`.
- `api/v1/cluster_types.go`: `ManagedConfiguration.Roles` has no `listType`. `RoleConfiguration` has `name`, `ensure`, `comment` and `passwordSecret`, which must be `kubernetes.io/basic-auth`. The healthy phase is `Cluster in healthy state`. `status.managedRolesStatus` has `byStatus` and `cannotReconcile`.
- `internal/management/controller/roles/roles.go`, `evaluateNextRoleActions`: a role in the database and in the spec as `absent` is `pending-reconciliation`. A role in the spec as `absent` and not in the database is `reconciled`.
- `internal/management/controller/roles/runnable.go`: `passwordStatus` is never cleaned of a dropped role, so the cleanup does not read it.
