# AgentConfig: `spec.environment`, `spec.harness`

Part of the schema of [AgentConfig](../AgentConfig.md).

## `spec.environment`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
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

## `spec.harness`

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>spec.harness.a2a</code> | object | no | — | rule: harness.a2a.cardPath is an absolute path: it starts with `/`; rule: harness.a2a.healthPath is an absolute path: it starts with `/` | The settings of an image that serves A2A itself. Only with `type: a2a`. |
| <code>spec.harness.a2a.cardPath</code> | string | no | <code>"/.well-known/agent-card.json"</code> | — | Where the image serves its A2A agent card, as a path. |
| <code>spec.harness.a2a.env</code> | array of object | no | <code>[]</code> | maxItems <code>64</code> | The variables the image gets, each a plain value or a Secret key. The operator invents none. |
| <code>spec.harness.a2a.env[].name</code> | string | yes | — | minLength <code>1</code> | The variable's name. |
| <code>spec.harness.a2a.env[].secretKeyRef</code> | object | no | — | — | The Secret key that holds the value. |
| <code>spec.harness.a2a.env[].secretKeyRef.key</code> | string | yes | — | minLength <code>1</code> | Key inside the Secret. |
| <code>spec.harness.a2a.env[].secretKeyRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the Secret. |
| <code>spec.harness.a2a.env[].value</code> | string | no | — | — | A plain value. Never a secret. |
| <code>spec.harness.a2a.healthPath</code> | string | no | <code>"/healthz"</code> | — | The path that answers 200 while the image serves: its startup and readiness probes. |
| <code>spec.harness.a2a.image</code> | object | yes | — | — | The image. The harness's own: `environment.image` is refused with it. |
| <code>spec.harness.a2a.image.ref</code> | string | yes | — | minLength <code>1</code> | The reference: a tag, or a tag and a digest. |
| <code>spec.harness.a2a.port</code> | integer | no | <code>8080</code> | format <code>int32</code>; minimum <code>1</code>; maximum <code>65535</code> | The port the image serves on. |
| <code>spec.harness.adam</code> | object | no | — | rule: binary adam-coder needs agent.embedded and the coder block; rule: binary adam-agent needs agent.folder and no coder block | The adam-rs settings. Only with `type: adam-rs`. |
| <code>spec.harness.adam.agent</code> | object | yes | — | rule: exactly one of agent.folder and agent.embedded | Where the agent comes from. |
| <code>spec.harness.adam.agent.embedded</code> | object | no | — | — | The agent compiled into the binary (`adam-coder`). No settings: `{}`. |
| <code>spec.harness.adam.agent.folder</code> | object | no | — | rule: exactly one of agent.folder.files and agent.folder.configMapRef | An agent that is only a folder, served by `adam-agent`. |
| <code>spec.harness.adam.agent.folder.configMapRef</code> | object | no | — | — | A ConfigMap of the same namespace that holds the folder. |
| <code>spec.harness.adam.agent.folder.configMapRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the referenced object. |
| <code>spec.harness.adam.agent.folder.files</code> | map of string | no | — | — | The whole folder inline: relative path to content. A ConfigMap holds 1 MiB, which is the folder's size limit in v0. |
| <code>spec.harness.adam.binary</code> | string | yes | — | one of <code>"adam-coder"</code>, <code>"adam-agent"</code> | The binary the container runs. |
| <code>spec.harness.adam.coder</code> | object | no | — | — | The coder's settings. Only with `adam-coder`. |
| <code>spec.harness.adam.coder.allowedRepoHosts</code> | array of string | no | <code>[]</code> | — | `ALLOWED_REPO_HOSTS`. |
| <code>spec.harness.adam.coder.checkTimeoutSecs</code> | integer | no | — | format <code>int64</code>; minimum <code>1</code> | `CHECK_TIMEOUT_SECS`. |
| <code>spec.harness.adam.coder.createRepoOwners</code> | array of string | no | <code>[]</code> | — | `CREATE_REPO_OWNERS`. Empty: the tool stays off. |
| <code>spec.harness.adam.coder.gitAuthor</code> | object | no | — | — | `GIT_AUTHOR_NAME` and `GIT_AUTHOR_EMAIL`. |
| <code>spec.harness.adam.coder.gitAuthor.email</code> | string | yes | — | — | `GIT_AUTHOR_EMAIL`. |
| <code>spec.harness.adam.coder.gitAuthor.name</code> | string | yes | — | — | `GIT_AUTHOR_NAME`. |
| <code>spec.harness.adam.coder.github</code> | object | yes | — | rule: exactly one of github.app and github.token | How the coder authenticates to GitHub. |
| <code>spec.harness.adam.coder.github.app</code> | object | no | — | rule: exactly one of github.app.installationId and github.app.owners | A GitHub App. |
| <code>spec.harness.adam.coder.github.app.id</code> | string | yes | — | minLength <code>1</code> | The App's client ID: public, not a secret (`GITHUB_APP_ID`). |
| <code>spec.harness.adam.coder.github.app.installationId</code> | integer | no | — | format <code>int64</code> | One pinned installation (`GITHUB_APP_INSTALLATION_ID`). |
| <code>spec.harness.adam.coder.github.app.owners</code> | array of string | no | — | minItems <code>1</code> | The owners whose installation is looked up (`GITHUB_APP_OWNERS`). |
| <code>spec.harness.adam.coder.github.app.privateKeySecretRef</code> | object | yes | — | — | The Secret key that holds the private key (a PEM file). |
| <code>spec.harness.adam.coder.github.app.privateKeySecretRef.key</code> | string | yes | — | minLength <code>1</code> | Key inside the Secret. |
| <code>spec.harness.adam.coder.github.app.privateKeySecretRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the Secret. |
| <code>spec.harness.adam.coder.github.token</code> | object | no | — | — | A token. |
| <code>spec.harness.adam.coder.github.token.secretRef</code> | object | yes | — | — | The Secret key that holds the token. |
| <code>spec.harness.adam.coder.github.token.secretRef.key</code> | string | yes | — | minLength <code>1</code> | Key inside the Secret. |
| <code>spec.harness.adam.coder.github.token.secretRef.name</code> | string | yes | — | minLength <code>1</code> | Name of the Secret. |
| <code>spec.harness.adam.coder.githubApiUrl</code> | string | no | — | — | `GITHUB_API_URL`. |
| <code>spec.harness.adam.coder.languageServers</code> | boolean | no | — | — | The language-server tools of the coder (`file_diagnostics`, `find_definition`, `find_references`): `true` is `LANGUAGE_SERVERS=on`, `false` is `off`. Unset: adam's own default (on). Only the coder reads it: `adam-agent` exits 78 on it. |
| <code>spec.harness.adam.coder.maxAccessTier</code> | string | no | — | one of <code>"plan"</code>, <code>"edits"</code>, <code>"auto"</code>, <code>"bypass"</code> | The highest access tier a deployment lets a person pick (`access-tier/v1`). |
| <code>spec.harness.adam.coder.maxCheckCycles</code> | integer | no | — | format <code>int32</code>; minimum <code>0</code> | `MAX_CHECK_CYCLES`. |
| <code>spec.harness.adam.coder.opencodeModel</code> | string | no | — | — | `OPENCODE_MODEL`. |
| <code>spec.harness.adam.coder.prDraft</code> | boolean | no | — | — | `PR_DRAFT`. |
| <code>spec.harness.adam.coder.runPods</code> | object | no | — | — | Run pods (D15, adam-rs ADR 0019 and 0041): the commands of a run, `run_command`, `run_checks` and OpenCode, run in a pod of their own, which sees only its own run and none of the coder's secrets, and not in the coder's container, where they could read the Git… |
| <code>spec.harness.adam.coder.runPods.sizeClass</code> | string | no | <code>"standard"</code> | minLength <code>1</code> | A class of the operator chart's `runPodClasses`, by name (`standard`: 250m CPU and 512Mi of memory requested, 2Gi of memory at most). It is the resources of the run container. A name the operator does not have is `ConfigInvalid`, saying which it has. |
| <code>spec.harness.adam.coder.workers</code> | integer | no | — | format <code>int32</code>; minimum <code>1</code> | Runs advanced at once, per process (`WORKERS`). |
| <code>spec.harness.adam.coder.workspacePlacement</code> | string | no | — | — | `WORKSPACE_PLACEMENT`: `""`, `shared`, `affinity` or `isolated`. Checked by the reconciler, which mirrors the adam-rs chart's rules. |
| <code>spec.harness.adam.coder.workspaceSweepSecs</code> | integer | no | — | format <code>int64</code>; minimum <code>1</code> | `WORKSPACE_SWEEP_SECS`. |
| <code>spec.harness.adam.maxParallelToolCalls</code> | integer | no | — | format <code>int32</code>; minimum <code>1</code>; maximum <code>32</code> | The most tool calls of one model turn that run at the same time (`MAX_PARALLEL_TOOL_CALLS`, 1 to 32; `1` is one at a time). Unset: adam's own default (10). Both binaries read it, and a person's `start.config` is held to it on every role, so the operator write… |
| <code>spec.harness.adam.sessions</code> | object | no | — | rule: sessions.maxWorking is at most sessions.maxOpen (16 when maxOpen is not set): adam exits 78 on a conflict | The limits of the sessions of one conversation (`child-sessions/v1`, `SESSION_*`). Unset: adam's defaults apply. Both binaries read them, on every role, so the operator writes them into each process of the agent. |
| <code>spec.harness.adam.sessions.idleDays</code> | integer | no | — | format <code>int32</code>; minimum <code>1</code>; maximum <code>365</code> | Days a kept-open session may sit idle before it reads closed (`SESSION_IDLE_DAYS`), 1 to 365. |
| <code>spec.harness.adam.sessions.maxOpen</code> | integer | no | — | format <code>int32</code>; minimum <code>1</code>; maximum <code>100</code> | The most sessions of one conversation open at once (`SESSION_MAX_OPEN`), 1 to 100. |
| <code>spec.harness.adam.sessions.maxRounds</code> | integer | no | — | format <code>int32</code>; minimum <code>2</code>; maximum <code>200</code> | The most rounds one session may have, a close included (`SESSION_MAX_ROUNDS`), 2 to 200. |
| <code>spec.harness.adam.sessions.maxWorking</code> | integer | no | — | format <code>int32</code>; minimum <code>1</code>; maximum <code>32</code> | The most rounds of one conversation working at once (`SESSION_MAX_WORKING`), 1 to 32 and at most `maxOpen`. |
| <code>spec.harness.type</code> | string | yes | — | one of <code>"adam-rs"</code>, <code>"a2a"</code> | The harness type. |
