# Turn on run pods: Check a cluster

This page is part of [Turn on run pods](../run-pods.md).

## Check a cluster

After an agent with run pods is `Ready`:

```sh
cargo xtask cluster run-pods-admission <agent-namespace> <service>

# the operator's account lives in the release namespace (here aap-system) and is aap-operator, whatever the release is called
op=system:serviceaccount:<release-namespace>:aap-operator   # the chart sets fullnameOverride: aap-operator; if you changed it, use yours
# find it with: kubectl -n <release-namespace> get serviceaccount
kubectl auth can-i create statefulsets --as $op -n <agent-namespace>   # yes: the control, so the next answer can mean something
kubectl auth can-i create pods         --as $op -n <agent-namespace>   # no
kubectl auth can-i create pods         --as system:serviceaccount:<agent-namespace>:<service> -n <agent-namespace>   # yes
kubectl auth can-i get secrets         --as system:serviceaccount:<agent-namespace>:<service> -n <agent-namespace>   # no
```

The job asks the real policy with `--dry-run=server`, as the agent's account. It checks that the pod the coder would build is admitted and that each mutation is refused with its rule's message. It creates nothing that stays. If the cluster has no `RuntimeClass runc`, it makes one (cluster-scoped) and removes it on exit. Without that class, the API server's own admission would answer before the policy does. It needs `kubectl`, and a user who may impersonate service accounts.

### The limits canary

Before you set `runPods.runtimeClassName`, ask the node whether the class enforces memory limits:

```sh
cargo xtask cluster limits-canary <namespace> <runtime-class>
```

It makes two pods in the namespace, each with `limits.memory: 64Mi` and a program that holds 256 MiB. The control pod uses the node's own runtime and must be `OOMKilled`. If it is not, the job exits 2, because the cluster cannot show a limit at work. The pod under your class must be `OOMKilled` too. If it completes, the job exits 1. Limits are not enforced under that class on this node, so you do not name it. It deletes both pods on exit. It has run on a kind node, with the node's own runtime as the class. It has not run under `runsc`.

### The real-node run

Two things stay for a node you control. They need a cluster, so they are open until one exists.

- **The handler and the node setting.** Use `runsc`, as AD-052 does, and do not name the platform in the chart: the `RuntimeClass` is yours. The Talos gVisor extension has the handlers `runsc` and `runsc-kvm`, and `runsc-kvm` needs nested virtualization or bare metal. It also needs `user.max_user_namespaces: "11255"`, and the README warns that this turns off a setting of the kernel self-protection project's list. The owner accepts that trade on the nodes that run run pods, and on no others. The gVisor production guide says that in a virtual machine you use the systrap platform. Whether the Talos build you run has systrap as its default is unverified.
- **The pass line.** One measurement, with the line set before the run. A build is no more than twice as slow as under runc. `exec` and the pod volume work. The canary passes. The twofold figure is a guess, and the owner may change it. No published gVisor overhead figure for I/O-heavy builds was found, so none is cited.

## What proves it

| CI job | Workflow | What it runs |
|---|---|---|
| `run-pods-e2e` | [`operator-image.yml`](../../../../.github/workflows/operator-image.yml) | Installs the chart in kind twice, without run pods and then with them. Runs the real coder, pinned by tag and digest. Shows the run pod, the quota, the network policy, the proxy, the git sandbox, `cargo xtask cluster run-pods-admission` in the cluster, and a deleted service leaving nothing. `push` does **not** need it |
| `gvisor-k3d` | [`gvisor-k3d.yml`](../../../../.github/workflows/gvisor-k3d.yml) | A run pod of the operator's template under `runsc` in a k3d cluster, the admission cases, and the limits measure. A workflow of its own, **not** a required check, and `push` does not need it. It runs on a pull request only when its files or the chart templates change, and on demand |

Where the chart is concerned, `cargo xtask chart render-checks` holds the objects, the operator's `Role` rule by rule, and every refusal above, each broken on purpose.

*The run this page was checked against, with its ids, is recorded in [the agent page](../../../../.agents/docs/guides/deploy/run-pods.md).*

### What was walked

On 2026-11-27, on a throwaway kind cluster (Kubernetes v1.35.8), the operator chart was upgraded with the values above. The real API server accepted the `ValidatingAdmissionPolicy`, its binding and the `PriorityClass`, the new operator pods became ready, and a `Role` for run pods appeared in the watched namespace. No `RuntimeClass` object was rendered. A second walk, on a fresh kind cluster, ran the combined `helm upgrade` of the install, Platform API and run pods values: the operator pods and the run pods objects came up, and the release ended `failed` only because the API's placeholder issuer left the API pod unready (see the Platform API page). The corrected `can-i` pair gave `create statefulsets` yes and `create pods` no for the operator's account in an agent namespace. The older form of the check, with the account named in the agent namespace, answered `no` for both, so it could not fail. No coder ran, so no run pod was made. The cluster was deleted afterwards. With the Platform API on and a `workVolume`, the API's `--check` accepted the rendered file, which then lists the size class.

### What is unverified

- **The sandbox on a real node.** The sandbox start is proven on a container node only, with `ignore-cgroups` and unenforced limits. A real node, nodes with gVisor installed (for example by a node distribution's extension), and the cost of a real build under runsc are unproven. A real node is one that passes [the limits canary](#the-limits-canary) with runsc started without `ignore-cgroups`.
- **The agent's pods under the class.** The coder's own pod with its git sandbox, projected token, egress proxy and store's connections under `runsc` is unverified (slice K14d). That is why `agent.runtimeClassName` stays empty.
- **`hostUsers: false` beside the class.** Untested on a real node.
- **Kubernetes 1.37.** The match-condition `params` were verified on v1.35.8 only; `run-pods-e2e` on v1.37.0 is unverified until CI has run it.
- **Tools other than `curl` and `npm` through the proxy.** git, cargo, pip and go are documented to read the proxy variables and are not tried.
- **Pod Security admission, and an agent whose image lacks `adam-egress` or `adam-git-sandbox`.**
- **What the proxy does not cover.** Domain fronting, what an allowed host accepts, DNS as a channel, and the proxy's lack of authentication (its policy says who may reach it).
- **A CNI that does not enforce `NetworkPolicy`.** `run-pods-e2e` requires kindnet to refuse. Yours may not.
