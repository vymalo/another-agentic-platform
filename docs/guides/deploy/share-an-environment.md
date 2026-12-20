# Share one pod environment between agents

An `AgentEnvironment` holds the image, resources, cache, volumes and audience tokens of an agent's pods. You write it once and many agents can use it.

An `AgentConfig` names it with `spec.environmentRef`, in the same namespace, and leaves `spec.environment` empty. The operator reads the object as if the config had written it inline: the same pods and the same digest.

## Write the environment

```yaml
apiVersion: agents.vymalo.com/v1alpha1
kind: AgentEnvironment
metadata:
  name: coder-pods
spec:
  image:
    ref: ghcr.io/example/agent:1.0.0
  volumes:
    - name: work
      scope: agent
      mountPath: /work
      source:
        persistent:
          size: 20Gi
```

The spec has the fields of `spec.environment` of an `AgentConfig`, and nothing more. It holds no secret. A full example is [`examples/environment.yaml`](../../../examples/environment.yaml).

## Use it

```yaml
spec:
  environmentRef:
    name: coder-pods
```

If the object is missing, the agent is `Blocked` and the message names it. An edit of the object rolls every agent that uses it. The object's status lists them in `usedBy`.

## Know the limits

- At most 16 volumes and 8 audience tokens.
- Volume and token names are unique together.
- Every mount path starts with `/`.

The [`AgentEnvironment` reference](../../reference/crds/AgentEnvironment.md) lists every field.
