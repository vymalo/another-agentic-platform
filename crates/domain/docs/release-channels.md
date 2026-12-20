# Release channels in aap-domain

R2 and the first part of R3 of AD-059 (§10a) are the pure resolver. It reads the channels, resolves what they point at, says which revisions are live, and gives each one its workload. It writes no status and applies nothing.

```mermaid
sequenceDiagram
    participant C as Controller (R3b, R4)
    participant D as resolve_release
    participant R as resolve
    C->>D: service, the configs the channels name, status.revisions as it was
    loop each channel
        D->>R: the service with that channel's configRef
        R-->>D: ResolvedAgent and its digest, or issues
    end
    loop each revision
        D->>R: the same config, as the service named service-r(n)
        R-->>D: the revision's workload, or issues
    end
    D-->>C: ReleasePlan (live revisions and their channels), or every issue
```

```mermaid
stateDiagram-v2
    [*] --> Known: the digest is in status.revisions
    [*] --> New: the digest is not
    Known --> Live: keeps its number
    New --> Live: takes the highest number plus one
    Live --> [*]: a channel points at it
```

* A channel is judged as a service of its own config, so a channel that does not resolve says why, by channel name.
* Two channels on one digest are one revision. A digest the service has run keeps its number, so a rollback gets the old name back.
* A number is never given twice: a new digest takes one more than the highest `status.revisions` holds. A previous name that is not `<service>-r<n>`, or a number that cannot grow, blocks the release instead.
* Any issue blocks the whole release. A channel that did not resolve must not leave the others to run alone.
* A new digest takes its number in the order of its first channel's name: `production` is `r1`, `staging` `r2`, whatever their digests.
* `LiveRevision.workload` is the config resolved as the service `<service>-r<n>`, so no two revisions share a workload, file set, volume or Service. Its `store_id` and `store` stay the service's: one run ledger, one CNPG database.
* Its `digest` stamps the revision's pods. `LiveRevision.digest` is the one under the service's own name, which `status.revisions` keeps.
* A service with `spec.release` has a name of at most 40 characters, not 52: `<name>-r<n>`, with `n` up to ten digits, must fit 52. `validate` and `resolve_release` (`ReleaseIssue::NameTooLong`) refuse a longer name, and say why.
* Not here: `readyReplicas`; the controller writes `status.revisions` (R4a) and retires drained revisions (R4b). Routing a channel is R5. The controller calls this and applies one workload per live revision (R3b, `crates/controller/src/revisions.rs`).
