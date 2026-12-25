# aap-operator (the chart): What a person must know

This page is part of [aap-operator (the chart)](../README.md).

## Run pods (continued)

### What a person must know

1. **The operator can `bind` the Role of run pods.** It holds `bind` on that one Role, by name, and nothing of `pods`, `pods/exec` or `roles` beyond it: it cannot make a pod, `exec`, or read a Secret itself (*verified 2026-10-26* on a bare kube-apiserver v1.35.8, with `kubectl auth can-i --as` and by trying). It can bind the Role to **any** account of the namespace, itself included, and so give that account the right to make pods and `exec`. It already makes workloads that run any pod, so this is not a new class of reach, but it is not visible in the verbs a reader of its `Role` sees. The alternative, a `ClusterRole` to make a policy per agent, would let it switch admission off.
2. **The guard fails open for an account whose parameters are gone.** The binding must say `parameterNotFoundAction: Allow`: with `Deny`, a namespace in which no agent has run pods would refuse **every** pod creation in it, the operator's own included (*verified 2026-10-26*). So an account that has the right to make pods and no parameter object is not guarded. The operator makes the parameters before the right and removes the right first; the account's Role has no right on ConfigMaps; but **a person who can delete ConfigMaps in the namespace can delete the guard of an agent** until the next reconcile makes it again.
3. **The run pods of the agents of one namespace share the tighter of their quotas.** A `ResourceQuota` selects by priority class and not by label, so every agent of the namespace has the same class, and each agent's quota counts the pods of all of them. One namespace per coder keeps them apart.
4. **The account may `exec` in any pod of its namespace.** A `Role` cannot name the pods it may `exec` in. It holds no right on Secrets, ConfigMaps or Services, but another agent's pod in the same namespace is within reach. The coder chart's Role has the same reach; the namespace is the boundary.
5. **Turning `runPods.enabled` off does not clear anything.** Without the settings the operator has no right on the account, the quota and the binding, so it does not look for them: an agent that made run pods keeps their objects (and the right to make pods that its binding gives, and the guard's parameters) until the agent is deleted, when its owner reference takes them away. **Remove `coder.runPods` from the configs first**, wait for the objects to go, then turn the value off.
6. **Kubernetes 1.37 or later** (the chart's floor, AD-067) has the v1 admission policy API; the policy uses `params` in a **match condition**, which was *verified 2026-10-26* on v1.35.8 and is **unverified on 1.37 until CI has run `run-pods-e2e` on v1.37.0**. A cluster whose API server refuses the policy fails the install, not an agent.
7. **A GitHub App coder without run pods** is not refused by the operator, and the coder refuses itself. `defaultAgentImage` is `0.41.0`, which includes adam-rs #131. A coder with an App and no run pods exits 78 and says why. You can accept the risk by name (`ALLOW_COMMANDS_NEXT_TO_SECRETS` in the `AgentConfig`'s `extraEnv`). A coder that names an image older than `3f714d0` does not, and the operator does not tell.
8. **A run pod reaches the internet through the proxy or not at all** (D15c, adam-rs ADR 0042). A tool that ignores `HTTPS_PROXY` gets no connection (a timeout, not a leak); plain `http://` is answered `403` by the proxy; `apt` is out (run pods are not root). curl and npm are tried by `run-pods-e2e` (*unverified* until CI has run it); git, cargo, pip and go are documented to read the variables and not tried. **Not covered:** domain fronting (a client can name an allowed host in the `CONNECT` and another in the TLS handshake), what an allowed host accepts (an upload with a credential of the attacker's own), DNS as a channel, and the proxy having no authentication (the policy says who may reach it). **Pods made before the upgrade have no proxy variables** and, under the new policy, no way out, until the idle sweep or the end of their run replaces them (at most `runPods.idleSecs`, 300 by default, after their last command). A cluster whose CNI does not enforce `NetworkPolicy` gets the proxy and no deny.

### Checking a cluster

```sh
# After an agent with run pods is Ready: the pod the coder would build from the operator's template is admitted, and 25 mutations are
# refused with the message of the rule each breaks (it creates nothing: --dry-run=server, as the agent's account; needs kubectl).
cargo xtask cluster run-pods-admission <namespace> <service>
# The operator's account is in the release namespace (`aap-operator` is the chart's fullname there); the agent's is in the agent's.
kubectl auth can-i create pods --as system:serviceaccount:<release-namespace>:aap-operator -n <agent-namespace>   # no
kubectl auth can-i create statefulsets --as system:serviceaccount:<release-namespace>:aap-operator -n <agent-namespace>   # yes: the control that the question is asked
kubectl auth can-i create pods --as system:serviceaccount:<agent-namespace>:<service> -n <agent-namespace>   # yes
kubectl auth can-i get secrets --as system:serviceaccount:<agent-namespace>:<service> -n <agent-namespace>   # no
```

`cargo xtask cluster run-pods-admission` ran against a bare kube-apiserver with no controller, v1.35.8 as a script and v1.37.0 as this job. It judged the objects that this chart and the operator make. The script also judged the coder chart's own policy with the same table.

A bare server cannot show the rest. The kind end-to-end of D15b shows it ([`cargo xtask cluster run-pods-e2e`](../tests/e2e/README.md), the job `run-pods-e2e`):

- A kubelet starts the pod, and the quota counts it.
- The cluster enforces the network policy.
- The coder reads the mounted template and runs a command in the pod.
- The pod sees only its own run.
- A deleted service leaves nothing.

The job `run-pods-e2e` of `operator-image.yml` has run green in CI, *verified* in the jobs' logs:

- run 40435825771 at `0b5a67f` on 2026-10-27
- job 140423711689 of run 45973874969 at `36ca2e0` on 2026-11-27

## The sandboxed runtime (K14a)

A run pod runs the commands of a repository the agent did not write, and an agent's pod holds the secrets and runs our code; both share the node's kernel unless a **`RuntimeClass`** puts a kernel in user space between them and it. AD-052 makes that the deployment's choice, in two settings:

| Value | For | What the chart does |
|---|---|---|
| `runPods.runtimeClassName` | run pods | With `runPods.enabled`, the class goes into the file's `runPods`, so the operator writes it into the template the workers read and into the parameter `runtimeClassName` of each agent's `<service>-run-pods-policy`; the admission policy then **requires** it |
| `agent.runtimeClassName` | every agent's own pod | The operator's configuration file gets `defaults.agentRuntimeClass` (was `AGENT_RUNTIME_CLASS`), the operator writes the class into the pod template of **every** workload (a coder, a folder agent, an `a2a` image, both halves of a `split`), and the class is part of the config digest |

Both are **empty by default, and then not a trace is rendered**: no variable, no key of the settings, no field of a template, no tenth rule of the policy, and the seven golden renders are byte for byte what they were. A name that is not a DNS subdomain is refused at render (`_validate.tpl`) and at start (`operator run`).

**The `RuntimeClass` object is the administrator's** (AD-052 decision 4): this chart never makes one, and the operator holds no right on the kind. Make it yourself, for example with Talos's gVisor extension:

```yaml
apiVersion: node.k8s.io/v1
kind: RuntimeClass
metadata:
  name: gvisor
handler: runsc          # not runsc-kvm: the nodes are virtual machines (AD-052 decision 5)
```

**Named, a class is required.** Once `runPods.runtimeClassName` is set (or a size class names its own: the class's replaces it for that class's pods), a run pod of an agent's account that names another class, or none, is refused by the admission policy, so the sandbox cannot be skipped by whoever holds the account's token. The policy reads the class from the agent's parameter object and falls back to the chart's value, so a chart upgraded before the operator's image **refuses** rather than admits. Naming the agent's class, or the run pods', rolls the pods once: the class is in the digest, as an image is.

**What it does not do.** The **egress proxy's pod** is not under the agent's class. It is infrastructure of the deployment, not the agent's compute. The owner confirmed this on 2026-12-14. Revisit it after K14d has measured network behaviour under `runsc`.

A class the cluster does not have is a pod that never starts. The operator cannot tell that from a bad image tag.

AD-052's decision 3 refuses the image-build modes `Build` and `Engine` with a class. No field carries a mode in this platform (`coder.runPods` is `{ sizeClass }`), so nothing implements it yet. The owner decided on 2026-12-14 to keep the rule and add no placeholder field. A build mode is refused with a class until a measurement says otherwise. The first change that adds a mode must add the admission case with it.

**What needs a cluster:** two things. A kubelet must start a pod under `runsc` at all. The coder's `git-sandbox`, its projected token, its egress proxy and its store must work under it. The admission cases of `cargo xtask cluster run-pods-admission` with a class named are proven. The job asks a real API server, and `cargo xtask cluster run-pods-e2e` runs it in-cluster. **A sandbox start is not proven.** On a throwaway kind cluster, runsc's device cgroup is refused inside a kind node's cgroup namespace. So K14b closed as the admission half, and K14c and K14d carry the sandbox start (AD-052).

## The registry and its token

`operator run` serves the registry only with a token, and the chart follows: **no `registry.tokenSecret.name` and no
`externalSecrets.enabled` means no `registry.token` in the operator's file, no port 8080, no registry Service**, and every service says `Listed: False`,
reason `RegistryDisabled` ([`bin/operator`](../../../bin/operator/README.md)). The token reaches the pod as a file, `/var/run/secrets/aap/registry/token`
(mode 0440, group 65532), never as an environment variable.

On netcup the token is the AWS property **`agent_registry_token`** of `prod/another-agentic/env`: random, at least 32 bytes
(`openssl rand -hex 32`). The system chart (S12) reads the same property as its orchestrator's `AGENT_REGISTRY_TOKEN`, so the two sides
cannot differ. It is **not** the agents' bearer (`AGENT_REGISTRY_AGENT_TOKEN`, a member of each agent's `A2A_BEARER_TOKENS`: the
agent token rule of §59a).
