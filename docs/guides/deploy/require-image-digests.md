# Require image digests

A `SecurityProfile` sets the pod's security context once for several agents. This page covers the object. The `securityRef` field that names it on an `AgentConfig` is not built yet.

## Write the profile

```yaml
apiVersion: agents.vymalo.com/v1alpha1
kind: SecurityProfile
metadata:
  name: strict
spec:
  title: Strict
  runAsUser: 10001
  images:
    requireDigest: true
```

## What is fixed

The operator already runs every agent as a non-root user, with no capability, no privilege and no host access. The profile can restate these at their safe value. It cannot loosen them: the API server refuses `privileged: true`, `hostNetwork: true`, `capabilities.add` and the like.

`networking.defaultEgress: deny` is also refused. Egress allow-lists do not exist yet, so the profile would promise what the cluster does not do.

## Require digests

With `images.requireDigest: true`, an agent whose image has no `@sha256:` digest is `ConfigInvalid`. The message names the profile and the image. This covers the agent image and the sidecars the operator renders from the config.

See [the `SecurityProfile` reference](../../reference/crds/SecurityProfile.md).
