# AgentConfig: `spec.environment`, `spec.environmentRef`

Part of the schema of [AgentConfig](../AgentConfig.md).

## `spec.environment`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.environment.audienceTokens</code> | array of object | no | — | — | Projected service-account tokens for an audience of the deployment's PKI (AD-063): the identity the agent presents to the issuer that gives it a leaf (adam-rs ADR 0109, `LEAF_SOURCE=issuer`). Each is one file, `token`, in the directory it is mounted at, in th… |
| <code>spec.environment.audienceTokens[].audience</code> | string | yes | — | minLength <code>1</code>; maxLength <code>256</code>; matches <code>^[^ \\t\\n\\x0b\\f\\r]([\\s\\S]*[^ \\t\\n\\x0b\\f\\r])?$</code> | The audience the token is projected for: the issuer's, never the API server's. At most 256 bytes, with no white space at either end. |
| <code>spec.environment.audienceTokens[].expirationSeconds</code> | integer | yes | — | format <code>uint32</code>; minimum <code>600</code>; maximum <code>86400</code> | Its lifetime in seconds, 600 to 86400. The kubelet renews it while the pod runs. |
| <code>spec.environment.audienceTokens[].mountPath</code> | string | yes | — | minLength <code>1</code> | The directory the token's file `token` is mounted in. An absolute path. |
| <code>spec.environment.audienceTokens[].name</code> | string | yes | — | minLength <code>1</code> | The volume's name: a DNS label, unique among the volumes and tokens of the config. |
| <code>spec.environment.cache</code> | object | no | — | — | The shared package cache: a claim you manage, mounted at `/cache` in every pod that runs toolchains (adam-rs ADR 0040). Unset: `/cache` is a directory of the container. |
| <code>spec.environment.cache.existingClaim</code> | string | yes | — | minLength <code>1</code> | The name of a PersistentVolumeClaim in the service's namespace, `ReadWriteMany`, that you manage and whose root is writable by uid and gid 10001. The operator creates and deletes nothing; a missing claim keeps the pod `Pending`. |
| <code>spec.environment.image</code> | object | no | — | — | The image. adam-rs ships one image for both binaries. Absent: the operator's default coder image (AD-029, the operator's file key `defaults.agentImage`; with no default configured, a config with no image is `ConfigInvalid`). An agent may still pin its own. |
| <code>spec.environment.image.ref</code> | string | yes | — | minLength <code>1</code> | The reference: a tag, or a tag and a digest. |
| <code>spec.environment.resources</code> | object | no | — | — | CPU and memory of the agent container. |
| <code>spec.environment.resources.claims</code> | array of object | no | — | — | Claims lists the names of resources, defined in spec.resourceClaims, that are used by this container. This is an alpha field and requires enabling the DynamicResourceAllocation feature gate. This field is immutable. It can only be set for containers. |
| <code>spec.environment.resources.claims[].name</code> | string | yes | — | — | Name must match the name of one entry in pod.spec.resourceClaims of the Pod where this field is used. It makes that resource available inside a container. |
| <code>spec.environment.resources.claims[].request</code> | string | no | — | — | Request is the name chosen for a request in the referenced claim. If empty, everything from the claim is made available, otherwise only the result of this request. |
| <code>spec.environment.resources.limits</code> | map of — | no | — | — | Limits describes the maximum amount of compute resources allowed. More info: https://kubernetes.io/docs/concepts/configuration/manage-resources-containers/ |
| <code>spec.environment.resources.requests</code> | map of — | no | — | — | Requests describes the minimum amount of compute resources required. If Requests is omitted for a container, it defaults to Limits if that is explicitly specified, otherwise to an implementation-defined value. Requests cannot exceed Limits. More info: https:/… |
| <code>spec.environment.terminationGracePeriodSeconds</code> | integer | no | — | format <code>int64</code>; minimum <code>0</code> | The pod's `terminationGracePeriodSeconds`. |
| <code>spec.environment.volumes</code> | array of object | no | <code>[]</code> | — | Volumes. None: the operator renders a Deployment. |
| <code>spec.environment.volumes[].mountPath</code> | string | yes | — | minLength <code>1</code> | Where it is mounted. |
| <code>spec.environment.volumes[].name</code> | string | yes | — | minLength <code>1</code> | The volume's name; the claim template of a StatefulSet is named after it. |
| <code>spec.environment.volumes[].scope</code> | string | yes | — | one of <code>"run"</code>, <code>"agent"</code>, <code>"project"</code> | Who shares the volume (§28). v0 uses `agent`; the reconciler refuses the others. |
| <code>spec.environment.volumes[].source</code> | object | yes | — | — | What backs it. |
| <code>spec.environment.volumes[].source.persistent</code> | object | yes | — | — | A persistent volume claim. |
| <code>spec.environment.volumes[].source.persistent.perReplica</code> | boolean | no | <code>false</code> | — | One claim per replica (a StatefulSet's `volumeClaimTemplate`), or a single shared claim. |
| <code>spec.environment.volumes[].source.persistent.size</code> | — | yes | — | — | Requested size, e.g. `20Gi`. |
| <code>spec.environment.volumes[].source.persistent.storageClass</code> | string | no | — | — | Storage class. Unset: the cluster's default. |

## `spec.environmentRef`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.environmentRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the referenced object. |
