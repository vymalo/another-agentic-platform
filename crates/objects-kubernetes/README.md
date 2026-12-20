# aap-objects-kubernetes

`AgentObjects` on the **Kubernetes API server** ([§60a](../../docs/architecture/README.md),
slice D5, AD-020, AD-025, AD-030, AD-031): the store behind the admin dashboard's Platform API. It reads and writes the four kinds
the dashboard owns, `AgentService`, `AgentConfig`, `ModelEndpoint` and `ToolProvider`, by **server-side apply**, and reads the
`ExternalSecret`s that offer Secret keys. The contract it keeps is [the port's](../ports/README.md);
`agent_objects_conformance!` holds it, here against a fake API server and against a real one.

```rust
let objects = aap_objects_kubernetes::KubernetesObjects::new(client, "another-agentic-system");   // a kube::Client
let agent = objects.put_agent(&draft, &Precondition::Matches(etag)).await?;                       // both objects, or an error
```

**No Kubernetes type is in any signature the port defines**, and **no Secret is ever read**: the keys an agent may name are in the
`ExternalSecret`s, which hold no value. The crate depends on `aap-api` only for the group, version, kind and plural of the four kinds,
so they cannot drift from the CRDs; a body is read and written as the JSON the server holds.

| Call | Requests |
|---|---|
| `list_agents` | `LIST` services, `LIST` configs |
| `get_agent` | `GET` service, `GET` the config it names |
| `put_agent` | `LIST` services, `GET` config, then the writes below |
| `delete_agent` | `LIST` services, `GET` the config it names, then dry-run deletes of both, `DELETE` service, **`GET` the service until it is gone (at most [`DELETE_WAIT`](src/lib.rs), 5 s)**, `LIST` services, `DELETE` config. For a name whose service is absent: `GET` the config, `DELETE` it (an orphan) |
| `list_orphans` | `LIST` services, `LIST` configs |
| `list_shared`, `get_shared` | `LIST` or `GET` |
| `put_shared` | `GET`, then the writes below for one object |
| `delete_shared` | `GET`, `LIST` services and configs (who names it), `DELETE` |
| `offered_secrets` | `LIST` `externalsecrets` with the label selector `agents.vymalo.com/offer=true` |
| `agent_events` (K8) | `GET` the service, `LIST` services, `LIST` `events` (core/v1) of the namespace, 500 a page and at most 10 pages: see "The events of an agent" |

## A delete

The operator puts the finalizer `agents.vymalo.com/runtime` on every service. On its removal the operator reads the policy **from the AgentService itself**. That is `spec.deletionPolicy`, and it needs no resolving. The operator passes it to the providers as the present policy ([`cleanup`](../controller/src/service.rs)). A provider also remembers the policy of its last `ensure`. **Data is dropped only if both say `Delete`**, and the present `Retain` always wins. Take a person who saved `Retain` over `Delete` and deleted at once. The config may be gone or not resolve, or a provider may refuse the spec. The volumes and the database are kept all the same. Before 2026-12-20 a config the operator could not read left the remembered `Delete` standing (found by review, 2026-10-16). The controller tests `a_present_retain_wins_when_the_config_is_gone_when_the_finalizer_runs` and its two neighbours are the guarantee, and the ports' testkit makes every provider keep it. The order below is still the order of a clean delete:

```mermaid
sequenceDiagram
    participant R as Platform API
    participant O as KubernetesObjects
    participant K as kube-apiserver
    participant P as the operator

    R->>O: delete_agent(name, etag)
    O->>K: LIST agentservices, GET agentconfigs/name
    O->>O: owned, named by no other service, the token is etag
    O->>K: DELETE both, dryRun (version, uid)
    O->>K: DELETE agentservices/name (version, uid)
    K-->>O: the object, with a deletionTimestamp (the finalizer holds it)
    K-->>P: the watch
    P->>K: GET agentconfigs/name (the policy), then the compute and the store go
    P->>K: remove the finalizer
    loop every few ms, at most 5 s
        O->>K: GET agentservices/name
    end
    K-->>O: 404, the service is gone
    O->>K: LIST agentservices (does a new one name the config?)
    O->>K: DELETE agentconfigs/name (uid only)
    O-->>R: Ok
```

```mermaid
stateDiagram-v2
    [*] --> Dry: owned, unreferenced, the token is the objects'
    Dry --> Terminating: the service is deleted and has the finalizer
    Dry --> ServiceGone: the service is deleted and has none
    Terminating --> ServiceGone: the operator removed the finalizer within 5 s
    Terminating --> Returned: it did not
    ServiceGone --> ConfigGone: no service names the config now
    ServiceGone --> ConfigKept: one does
    Returned --> Orphan: the operator finishes later
    Orphan --> [*]: a delete of the name, on the config's token
    ConfigGone --> [*]
    ConfigKept --> [*]

    Terminating: the config stays, and every write is Deleting
    Returned: Ok, the agent is deleting
    Orphan: a dashboard config that no service names
```

* **The wait** is `DELETE_WAIT`, 5 s, polling the service with `GET` every `wait / 20` (10 to 250 ms). It is the operator's reconcile (the watch starts it at once; the compute and a database are released in
  one pass), against an HTTP request that a person waits for behind proxies that cut a request off after tens of seconds, and the page asks again every 2 seconds. It is a choice, not a measurement: `with_delete_wait`
  changes it, and 0 never waits. An API server that cannot be asked ends the wait (logged) and the delete returns: it was accepted.
* **When the operator is not done in time the delete still returns `Ok`**: a delete returns once the service is gone or is being deleted, and the config goes when the service is gone. The agent is listed
  `deleting`, with the operator's status, and refuses writes. The config the operator then leaves behind is an **orphan**.
