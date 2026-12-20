# Roll back by moving a channel

A release channel can point at an `AgentRevision` instead of an `AgentConfig`. The operator then rebuilds that revision from its record. The old config may have changed or be gone.

## Pin a channel to a revision

A channel names exactly one of `configRef` and `revisionRef`. The API server refuses both and neither.

```yaml
spec:
  release:
    defaultChannel: production
    channels:
      production:
        revisionRef:
          name: chat-r2
      staging:
        configRef:
          name: chat-next
```

The name must be `<service>-r<n>` for the same service, in the same namespace. List the choices with `kubectl get agentrevisions`. [Read what a revision was](read-a-revision-snapshot.md) says what a record holds.

## Roll back

1. Find the revision that worked: `kubectl -n agents get agentrevisions`.
2. Edit the channel and put `revisionRef` with that name in place of `configRef`.
3. Apply the service.

The service's own `spec.configRef` must still name an `AgentConfig` that exists. Only the channel no longer needs one.

The channel now serves that revision. The revision you left drains as before, and the activator and the registry card need no change.

## When it is blocked

The service reports `ConfigResolved: False`, and the message names the channel, when:

- the `AgentRevision` does not exist. The operator looks again soon;
- it records another service;
- its recorded config no longer resolves.

A pinned revision that is not `Reproducible` still runs. It runs the recorded config under the settings of today, so its digest, and so its number, can differ from the old one.

The operator never deletes a revision a channel names, whatever `revisions.keep` says.
