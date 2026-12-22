# aap-ports

The provider seams of the v0 operator ([§59a](../../docs/architecture/README.md),
[§22](../../docs/architecture/README.md), AD-020): three traits and the neutral
types that cross them; and the two seams of the admin dashboard's Platform API
([§60a](../../docs/architecture/README.md), slice D4): `AgentObjects` and
`Authenticator`, and, since AD-065, `ClientAuthenticator` for a workload certificate (mode 2, URI SAN), and, since ANR-1482 / AD-077, `WorkloadIdentity` for mode 1 (DNS SAN, the port that no mode signature can leak); and, for several replicas of the operator (K7a), `LeaderElection`.

| Trait | Does | Implemented by (later slices) |
|---|---|---|
| `RuntimeProvider` | makes an agent's compute exist, says how it is doing, tells the controller what changed | `runtime-kubernetes` (S4); `MemoryRuntime` here |
| `StoreProvisioner` | makes the agent's run ledger exist: a referenced Secret, or an operator-owned CloudNativePG cluster | `store-secret`, `store-cnpg` (S5, S6: `CnpgStore` serves both kinds); `MemoryStore` here |
| `AgentDirectory` | lists the agents the platform runs, for the registry | the controller's reflector (S5), read by `aap-registry` (S7); `MemoryDirectory` here |
| `AgentObjects` | the dashboard's custom resources: apply, get, list and delete an agent (`AgentService` + `AgentConfig`), a `ModelEndpoint`, a `ToolProvider`; list the offered secret references (D4) | [`objects-kubernetes`](../objects-kubernetes/README.md) (D5); `MemoryObjects` here |
| `Authenticator` | a bearer token to a `Principal`: the subject and the values of the roles claim (D4); two provided methods, `accepts_dpop` and `authenticate_dpop` (both refuse unless overridden) | [`auth-oidc`](../auth-oidc/README.md) (D6); `MemoryAuthenticator` here |
| `ClientAuthenticator` | a **client certificate** to a `Principal`: the chain to one configured CA bundle, the client-authentication EKU, the validity window, and the exact URI SAN mapped to a fixed set of permissions (AD-065, ANR-1010) | [`auth-workload`](../auth-workload/README.md); no `Memory` implementation — the suite hands its own certificates, and the trust is a bundle |
| `WorkloadIdentity` | the **identity half** of a client certificate (AD-077, ANR-1482): a `Principal` or one of the five closed words of `IdentityError`. Mode-1 (DNS SAN, mode-2 URI SAN, mode-3 SPIRE SVID) are adapters behind it, and the trait must not leak a mode | [`auth-workload`](../auth-workload/README.md); no `Memory` implementation — the adapter is mode-specific, and a fake is in `aap-auth-workload`'s conformance test |
| `ActivitySource` | what an agent says about its own work: runs held and the next schedule; an error is **never** idleness (AD-058, P2a). `poll_at` asks a declared [`ActivityProbe`](src/activity.rs) (ANR-1509) and defaults to `poll`, so an implementation that predates the field keeps working | none yet (the HTTP source is P2c); `MemoryActivity` here, suite `activity_source_conformance!` |
| `RevisionActivity` | whether a `Draining` revision has open runs: `Drained`, `Open { runs }` or `NoAnswer`; an error is **never** drained (AD-059, R4b). Object safe, held as `Arc<dyn RevisionActivity>` | `NoRevisionActivity` answers `NoAnswer` when `activity.enabled` is off; `HttpRevisionActivity` (`aap-activity-http`) asks the agent's `/internal/activity/revision`; `MemoryRevisionActivity` here, suite `revision_activity_conformance!` |
| `Waker` | asks the operator to wake an agent and says when it is `Ready` or gave up (AD-058, P3b); the activator's one call to the operator. `wake_route` does it for one `Route`, a revision (AD-059); its default is `wake` | `KubernetesWaker` of [`aap-activator-kubernetes`](../activator-kubernetes/README.md) (AD-087); `MemoryWaker` here, suite `waker_conformance!` |
| `Upstream` | forwards one buffered request to a `Ready` agent, once, by a `Route`, and returns the answer's head and its body as a `BodyStream` of byte chunks (ANR-1069), so a streamed answer is never held whole (`Default`, or `Revision(name)` for a release channel, R5a). `ReleaseSource` gives the routing step a service's channels (`ReleaseMap`); `NoReleases` and `MemoryReleases` are the only ones so far | `KubernetesUpstream` of [`aap-activator-kubernetes`](../activator-kubernetes/README.md) (AD-087); `MemoryUpstream` here, suite `upstream_conformance!` |
| `CardSource` | the agent card as the agent published it, readable while the agent sleeps (the registry holds no card body) | `KubernetesCards` of [`aap-activator-kubernetes`](../activator-kubernetes/README.md) (AD-087); `MemoryCards` here, suite `card_source_conformance!` |
| `RouteProvider` | puts an agent on hostnames (AD-090): `ensure(route)` gives `Programmed`, `NotExposed` or `Refused` (a hostname taken in the namespace, or public without the provider's leave); a refusal changes nothing; `delete` and `state`. Object safe | `NoRouteProvider` is `none` (valid, exposes nothing); the Ingress provider is a later crate; `MemoryRouteProvider` here, suite `route_provider_conformance!` |
| `LeaderElection` | who holds the election several replicas of the operator are candidates of (K7a): the identity, `is_leader`, the campaign and its changes | [`leader-kubernetes`](../leader-kubernetes/README.md) (a `Lease`); `MemoryElection` here; `AlwaysLeader` here |

**No Kubernetes type, no driver type and no secret value appears in any signature.** A secret has no
field anywhere in this crate: it travels as a `SecretRef { name, key }` and a provider hands it to the
process without reading it (AD-024).

Where it sits: `aap-ports` depends on nothing of the workspace (its tests read `aap-api`, as a dev-dependency, to hold
the testkit's samples to the real CRD types). `aap-domain` depends on it for the
output of `resolve` (§59a: "the mapping of `adam-coder` / `adam-agent` onto `aap_ports::RuntimeSpec`"), and
`aap-api` knows nothing of it; the controller (S5) is generic over `<R: RuntimeProvider, S: StoreProvisioner>`. `aap-forms` (D4)
builds the bodies `AgentObjects` takes and reads the bodies it gives; the Platform API ([D7a](../platform-api/README.md)) is generic over the two traits of D4.

## The traits

All methods are **idempotent**; the id is the only identity.

```rust
trait RuntimeProvider: Send + Sync {
    fn name(&self) -> &'static str;                 // status.runtime.provider
    fn capabilities(&self) -> Capabilities;         // { suspend }
    async fn ensure(&self, id: &RuntimeId, spec: &RuntimeSpec) -> Result<RuntimeStatus, RuntimeError>;
    async fn suspend(&self, id: &RuntimeId) -> Result<RuntimeStatus, RuntimeError>;
    async fn resume(&self, id: &RuntimeId) -> Result<RuntimeStatus, RuntimeError>; // default Unsupported: zero to one replica, no spec
    async fn delete(&self, id: &RuntimeId) -> Result<DeleteOutcome, RuntimeError>;
    async fn status(&self, id: &RuntimeId) -> Result<RuntimeStatus, RuntimeError>;
    async fn applied_digest(&self, id: &RuntimeId) -> Result<Option<String>, RuntimeError>; // default None
    async fn revision_ids(&self, scope: &str, service: &str) -> Result<Vec<RuntimeId>, RuntimeError>; // default none
    async fn endpoint(&self, id: &RuntimeId, surface: Surface) -> Result<Endpoint, RuntimeError>;
    fn watch(&self) -> BoxStream<'static, RuntimeId>;
}
trait StoreProvisioner: Send + Sync {
    fn capabilities(&self) -> StoreCapabilities;    // { cnpg }
    async fn ensure(&self, id: &StoreId, spec: &StoreSpec) -> Result<StoreStatus, StoreError>;
    async fn release(&self, id: &StoreId) -> Result<ReleaseOutcome, StoreError>;
}
trait AgentDirectory: Send + Sync {
    async fn list(&self) -> Result<Vec<DirectoryEntry>, DirectoryError>;
    async fn get(&self, scope: &str, name: &str) -> Result<Option<DirectoryEntry>, DirectoryError>;
}
```

```rust
trait AgentObjects: Send + Sync {                       // D4: the Platform API's store
    async fn list_agents(&self) -> Result<Vec<Agent>, ObjectsError>;
    async fn get_agent(&self, name: &str) -> Result<Option<Agent>, ObjectsError>;
    async fn put_agent(&self, draft: &AgentDraft, when: &Precondition) -> Result<Agent, ObjectsError>;
    async fn delete_agent(&self, name: &str, when: &ETag) -> Result<(), ObjectsError>;
    async fn list_orphans(&self) -> Result<Vec<Stored>, ObjectsError>;                       // configs of the dashboard that no service names
    async fn list_shared(&self, kind: SharedKind) -> Result<Vec<Stored>, ObjectsError>;   // Model | ToolServer
    async fn get_shared(&self, kind: SharedKind, name: &str) -> Result<Option<Stored>, ObjectsError>;
    async fn put_shared(&self, kind: SharedKind, draft: &SharedDraft, when: &Precondition) -> Result<Stored, ObjectsError>;
    async fn delete_shared(&self, kind: SharedKind, name: &str, when: &ETag) -> Result<(), ObjectsError>;
    async fn offered_secrets(&self) -> Result<Vec<OfferedSecret>, ObjectsError>;
    async fn agent_events(&self, name: &str) -> Result<Vec<AgentEvent>, ObjectsError>;     // K8: the events about one agent's objects
    async fn list_revisions(&self, service: &str) -> Result<Vec<Stored>, ObjectsError>;    // AD-088: the operator's snapshots, newest first; read only
    async fn get_revision(&self, service: &str, revision: &str) -> Result<Option<Stored>, ObjectsError>;
}
trait Authenticator: Send + Sync {                      // D4: a bearer token to a person
    async fn authenticate(&self, token: Option<&str>) -> Result<Principal, AuthError>;
}
trait LeaderElection: Send + Sync {                     // K7a: who writes, of several replicas
    fn candidate(&self) -> &CandidateId;
    fn is_leader(&self) -> bool;
    fn run(&self, shutdown: BoxFuture<'static, ()>) -> BoxFuture<'static, ()>;
    fn following(&self) -> BoxStream<'static, Leadership>;
}
```

(`async fn` is shorthand: the declared form is `fn … -> impl Future<Output = …> + Send`, see below.)

### Native async, not `async-trait`

The methods are native `async fn` in the trait, declared as `-> impl Future<Output = …> + Send`.
Reasons: no heap allocation per call and no macro; the `Send` bound is what lets a controller `spawn`
a reconcile that calls them; an implementation writes plain `async fn`. The price is that **the traits
are not object safe** (no `dyn RuntimeProvider`). §59a makes the controller generic and the provider a
build-time choice (AD-020), so nothing needs `dyn`. If a composition root ever wants one, a small
`DynRuntimeProvider` adapter with boxed futures can be added next to the trait without touching an
implementation.

### What the methods mean where §22 and §59a say little

* **`ensure`** creates, changes or wakes (there is no `activate`, AD-023). It first runs
  `RuntimeSpec::check`, so every provider rejects the same malformed spec with `InvalidSpec`.
* **A blocked runtime is not an error.** A name held by an object that is not ours (the adoption
  guard) is an `Ok(RuntimeStatus)` with an issue `NameConflict` and nothing changed; a missing Secret, a
  crash loop or an image that cannot be pulled are issues of the status too. `RuntimeError` is for calls
  that failed (`Unavailable`), not for a runtime that is unwell.
* **`delete(id)` takes no spec.** The deletion policy of the last `ensure` is on the objects the
  provider made, so a restarted controller can still delete (§59a: "the policy reaches the provider … in
  its neutral spec type"). The outcome says which persistent volumes stayed (`Retain`).
* **`status` of what does not exist is `Phase::Absent`**, not `NotFound`.
* **`RuntimeStatus.replicas`** are the ready replicas of the workloads that step runs (`Role::All` and
  `Role::Worker`), so `split` does not count the front.
* **`Network::front` names the service a workload fronts (AD-059).** A released service has no workload of its own. The default channel's revision `<service>-r<n>` sets `front` to `<service>`, so the name callers know reaches its pods. `endpoint(<service>)` answers for the revision that fronts it. A provider renders the name as one object of the service, not of the revision. Absent unless set, and not in the digest.
* **`watch` is a hint** ("a notification is never the truth"): ids of runtimes whose state changed since
  the stream was taken, at most once, possibly also for runtimes the caller does not care about. The
  controller still reconciles on a timer and reads `status`.
* **`StoreProvisioner::ensure`** returns the Secret key that holds the connection string
  (`StoreStatus.connection`) and a `StoreState` (`SecretReferenced`, `ClusterReady`, `ClusterNotReady`).
  A cluster kind on a backend without CloudNativePG is `StoreError::NotInstalled` (the
  `CNPGNotInstalled` condition), not a status. `cnpg_connection("coder")` is `coder-db-app` key `uri`:
  the one definition of that name, used by `aap-domain` for `DATABASE_URL` and by every provisioner.
* **`AgentDirectory::list`** returns every service, listed or not, ordered by scope and name, with the
  flags the registry needs (`a2a_enabled`, `blocked`, the card URL) and the `audience` (D3, AD-028: who may use the
  agent, **as the service states it**, in its order and with its repeats; empty means none, because absent and `[]` are
  the same to a consumer, so the type is a `Vec` like `tags` and not an `Option`; the registry sorts and de-duplicates what
  it publishes, so a directory does not have to); `DirectoryEntry::listed()` is the
  rule of §59a ("A2A enabled, not `Blocked`") in one place. Before its first sync a directory answers
  `NotReady`, never an empty list that looks true.

### Errors

`thiserror` enums (`RuntimeError`, `StoreError`, `DirectoryError`, `ObjectsError`, `AuthError`), each with a class
(`Classify::class() -> ErrorClass`: `Transient`, `Conflict`, `Invalid`, `NotFound`, `Unsupported`,
`Internal`). A caller decides from the class, never from the variant, the way the sibling repository
`another-adam-rs` does with `adam_error::Classify`; the trait is small enough that it is defined here
instead of depending on that repository.

## Kept in the context repository

These sections of this page moved on 2026-12-03 to the private context repository, with the long form of the
architecture:

- `AgentObjects` and `Authenticator` (D4)
- `LeaderElection` (K7a)
- The neutral types
- Feature `testkit`
- Tests