* **An orphan** is a config the dashboard owns and no service names. `list_orphans` lists them with the token a `delete_agent` of their names takes; that call, for a name whose service is absent,
  deletes the config of that name on **its own** token (a stale one is `PreconditionFailed`, a config that went first `NotFound`). A GitOps config is `NotOwned`, and a config that **any** service names, the
  GitOps ones included, is `Referenced`: **neither is ever deleted that way**. The choice (`list_orphans` and a delete by name, against an `Agent` with no service in `list_agents`) is the port's, and its README gives the reason.
* **The services are listed again right before the config is deleted**: a service made while the delete waited that names the config keeps it. **A window of one request remains**: a service made between that list
  and the `DELETE` loses its config, and the operator reports it `ConfigNotFound` (`Blocked`, with the name). It needs a second service to name the config of an agent that was being deleted, in the same second, which
  the dashboard never does (a config is one agent's, `Referenced`); a GitOps tool can.
* The config is deleted by its **`uid`**, not its version: the operator writes the status of a config, and a version read earlier would strand a config whose service is gone. A config that is gone, or made again by somebody
  else, is left.

## The events of an agent (K8)

`agent_events` reads **`core/v1` `Event`s** (`events`, group `""`: what `kubectl get events` reads and the kubelet and the controllers write; `events.k8s.io/v1` is the same store with
`regarding` and `eventTime`, and reading both would double the right and the code). It `GET`s the service (`NotFound` if it is not there) and its config (their uids), `LIST`s the services (the other
agents' names) and `LIST`s the namespace's Events with **`limit=500`**, at most 10 pages (a list is in key order, so what is past the bound is not "the oldest": the answer says `incomplete: true`);
a `410` on an expired continue token restarts the listing once and then answers what was read with `incomplete: true`.

**Each event is attributed by the names the operator gives an agent's objects** ([`src/events.rs`](src/events.rs) is the table, with the source of the alphabets and what is *unverified*): the
role has no right on pods or workloads, so no owner reference is read. `AgentService` and `AgentConfig` `<agent>`, **by uid** when the event names one (an object made again under the name does
not inherit the old one's events); `Deployment`, `StatefulSet`, `Service`, `PodDisruptionBudget` `<agent>`, `<agent>-front` or `<agent>-egress`; `ReplicaSet` `W-<hash>`; `Pod` `W-<ordinal>` or
`W-<hash>-<suffix>` (hash 5 to 10 and suffix exactly 5 characters of `bcdfghjklmnpqrstvwxz2456789`: no vowel, no `0`, `1`, `3`); the store's `Cluster` `<agent>-db`, its pods, jobs and services.
**An event is dropped when another agent could own the same object, or when another agent's name is one of this agent's bases** (`-front`, `-egress`, `-db`). **An event of another agent's object
never appears; an unrelated object whose name has the same shape can**, and each event says `by`. Not selected: volume claims and the pods a coder makes for its runs. The time of an event is
`series.lastObservedTime`, `lastTimestamp`, `eventTime`, `firstTimestamp` or the creation time, to the second (a time that does not parse is the epoch, never a panic); the count is `series.count`,
`count` or 1; an unknown `type` is a `Warning`. **No Secret is read.** A `403` is `Unavailable`, as everywhere in this crate: an API image newer than its `Role` answers `503` on this route alone.

`tests/events.rs` runs it on the fake API server (which pages as the real one does: `limit`, `continue`, and a `410` it can be told to answer) with `tests/fixtures/events/event-list.json`, **hand-written
from the Kubernetes API reference and *unverified* against a real API server** (its README says so), and `tests/cluster.rs` writes real Events through the harness and asks the API server which verbs the
identity has on `events` (`list` and nothing else).


The crate needs these verbs in its namespace, and the `Role` of D7b's chart must grant **exactly** these (`tests/rbac.yaml` is the Role the
cluster test runs under; `tests/rbac.rs` turns the requests of the whole conformance suite into verbs and holds them equal to it and to
this table, row by row):

| API group | Resources | Verbs |
|---|---|---|
| `agents.vymalo.com` | `agentservices`, `agentconfigs`, `modelendpoints`, `toolproviders`, `agentenvironments`, `securityprofiles`, `tooluniverses`, `accesspolicies`, `agentroutes` | `create`, `delete`, `get`, `list`, `patch` |
| `agents.vymalo.com` | `agentrevisions` | `get`, `list` |
| `external-secrets.io` | `externalsecrets` | `list` |
| (core) | `events` | `list` |

`list_revisions` and `get_revision` read the snapshots the operator writes (AD-088), and nothing in this crate writes one. A cluster whose CRDs chart has no `agentrevisions` has none: they answer an empty list and `None`, not `503`.

**No right on Secrets**, not even `get`: `list` on Secrets would return their values (*verified 2026-10-05*,
<https://kubernetes.io/docs/concepts/security/rbac-good-practices/>, "Listing secrets"). Against §60a's RBAC paragraph this is **fewer**:
no `watch` anywhere (nothing here watches: a page asks again every 2 seconds, §60a), and `list` only on `externalsecrets` (no `get`).
`create` is needed: an apply that makes an object is authorized as a `patch` and as a `create`. An update-only `Role` (`patch` without
`create`) would make every create a `403`, which is `Unavailable` here.

## Kept in the context repository

These sections of this page moved on 2026-12-03 to the private context repository, with the long form of the
architecture:

- A write
- Applying
- What `Stored` holds
- Answers of the API server
- Offered keys
- Tests
