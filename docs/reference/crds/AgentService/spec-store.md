# AgentService: `spec.store`

Part of the schema of [AgentService](../AgentService.md).

## `spec.store`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.store.postgres</code> | object | yes | — | rule: exactly one of store.postgres.secretRef, store.postgres.cnpg, store.postgres.shared and store.postgres.cnpgRef | A PostgreSQL ledger. |
| <code>spec.store.postgres.cnpg</code> | object | no | — | — | An operator-owned CloudNativePG `Cluster` `<name>-db`. |
| <code>spec.store.postgres.cnpg.instances</code> | integer | no | <code>1</code> | format <code>int32</code>; minimum <code>1</code> | Instances of the cluster. |
| <code>spec.store.postgres.cnpg.postgresql</code> | object | no | — | — | PostgreSQL parameters: only `shared_buffers`, `max_connections` and `work_mem`. |
| <code>spec.store.postgres.cnpg.postgresql.parameters</code> | map of string | yes | — | — | Parameter name to value. The names allowed are `shared_buffers`, `max_connections` and `work_mem` (the operator refuses any other); each value is at most 32 characters. |
| <code>spec.store.postgres.cnpg.resources</code> | object | no | — | — | CPU and memory requests and limits of each instance. Unset: none (the pod is BestEffort). |
| <code>spec.store.postgres.cnpg.resources.claims</code> | array of object | no | — | — | Claims lists the names of resources, defined in spec.resourceClaims, that are used by this container. This is an alpha field and requires enabling the DynamicResourceAllocation feature gate. This field is immutable. It can only be set for containers. |
| <code>spec.store.postgres.cnpg.resources.claims[].name</code> | string | yes | — | — | Name must match the name of one entry in pod.spec.resourceClaims of the Pod where this field is used. It makes that resource available inside a container. |
| <code>spec.store.postgres.cnpg.resources.claims[].request</code> | string | no | — | — | Request is the name chosen for a request in the referenced claim. If empty, everything from the claim is made available, otherwise only the result of this request. |
| <code>spec.store.postgres.cnpg.resources.limits</code> | map of — | no | — | — | Limits describes the maximum amount of compute resources allowed. More info: https://kubernetes.io/docs/concepts/configuration/manage-resources-containers/ |
| <code>spec.store.postgres.cnpg.resources.requests</code> | map of — | no | — | — | Requests describes the minimum amount of compute resources required. If Requests is omitted for a container, it defaults to Limits if that is explicitly specified, otherwise to an implementation-defined value. Requests cannot exceed Limits. More info: https:/… |
| <code>spec.store.postgres.cnpg.storage</code> | object | yes | — | — | Storage of each instance. |
| <code>spec.store.postgres.cnpg.storage.size</code> | — | yes | — | — | Size of the volume, e.g. `5Gi`. |
| <code>spec.store.postgres.cnpg.storage.storageClass</code> | string | no | — | — | Storage class. Unset: the cluster's default. |
| <code>spec.store.postgres.cnpg.walStorage</code> | object | no | — | — | A volume of its own for the write-ahead log. Unset: the log stays on the data volume. |
| <code>spec.store.postgres.cnpg.walStorage.size</code> | — | yes | — | — | Size of the volume, e.g. `5Gi`. |
| <code>spec.store.postgres.cnpg.walStorage.storageClass</code> | string | no | — | — | Storage class. Unset: the cluster's default. |
| <code>spec.store.postgres.cnpgRef</code> | object | no | — | rule: secretRef is required with database, and only then | A CloudNativePG `Cluster` that someone else made in this namespace (AD-024, proposed). With only `cluster`, the operator makes a `Database` named for the service, its role and a Secret `<name>-db` (key `uri`) with a password it generates, and the pod reads th… |
| <code>spec.store.postgres.cnpgRef.cluster</code> | string | yes | — | — | The name of the `Cluster` (`postgresql.cnpg.io/v1`) of this namespace. |
| <code>spec.store.postgres.cnpgRef.database</code> | string | no | — | — | The name of a `Database` (`postgresql.cnpg.io/v1`) of this namespace, made by someone else. It must name `cluster` in its `spec.cluster.name`. The store is ready when its `status.applied` is true. Unset: the operator makes the database. |
| <code>spec.store.postgres.cnpgRef.secretRef</code> | object | no | — | — | The Secret key that holds the connection string of the database. Required with `database`; refused without it. |
| <code>spec.store.postgres.cnpgRef.secretRef.key</code> | string | yes | — | minLength <code>1</code> | Key inside the Secret. |
| <code>spec.store.postgres.cnpgRef.secretRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the Secret. |
| <code>spec.store.postgres.secretRef</code> | object | no | — | — | The Secret key that holds the connection string (`DATABASE_URL`). |
| <code>spec.store.postgres.secretRef.key</code> | string | yes | — | minLength <code>1</code> | Key inside the Secret. |
| <code>spec.store.postgres.secretRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the Secret. |
| <code>spec.store.postgres.shared</code> | object | no | — | — | A database and a role named `<name>` on the shared PostgreSQL cluster the operator is configured with. The operator makes both, and the Secret `<name>-db` (key `uri`) that holds the connection string. The deletion policy decides whether the database and role … |
