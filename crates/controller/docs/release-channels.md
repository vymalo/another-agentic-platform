# Release channels

This page explains what the controller does for a service with `spec.release` (AD-059, slices R3b to R4b, and the default channel as the service's workload). It belongs to [aap-controller](../README.md). The drain has its own page: [draining revisions](draining-revisions.md).

A service with `spec.release` gets one more step per pass. `revisions.rs` reads the `AgentConfig` of each channel and what they reference. It calls `aap_domain::resolve_release`. Then it ensures the `workload` of every live revision under the id `<service>-r<n>`. That is `RuntimeProvider::ensure`, with the same server-side apply, owner and field manager as any workload. **A released service has no workload of its own.** The default channel's revision is its workload: its spec sets `network.front` to `<service>`, so a Service `<service>` selects that revision's pods. `spec.configRef` still gives the store and `status.config`, and no workload runs from it.

```mermaid
sequenceDiagram
    participant P as Pass
    participant A as API server
    participant D as resolve_release
    participant R as RuntimeProvider
    P->>A: AgentConfig of each channel, and the objects they reference
    P->>D: configs, externals, status.revisions
    D-->>P: live revisions with their workloads, or every issue
    P->>R: ensure the default channel's revision, as the front of the service name
    loop each other live revision
        P->>R: ensure service-r(n)
    end
    P->>A: status (ConfigResolved False when a channel is blocked)
```

```mermaid
stateDiagram-v2
    [*] --> Planned: every channel resolves
    [*] --> Blocked: a config is missing or a channel does not resolve
    Planned --> Applied: ensure of each live revision (a held number is skipped)
    Applied --> Planned: a channel moves (the old workload stays)
    Blocked --> Planned: the objects are fixed
    Applied --> [*]: the service is deleted (every revision is removed)
```

* A revision's workload goes only with its service, or when the drain controller retires it (R4b, below). A revision whose channel moved on keeps what it has until then.
* A blocked release leaves what runs as it is, like a config that does not resolve. A missing config or referent is looked at again soon.
* `suspend` and a sleeping service hold every revision at zero. The wake is the service's, not a revision's. Every revision gets `<revision>-direct` and admits the activator, because the activator forwards to a revision by name; only the front (`<service>`) goes to the activator while the agent sleeps.
* **The service name follows the default channel.** The Service `<service>` belongs to the service, not to a revision: it is applied by whichever revision is the default, so moving the default channel moves it, and the old default keeps its pods (and its own Service `<service>-r<n>`) while it drains. `status.endpoints` and the idle poll use `<service>`.
* **A service that gains `spec.release`** gives up the workload it ran under its own name: the pass deletes it once (its Service goes and the front makes the name again). Dropping `spec.release` is not handled: the revisions' workloads stay, as they did.
* **`status.revisions` remembers the numbers (R4a).** A pass whose release resolved writes one entry per revision, newest first. A live revision is `Current`; one that left the live set stays `Draining`. It writes no `epochs` or `openRuns` (deprecated, R4b). A blocked pass carries the field over. It is slow state (AD-016). **`status.channels` (R5b)** is written in the same pass, channel to revision name, for the activator; dropping `spec.release` clears it. For a number it does not hold, `RuntimeProvider::applied_digest` decides: a workload that runs another digest holds the number.
* **The drain controller (R4b).** It retires a `Draining` revision on a positive `Drained` from `RevisionActivity` and keeps one ready replica until then. `drain.enabled` turns it on. How it works: [draining revisions](draining-revisions.md).
* Deleting the service removes every revision, whether or not the release resolves. It takes the names in `status.revisions`, the live ones, and those `RuntimeProvider::revision_ids` lists (workloads and volume claims have no owner reference), never another service's. Each goes through `delete`, so the deletion policy decides its volumes.
* Tests: `revisions.rs` (unit) and `tests/reconcile.rs`, from `each_live_revision_gets_its_own_workload_and_the_service_has_none` down.
