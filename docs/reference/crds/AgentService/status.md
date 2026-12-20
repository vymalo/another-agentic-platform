# AgentService: the status the operator writes

Part of the schema of [AgentService](../AgentService.md).

Only the operator writes `status`; an object a person applies carries none. It is here because `kubectl get -o yaml` shows it.

| Field | Type | Required | Default | Bounds | Description |
|---|---|---|---|---|---|
| <code>status.channels</code> | map of string | no | — | — | Which revision each release channel names (AD-059, R5b): channel name to revision name (`<service>-r<n>`). Written by the controller on a pass whose release resolved, so the activator learns where a channel goes without reading the configs. Every value is the… |
| <code>status.conditions</code> | array of object | no | <code>[]</code> | — | `ConfigResolved`, `StoreReady`, `RuntimeReady`, `Listed` and `Ready`. |
| <code>status.conditions[].lastTransitionTime</code> | string | yes | — | format <code>date-time</code> | lastTransitionTime is the last time the condition transitioned from one status to another. This should be when the underlying condition changed. If that is not known, then using the time when the API field changed is acceptable. |
| <code>status.conditions[].message</code> | string | yes | — | — | message is a human readable message indicating details about the transition. This may be an empty string. |
| <code>status.conditions[].observedGeneration</code> | integer | no | — | format <code>int64</code> | observedGeneration represents the .metadata.generation that the condition was set based upon. For instance, if .metadata.generation is currently 12, but the .status.conditions[x].observedGeneration is 9, the condition is out of date with respect to the curren… |
| <code>status.conditions[].reason</code> | string | yes | — | — | reason contains a programmatic identifier indicating the reason for the condition's last transition. Producers of specific condition types may define expected values and meanings for this field, and whether the values are considered a guaranteed API. The valu… |
| <code>status.conditions[].status</code> | string | yes | — | — | status of the condition, one of True, False, Unknown. |
| <code>status.conditions[].type</code> | string | yes | — | — | type of condition in CamelCase or in foo.example.com/CamelCase. |
| <code>status.config</code> | object | no | — | — | The AgentConfig this status was resolved from. |
| <code>status.config.digest</code> | string | no | — | — | `sha256:<hex>` of the resolved runtime: the seed of AgentRevision (§9). |
| <code>status.config.name</code> | string | yes | — | — | Name of the AgentConfig. |
| <code>status.config.observedGeneration</code> | integer | no | — | format <code>int64</code> | Its `metadata.generation` when it was resolved. |
| <code>status.endpoints</code> | object | no | — | — | Where the agent can be reached. |
| <code>status.endpoints.a2a</code> | string | no | — | — | The A2A endpoint. |
| <code>status.endpoints.agentCard</code> | string | no | — | — | The agent card. |
| <code>status.observedGeneration</code> | integer | no | — | format <code>int64</code> | The `metadata.generation` the controller last reconciled. |
| <code>status.revisions</code> | array of object | no | — | — | The service's revisions, when `spec.release` is set (AD-059, §10a): one per resolved digest the service has run, newest first, with the epochs its image serves and the runs still open in each. Absent: no `spec.release`, so there is one revision and it is the … |
| <code>status.revisions[].digest</code> | string | yes | — | — | `sha256:<hex>` of the resolved runtime, as `status.config.digest` gives it. |
| <code>status.revisions[].epochs</code> | object | no | — | — | Deprecated, and no longer written (R4b): per-revision activity is a record, not status (AD-016). The field stays for one release so old objects still read. |
| <code>status.revisions[].epochs.max</code> | integer | yes | — | format <code>int64</code> | The newest epoch this revision's image serves. |
| <code>status.revisions[].epochs.min</code> | integer | yes | — | format <code>int64</code> | The oldest epoch a worker of this revision can replay. |
| <code>status.revisions[].name</code> | string | yes | — | — | `<service>-r<n>`, `n` counting the service's digests in order. |
| <code>status.revisions[].openRuns</code> | map of integer | no | — | — | Deprecated, and no longer written (R4b): the drain controller asks the activity port for open runs and keeps none in status. The field stays for one release so old objects still read. |
| <code>status.revisions[].phase</code> | string | yes | — | one of <code>"Current"</code>, <code>"Draining"</code>, <code>"Retired"</code> | Where it is in the drain lifecycle. |
| <code>status.revisions[].readyReplicas</code> | integer | no | <code>0</code> | format <code>int32</code> | Pods of its workload that are ready. |
| <code>status.routes</code> | array of string | no | — | maxItems <code>64</code> | The `AgentRoute`s of the namespace that name this agent (AD-090), sorted. The route names the agent and `AgentService` has no `routes` field, so this only reports. At most 64: the operator's bound, and the schema's. Absent: no route names the agent, or the op… |
| <code>status.runtime</code> | object | no | — | — | The runtime, as the provider reports it. |
| <code>status.runtime.phase</code> | string | yes | — | one of <code>"Absent"</code>, <code>"Provisioning"</code>, <code>"Ready"</code>, <code>"Suspended"</code>, <code>"Sleeping"</code>, <code>"Waking"</code>, <code>"Failed"</code> | The phase of §18. |
| <code>status.runtime.provider</code> | string | yes | — | — | The provider that made it: `kubernetes`. |
| <code>status.runtime.replicas</code> | integer | no | <code>0</code> | format <code>int32</code> | Replicas that are ready. |
| <code>status.sleep</code> | object | no | — | — | Present only while the agent is asleep or waking (AD-058, P3a-1). The operator writes it (the idle loop only proposes; the reconcile is its one writer) and **reads it back after a restart**, so an operator that is restarted, or a leader that fails over, does … |
| <code>status.sleep.nextDueAt</code> | string | no | — | format <code>date-time</code> | When the agent it asked has work due, as the idle loop's confirmed poll said: the operator wakes it `scaling.wakeAhead` earlier. |
| <code>status.sleep.since</code> | string | yes | — | format <code>date-time</code> | When the agent was scaled to zero. |
| <code>status.sleep.wakeAtSeen</code> | string | no | — | maxLength <code>71</code> | The value of the `agents.vymalo.com/wake-at` annotation when the agent fell asleep. A value that differs from it is a request to wake. At most 64 bytes of the value as it was; a longer one is stored as `sha256:<hex>` (71 characters), so an annotation of any s… |
| <code>status.sleep.waking</code> | object | no | — | — | Present from the moment the agent is woken until its runtime is ready. |
| <code>status.sleep.waking.cause</code> | string | yes | — | one of <code>"Request"</code>, <code>"Schedule"</code> | What woke it. |
| <code>status.sleep.waking.since</code> | string | yes | — | format <code>date-time</code> | When the operator lifted the scale to zero. |
| <code>status.state</code> | string | no | — | one of <code>"Ready"</code>, <code>"Degraded"</code>, <code>"Suspended"</code>, <code>"Blocked"</code> | The state of a service. `Suspended` is healthy. |
