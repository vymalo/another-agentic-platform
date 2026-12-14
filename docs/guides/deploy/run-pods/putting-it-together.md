# Turn on run pods: Putting it together

This page is part of [Turn on run pods](../run-pods.md).

## Putting it together

With the operator, the Platform API and run pods on, the three value blocks are three files, or one merged file. Keep one `watchNamespaces`: a list in a later file replaces an earlier one.

```sh
helm upgrade --install aap-operator deploy/operator --namespace aap-system \
  -f values.yaml -f api.values.yaml -f run-pods.values.yaml --wait
```

`values.yaml` is [the install page's](../install.md#the-values), `api.values.yaml` is [the Platform API page's](../platform-api.md#the-values), and `run-pods.values.yaml` is the block above, `workVolume` included. The API pod is not ready until it can fetch the issuer's keys, so `--wait` fails if the issuer is not reachable ([the Platform API page](../platform-api/the-workload-listener-and-its-certificates.md#the-api-pod-is-not-ready-until-it-can-reach-the-issuer)). This combination was rendered with `helm template`, checked with kubeconform, and its API file was read by `api --check`: see the proof below, and [What was walked](check-a-cluster.md#what-was-walked).

::: in-depth What the operator makes for an agent

The chart makes these once: the settings `ConfigMap` the operator reads (in the release's namespace), the `PriorityClass` (unless you name one), the admission policy and its binding over every watched namespace, and the `Role` run pods use (one in each watched namespace). For each agent that sets `sizeClass`, the operator makes the rest. The egress proxy's `PodDisruptionBudget` exists only when `egressProxy.replicas` is above 1.

```mermaid
sequenceDiagram
  participant P as You
  participant O as The operator
  participant K as API server
  participant W as The coder's worker
  participant G as Admission policy
  P->>K: AgentConfig with coder.runPods.sizeClass
  O->>K: the policy's parameters, the account, the quota
  O->>K: the egress proxy, then the run pods' NetworkPolicy
  O->>K: the RoleBinding that lets the account make pods, last
  O->>K: the workers, with the git sandbox sidecar
  W->>K: create a pod from the template, as the account
  K->>G: check the rules against the account's parameters
  G-->>K: admitted, or refused with the message of the rule broken
  P->>K: remove sizeClass
  O->>K: delete the RoleBinding, then the run pods
  O->>K: apply the workers without the account, and null both names it has for it
  O->>K: delete the quota, then the egress proxy, then the run pods' NetworkPolicy
  O->>K: delete the parameters and the template ConfigMaps, the accounts last
```

Deleting the service takes a shorter path. The operator revokes the binding and the run pods, then clears the quota, proxy, policy and parameters (the template goes with the service's other objects), and the accounts go. Only then are the StatefulSets and Deployments deleted. There is no step that re-applies the workers without the account, so for a moment the accounts are gone while the workloads still name them.

The order matters. The operator makes the parameters before the right to make pods, and removes the right first. The accounts go last, so that an interrupted pass still finds one and comes back. The proxy goes before the run pods' policy, so a pod made just before the binding went is cut off before it is ever unpoliced ([`provider.rs`](../../../../crates/runtime-kubernetes/src/provider.rs)). The operator itself holds `bind` on that one `Role` and no right to make a pod, `exec` or read a Secret. It can bind the `Role` to any account in the namespace ([What a person must know](../../../../deploy/operator/docs/run-pods-what-a-person-must-know.md#what-a-person-must-know), items 1 to 4, say what follows from that).

### The lifecycle of a coder with run pods

```mermaid
stateDiagram-v2
  [*] --> NoRunPods
  NoRunPods --> Guarded: sizeClass set, parameters, account, quota, proxy and policy applied
  Guarded --> MayMakePods: the RoleBinding is applied
  MayMakePods --> Unguarded: a person deletes the parameters
  Unguarded --> MayMakePods: the next reconcile makes them again
  MayMakePods --> Revoking: sizeClass removed, or the service deleted
  Revoking --> Detaching: sizeClass removed only, binding and run pods deleted
  Detaching --> Clearing: sizeClass removed only, workers applied without the account
  Revoking --> Clearing: service deleted, binding and run pods deleted
  Clearing --> NoRunPods: quota, proxy, policy, parameters, template and accounts gone
```

While `Unguarded`, the account can make any pod: the policy's binding allows a pod whose parameters are missing, because denying would refuse every pod in a namespace that has no agent with run pods. A person who can delete ConfigMaps in the namespace can do that, until the next reconcile ([What a person must know](../../../../deploy/operator/docs/run-pods-what-a-person-must-know.md#what-a-person-must-know), items 2 and 3).

**Turning `runPods.enabled` off clears nothing.** Without the settings the operator does not look for the objects, so a coder keeps its run-pod objects and its right to make pods until `coder.runPods` is removed from its `AgentConfig`, or the agent is deleted. Remove `coder.runPods` from the configs first, wait for the objects to go, then turn the value off.

:::
::: in-depth A run pod, from request to deletion

```mermaid
sequenceDiagram
  participant W as The coder's worker
  participant K as API server
  participant L as Kubelet
  participant R as Run pod
  participant X as Egress proxy
  W->>K: create the pod
  K-->>W: 403 exceeded quota, if the priority class is full
  W->>W: wait for a slot, up to waitSecs
  K->>L: admitted and counted, schedule it
  L->>R: start it, ready within readyTimeoutSecs
  W->>R: exec a command
  R->>X: CONNECT host:443 through HTTPS_PROXY
  X-->>R: tunnel to an allowed host, 403 to any other
  W->>K: delete the pod, after idleSecs with no command, or when the run ends
```

```mermaid
stateDiagram-v2
  [*] --> Requested
  Requested --> Refused: a rule of the policy is broken
  Requested --> Waiting: the priority class's quota is full, 403
  Waiting --> Requested: a slot is free
  Requested --> Starting: admitted and counted
  Starting --> Running: ready, a command is exec'd
  Running --> Running: the next command
  Running --> Deleted: idleSecs pass with no command, or the run ends
  Refused --> [*]
  Deleted --> [*]
```

The files stay on the volume when the pod goes. A pod that no command used for `idleSecs` is deleted; `0` keeps it until its run ends.

:::
::: in-depth The egress proxy

A run pod reaches the internet through one proxy, or not at all. The network policy of a run pod has no ingress and only three egress targets: DNS, the proxy's pods on port 3128, and `runPods.networkPolicy.extraEgress`. There is no switch to turn it off: `runPods.networkPolicy.enabled: false` is refused.

The operator makes one proxy per agent with run pods: a `Deployment`, `Service`, `ServiceAccount`, `PodDisruptionBudget`, `NetworkPolicy` and a `ConfigMap` that holds the allow-list. The template sets `HTTPS_PROXY`, `HTTP_PROXY` and `NO_PROXY`. The proxy accepts `CONNECT host:443` to the hosts you allow, resolves the name itself, and connects to public IPv4 addresses only.

**The allow-list is the deployment's.** `runPods.egressProxy.allow` holds the defaults (npm, PyPI, crates.io, Go, GitHub, pub.dev). `extraAllow` adds yours and survives a change of the defaults. An `AgentConfig` cannot extend either list. `example.com` is that host, and `.example.com` is every subdomain of it and not the apex. A bare suffix such as `.com` is refused. A model gateway outside the cluster that run pods call goes in `extraAllow`. An in-cluster target the proxy cannot serve goes in `networkPolicy.extraEgress`, with its host in `egressProxy.extraNoProxy`. A rule there **must name at least one `to`**, and its `ipBlock` may not be a `/0`: Kubernetes reads a rule with no `to` as every destination, which is what this policy exists to prevent. The operator refuses both in its configuration file; the chart does not check them yet, so a rule that was already there still renders and the operator then exits 78 at start — narrow or remove it before upgrading. A rule without `ports` opens every port to its peers, and `namespaceSelector: {}` still selects every namespace (a card of its own, ANR-1355). **A key a rule does not have, at any level, is refused rather than dropped** (ANR-1356). The chart does not check unknown keys either, so a rule with a stray key that used to start now makes the operator exit 78: fix it before upgrading.

**The proxy runs the agent's own coder image, and that image must contain `adam-egress`** (adam-rs `ff10395` or later). With an older image the proxy's pod cannot start, and a run pod reaches nothing. The operator cannot tell, because an image tag has no order, so it does not refuse. The proxy is not a workload of the service, so a proxy that does not start does not make the service `Failed`. Look at it directly:

```sh
kubectl -n <namespace> get pods -l app.kubernetes.io/component=egress-proxy
```

:::
## The git sandbox

With run pods, the coder's pod gets a second container, `git-sandbox`, and the coder sends its local `git` commands to it over a Unix socket. A repository's own configuration can name a program for git to run (a `filter` or an `fsmonitor`), and the run writes those repositories. In the sandbox that program can read none of the coder's token, key or model key. The sandbox has no Secret, no service-account token, a read-only root file system and a `/tmp` of its own. The coder container alone mounts the account's token. Commands that carry a credential (`fetch`, `push`, `ls-remote`) stay in the coder.

`runPods.gitSandbox.resources`, `.tmpSize` and `.maxCommands` tune it. A memory limit is required, `tmpSize` must be above zero, and there is no switch: it is on with run pods.

**The agent's image must contain `adam-git-sandbox`** (adam-rs `05cda7f` or later). With an older one the sidecar cannot start, and neither does the coder's pod: its startup probe never passes. This failure is loud (`Init:0/2`, the service never `Ready`), and the operator still does not refuse it.

## The sandboxed runtime

A run pod shares the node's kernel unless a `RuntimeClass` puts a kernel in user space between them. Name one with `runPods.runtimeClassName`. Empty (the default), no trace of it is rendered.

**You make the `RuntimeClass`. The chart never does.** The operator has no right on the kind. gVisor's handler is `runsc`, not `runsc-kvm`, because the nodes are virtual machines ([AD-052](../../../architecture/09-architecture-decisions.md), decisions 4 and 5):

```yaml
apiVersion: node.k8s.io/v1
kind: RuntimeClass
metadata:
  name: gvisor
handler: runsc
scheduling:
  nodeSelector:
    example.com/sandbox: gvisor   # the label you put on the nodes that have runsc
overhead:
  podFixed:                       # the sandbox's own memory and CPU; set both from your own measure
    memory: 64Mi
    cpu: 100m
```

On a cluster where only some nodes have `runsc`, set `scheduling.nodeSelector`. Without it, Kubernetes assumes every node supports the class, and a run pod can land on a node that does not. A pod whose class the node cannot run ends in the `Failed` phase. `overhead` makes the quota count the sandbox's own memory.

Once named, the class is **required**: the admission policy refuses a run pod of the agent's account that names another class, or none. A class the cluster does not have is a pod that never starts, and the operator cannot tell that from a bad image tag. A size class may name its own: `runPodClasses.<name>.runtimeClassName` replaces the deployment's for the pods of that class.

`agent.runtimeClassName` is the same setting for the agents' own pods. **Leave it empty.** The owner's order is run pods first. The agents' pods follow only after a run pod has started under `runsc` on a real node ([AD-052](../../../architecture/09-architecture-decisions.md), amended 2026-11-24). **A real node** is one where runsc starts without `ignore-cgroups` and the [limits canary](check-a-cluster.md#the-limits-canary) shows an over-limit pod `OOMKilled`. The k3d run below does not count (owner, 2026-12-14).

### What gVisor measured

The record is [§59c, row K14](../../../architecture/README.md) and the paragraph after the K14a table, *Measured 2026-11-26 in a local k3d cluster*, with [AD-052](../../../architecture/09-architecture-decisions.md). Its words, which this page does not improve on:

- The shim was told `ignore-cgroups = "true"` in a file containerd names in the runtime's options. In the record: "that is how runsc starts at all on this node ... this log does not show a start without it". K14b measured, on a kind node, that runsc's device cgroup is refused (`configuring device cgroup: loading device filter: operation not permitted`) and the pod never starts.
- With that setting, a run pod made from the operator's own template, as the agent's service account, "was admitted by the policy and ran".
- **"So a run pod's memory and CPU limits are not enforced under this runsc configuration, and the sandbox start on a container node is not production-equivalent."** A pod with `limits.memory: 64Mi` held 256 MiB and completed under runsc, and was `OOMKilled` under runc. A loop under `limits.cpu: 100m` ran as fast as with 2 CPUs under runsc.
- On that setup `hostUsers: false` beside the class did not start. The runc control failed there too, so a real node is untested. Keep both settings. A start failure on a real node is the signal to act (owner, 2026-12-14).

The node was a container on a rootless Docker. The run was on one machine, and the workflow `gvisor-k3d` also ran on a hosted runner (PR #112, run 45889453084, kernel 7.0.0-1020-azure), with the same results for the start, the admission cases and the limits.

**Read this before you rely on it.** On a node where runsc needs `ignore-cgroups`, the quota's `limits.memory` and the template's limits do not protect you from a run pod. Whether limits are enforced on a node where runsc can use the cgroups is unverified. Run the [limits canary](check-a-cluster.md#the-limits-canary) before you name a class.

## What the chart refuses

Five refusals on the values above, each run with `helm template`:

| Change | The chart says |
|---|---|
| `egressProxy.extraAllow: [".com"]` | `entry ".com" is a bare suffix, which would allow every host of a top-level domain` |
| `gitSandbox.resources.limits` removed | `runPods.gitSandbox.resources.limits.memory is required` |
| `runPods.networkPolicy.enabled: false` | `runPods.networkPolicy.enabled is no longer a choice` |
| `runtimeClassName: Not_A_Name` | `must be the name of a RuntimeClass (a DNS subdomain) or empty` |
| a size class with no `limits.cpu` | `runPodClasses.standard.limits.cpu is required (AD-061)` |
