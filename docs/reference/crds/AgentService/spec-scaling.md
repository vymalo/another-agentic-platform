# AgentService: `spec.scaling`, `spec.store`

Part of the schema of [AgentService](../AgentService.md).

## `spec.scaling`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.scaling.activityProbe</code> | object | no | — | — | How the operator asks the agent whether it holds work (AD-075, the contract `activity/v1`), for an agent whose probe is not derived: an adam-rs agent's probe is the activity listener the operator renders. Off unless set, and it changes nothing without `idleTi… |
| <code>spec.scaling.activityProbe.httpGet</code> | object | yes | — | — | Where the agent serves the contract: its port and path. |
| <code>spec.scaling.activityProbe.httpGet.path</code> | string | yes | — | rule: scaling.activityProbe.httpGet.path is an absolute path: it starts with `/` | The path: absolute, it starts with `/`. |
| <code>spec.scaling.activityProbe.httpGet.port</code> | integer | yes | — | format <code>int32</code>; minimum <code>1</code>; maximum <code>65535</code> | The port the agent serves the contract on: 1 to 65535. |
| <code>spec.scaling.activityProbe.periodSeconds</code> | integer | no | <code>30</code> | format <code>int32</code>; minimum <code>1</code>; maximum <code>3600</code> | How often the agent is asked, in seconds: 1 to 3600. Default 30. |
| <code>spec.scaling.activityProbe.timeoutSeconds</code> | integer | no | <code>2</code> | format <code>int32</code>; minimum <code>1</code>; maximum <code>60</code> | How long one question may take, in seconds: 1 to 60. Default 2. |
| <code>spec.scaling.activityProbe.tokenSecretRef</code> | object | no | — | — | The Secret and key the **agent's pod** reads its copy of the bearer from, by reference only. The operator sends the bearer it holds in its own configuration and never reads this Secret (AD-024). |
| <code>spec.scaling.activityProbe.tokenSecretRef.key</code> | string | yes | — | minLength <code>1</code> | Key inside the Secret. |
| <code>spec.scaling.activityProbe.tokenSecretRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the Secret. |
| <code>spec.scaling.front</code> | object | no | — | — | The front of a `split` topology. |
| <code>spec.scaling.front.replicas</code> | integer | no | <code>1</code> | format <code>int32</code>; minimum <code>1</code> | Replicas of `<name>-front`. A PodDisruptionBudget is made when there is more than one. |
| <code>spec.scaling.idleTimeout</code> | string | no | — | rule: scaling.idleTimeout is a duration from 1m to 24h, such as 15m | How long the agent must report no work before it sleeps (scaled to zero). A duration such as `15m`, from `1m` to `24h`. Absent: the agent never sleeps (AD-058). |
| <code>spec.scaling.topology</code> | string | no | <code>"combined"</code> | one of <code>"combined"</code>, <code>"split"</code> | `combined`: one workload runs every role. `split`: a control plane (`<name>-front`) and workers. |
| <code>spec.scaling.wakeAhead</code> | string | no | — | rule: scaling.wakeAhead is a duration from 10s to 1h, such as 2m | How long before a scheduled firing a sleeping agent is woken. A duration from `10s` to `1h`. Only with `idleTimeout`; absent: 2m. |
| <code>spec.scaling.wakeTimeout</code> | string | no | — | rule: scaling.wakeTimeout is a duration from 5s to 5m, such as 60s | How long a request waits for a sleeping agent to wake before the caller is told to retry. A duration from `5s` to `5m`. Only with `idleTimeout`; absent: 60s. |
| <code>spec.scaling.workers</code> | integer | no | <code>1</code> | format <code>int32</code>; minimum <code>1</code> | Replicas of the workload `<name>` (the adam workers as pods). |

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
| <code>spec.store.postgres.cnpgRef</code> | object | no | — | rule: secretRef is required with database, and only then | A CloudNativePG `Cluster` that someone else made in this namespace (AD-092). With only `cluster`, the operator makes a `Database` named for the service, its role and a Secret `<name>-db` (key `uri`) with a password it generates, and the pod reads that Secret.… |
| <code>spec.store.postgres.cnpgRef.cluster</code> | string | yes | — | — | The name of the `Cluster` (`postgresql.cnpg.io/v1`) of this namespace. |
| <code>spec.store.postgres.cnpgRef.database</code> | string | no | — | — | The name of a `Database` (`postgresql.cnpg.io/v1`) of this namespace, made by someone else. It must name `cluster` in its `spec.cluster.name`. The store is ready when its `status.applied` is true. Unset: the operator makes the database. |
| <code>spec.store.postgres.cnpgRef.secretRef</code> | object | no | — | — | The Secret key that holds the connection string of the database. Required with `database`; refused without it. |
| <code>spec.store.postgres.cnpgRef.secretRef.key</code> | string | yes | — | minLength <code>1</code> | Key inside the Secret. |
| <code>spec.store.postgres.cnpgRef.secretRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the Secret. |
| <code>spec.store.postgres.secretRef</code> | object | no | — | — | The Secret key that holds the connection string (`DATABASE_URL`). |
| <code>spec.store.postgres.secretRef.key</code> | string | yes | — | minLength <code>1</code> | Key inside the Secret. |
| <code>spec.store.postgres.secretRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the Secret. |
| <code>spec.store.postgres.shared</code> | object | no | — | — | A database and a role named `<name>` on the shared PostgreSQL cluster the operator is configured with. The operator makes both, and the Secret `<name>-db` (key `uri`) that holds the connection string. The deletion policy decides whether the database and role … |
