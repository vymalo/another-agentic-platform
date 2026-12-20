# Give several agents the same audience

An `AccessPolicy` is an audience list that several agents share. An `AgentService` names one with `spec.authorization.policyRef`, in the same namespace, and leaves `access.audience` out.

## Write the policy

```yaml
apiVersion: agents.vymalo.com/v1alpha1
kind: AccessPolicy
metadata:
  name: engineering-agents
spec:
  title: Engineering agents
  audience:
    - agent.use:coder
    - agent.use:reviewer
```

The values follow the rules of `access.audience` on an `AgentService`:

- at most 32 values, each 1 to 64 visible ASCII characters;
- `*` admits everyone, and only alone.

## What it does

The registry lists an agent that names a policy with the policy's audience. An edit reaches the registry within its `max-age`. No pod rolls.

The policy grants nothing. Keycloak decides who holds an `agent.use:` role (AD-032), and the orchestrator enforces the audience.

## It fails closed

An agent that names a missing policy has an empty audience, and the agent is `Blocked` with a message that names the policy. An empty audience means administrators only. An agent cannot set both a policy and `access.audience`. The status of the policy lists the agents that use it in `usedBy`.

See [the `AccessPolicy` reference](../../reference/crds/AccessPolicy.md).
