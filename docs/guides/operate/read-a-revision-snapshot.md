# Read what a revision was

A service that has `spec.release` gets one `AgentRevision` for each revision the operator numbers. The object is a record of what that revision ran. You never write one.

## List and read them

```sh
kubectl -n agents get agentrevisions
kubectl -n agents get agentrevision chat-r3 -o yaml
```

The name is the service and the revision number: `chat-r3`. The spec holds the config the revision came from, the digests it resolved to, and the config itself with its references read. It holds no Secret value.

The API server refuses an update that changes the service, the number, the source or the resolved digests. It cannot hold the recorded config, because the config has no size bound. The operator never patches a snapshot's spec, and a changed config shows as `Reproducible` `False`.

## Read them with aapctl or the API

```sh
aapctl get revisions chat              # newest first
aapctl get revisions chat chat-r3 -o yaml
```

The Platform API serves them at `GET /v1/agents/{name}/revisions` and `GET /v1/agents/{name}/revisions/{revision}`. Both need `platform:agents.read`. There is no route to write or delete one: the operator owns revisions. A row shows the digest, the image and `Reproducible`. One revision adds the recorded `config`. The phase (`Current`, `Draining`, `Retired`) stays on the agent, in `status.revisions`.

## Can it be rebuilt?

The `Reproducible` condition says whether resolving the recorded config now gives the recorded digest.

| Status | Reason | Meaning |
|---|---|---|
| `True` | `Reproduced` | A rebuild gives the same pods. |
| `False` | `DigestDiffers` | The service or the operator's settings changed since. A rebuild runs the recorded config under them. |
| `False` | `NotResolvable` | The recorded config no longer resolves. The message says why. |

`False` is a fact, not an error. Nothing stops the service.

## How many are kept

The operator keeps the newest 20 for each service. It also keeps every revision a channel names and every revision that is still draining. Set another number with `revisions.keep` in the operator's file, from 1 to 500.

A service without `spec.release` has no revisions and no snapshots. Deleting the service deletes its snapshots.

The operator needs the `AgentRevision` CRD. With an older CRDs chart it logs a warning and makes no snapshot.
