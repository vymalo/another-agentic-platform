# Turn on run pods

A coder can run the commands of a run (`run_command`, `run_checks`) in a pod of their own, instead of in its own container. The coder holds the model key and the GitHub App's private key. A repository's commands should not be able to read them. With run pods on, each run's commands go to a pod that sees only its own run.

Run pods are **off by default**. With `runPods.enabled: false`, nothing of them is rendered or checked, and an `AgentConfig` that asks for them is `ConfigInvalid`, saying the operator has no run pods. This page turns them on.

Install the operator first: [Install the CRDs and the operator](install.md).

## What you need first

- **Kubernetes 1.37 or later**, which is the platform's floor (AD-067) and the chart's own `kubeVersion` (`>=1.37.0-0`). The guard is a `ValidatingAdmissionPolicy`, which is GA from 1.30. It uses `params` in a match condition, which is proven on v1.35.8 (the record is in [the agent page](../../../.agents/docs/guides/deploy/run-pods.md)); that it works on 1.37 is **unverified until CI has run `run-pods-e2e` on v1.37.0** ([What a person must know](../../../deploy/operator/docs/run-pods-what-a-person-must-know.md#what-a-person-must-know)).
- **A CNI that enforces `NetworkPolicy`.** The run pods' network is deny by default, and a policy is only as real as the plugin behind it. On a cluster whose CNI does not enforce it, you get the proxy and no deny.
- **A coder image that carries `adam-egress` and `adam-git-sandbox`.** See the next two sections. The chart's `defaultAgentImage` (`sha-1138537`) has both. An image you pin yourself must have them.
- **With the Platform API on:** `api.config.defaults.coder.workVolume`, because run pods mount the coder's work volume. The chart refuses the render without it. The snippet is in the next section.

## The values

```yaml
runPods:
  enabled: true
  runtimeClassName: gvisor        # optional: the sandbox, see below
  quota:
    pods: 4                       # run pods at once, counted against the priority class
    limitsMemory: 8Gi
  egressProxy:
    replicas: 2
    extraAllow:                   # hosts a run pod may reach, besides the defaults
      - models.example
  gitSandbox:
    resources:
      limits:
        memory: 1Gi               # required
    maxCommands: 64
runPodClasses:                    # the size classes an agent picks by name
  standard:
    requests: { cpu: 250m, memory: 512Mi, ephemeral-storage: 1Gi }
    limits:   { cpu: "2",  memory: 2Gi,   ephemeral-storage: 4Gi }
api:                              # only with the Platform API on: required then
  config:
    defaults:
      coder:
        workVolume: { name: work, scope: agent, mountPath: /work, source: { persistent: { size: 20Gi, perReplica: true } } }
```

If the Platform API is off, drop the `api:` block. If it is on and the block is missing, the chart refuses the render (`api.config.defaults.coder.workVolume is required while runPods.enabled`).

**The quota is shared.** The quota is a `ResourceQuota` scoped to a priority class, not to an agent or a size class. Every agent in a namespace has the same priority class, so two agents in one namespace share the tighter of their quotas, and the `403 exceeded quota` a coder sees is counted against that class, not against the size class it picked. One namespace per coder keeps them apart.

Apply it with the operator's values (and the API's, if it is on):

```sh
helm upgrade --install aap-operator deploy/operator --namespace aap-system -f values.yaml -f run-pods.values.yaml --wait
```

The upgrade changes the operator's configuration file, so it **rolls the operator pods**.

The values not shown (the run image, the idle and ready timeouts, node placement, `nodeType`, `repositoryImages`) keep their defaults. They are in the chart's [Run pods](../../../deploy/operator/docs/run-pods.md#run-pods) section and in [`values.yaml`](../../../deploy/operator/values.yaml). The run image is pinned by tag and digest, and `latest` is refused.

`runPods.repositoryImages.allowedPrefixes` lets a repository's own `devcontainer.json` name the image of its run pod. It is empty by default. Name prefixes such as `ghcr.io/acme/`, and quote them. The coder then offers `use_repository_environment`, and the admission policy admits the run container alone under a prefix.

An agent then asks for them by naming a class. This is a **fragment** of an `AgentConfig`, not a whole one: a coder also needs `binary: adam-agent`, `agent.embedded`, its model, its GitHub settings and the rest. The agent also needs a work volume, and an image from the right adam-rs revision (below). The repository proves `sha-b5d1c7e` in [`run-pods.yaml`](../../../deploy/operator/tests/e2e/run-pods.yaml); read the digest from that file, not from this page.

```yaml
kind: AgentConfig
spec:
  harness:
    type: adam-rs
    adam:
      binary: adam-agent
      agent:
        embedded: {}
      coder:
        runPods:
          sizeClass: standard
  environment:
    image:
      ref: ghcr.io/vymalo/another-adam-rs/coder:sha-1138537@sha256:<digest, from run-pods.yaml>
    volumes:
      - { name: work, scope: agent, mountPath: /work, source: { persistent: { size: 20Gi, perReplica: true } } }
```

An existing coder that gets `runPods` is rolled once: its pod template changes. A coder without run pods does not move by one byte.

## Further sections

These sections are on pages of their own:

- [Putting it together](run-pods/putting-it-together.md#putting-it-together)
- [The git sandbox](run-pods/putting-it-together.md#the-git-sandbox)
- [The sandboxed runtime](run-pods/putting-it-together.md#the-sandboxed-runtime)
- [What the chart refuses](run-pods/putting-it-together.md#what-the-chart-refuses)
- [The CPU guard](run-pods/cpu-guard.md#the-cpu-guard) (needs metrics-server)
- [Check a cluster](run-pods/check-a-cluster.md#check-a-cluster)
- [What proves it](run-pods/check-a-cluster.md#what-proves-it)
