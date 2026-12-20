# Require image digests

A `SecurityProfile` sets the pod's security context once for several agents. An `AgentConfig` names it with `securityRef`, in the same namespace, and leaves `security` empty. The operator reads the four numbers as if the config had written them: the same pods and the same digest.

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

With `images.requireDigest: true`, an agent whose image has no `@sha256:` digest is `ConfigInvalid`. The message names the profile and the image. This covers the agent image and the run pods' workspace image. It also covers the sidecars the operator renders from the agent image: the git sandbox and the GitHub MCP server.

A missing profile blocks the agent, and the message names it. A profile that restates an invariant at an unsafe value is never read. An edit of the profile rolls every agent that uses it, and its status lists them in `usedBy`.

See [the `SecurityProfile` reference](../../reference/crds/SecurityProfile.md).
