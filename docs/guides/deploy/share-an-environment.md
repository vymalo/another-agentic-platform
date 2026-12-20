# Share one pod environment between agents

An `AgentEnvironment` holds the image, resources, cache, volumes and audience tokens of an agent's pods. You write it once and many agents can use it.

The object is served now. The `environmentRef` field of an `AgentConfig` that names it is not served yet, so no agent reads the object today.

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

## Know the limits

- At most 16 volumes and 8 audience tokens.
- Volume and token names are unique together.
- Every mount path starts with `/`.

The [`AgentEnvironment` reference](../../reference/crds/AgentEnvironment.md) lists every field.
