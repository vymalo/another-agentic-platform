# Turn on run pods: Check a cluster

This page is part of [Turn on run pods](../run-pods.md).

## Check a cluster

After an agent with run pods is `Ready`:

```sh
sh deploy/operator/tests/run-pods-admission.sh <agent-namespace> <service>

# the operator's account lives in the release namespace (here aap-system) and is aap-operator, whatever the release is called
op=system:serviceaccount:<release-namespace>:aap-operator   # the chart sets fullnameOverride: aap-operator; if you changed it, use yours
# find it with: kubectl -n <release-namespace> get serviceaccount
kubectl auth can-i create statefulsets --as $op -n <agent-namespace>   # yes: the control, so the next answer can mean something
kubectl auth can-i create pods         --as $op -n <agent-namespace>   # no
kubectl auth can-i create pods         --as system:serviceaccount:<agent-namespace>:<service> -n <agent-namespace>   # yes
kubectl auth can-i get secrets         --as system:serviceaccount:<agent-namespace>:<service> -n <agent-namespace>   # no
```

The script asks the real policy with `--dry-run=server`, as the agent's account. It checks that the pod the coder would build is admitted and that each mutation is refused with its rule's message. It creates nothing that stays: if the cluster has no `RuntimeClass runc`, it makes one (cluster-scoped), because the API server's own admission would otherwise answer before the policy does, and it removes it on exit. It needs `kubectl` and `jq`, and a user who may impersonate service accounts.

## What proves it

| CI job | Workflow | What it runs |
|---|---|---|
| `run-pods-e2e` | [`operator-image.yml`](../../../../.github/workflows/operator-image.yml) | Installs the chart in kind twice, without run pods and then with them. Runs the real coder, pinned by tag and digest. Shows the run pod, the quota, the network policy, the proxy, the git sandbox, `run-pods-admission.sh` in the cluster, and a deleted service leaving nothing. `push` does **not** need it |
| `gvisor-k3d` | [`gvisor-k3d.yml`](../../../../.github/workflows/gvisor-k3d.yml) | A run pod of the operator's template under `runsc` in a k3d cluster, the admission cases, and the limits measure. A workflow of its own, **not** a required check, and `push` does not need it. It runs on a pull request only when its files or the chart templates change, and on demand |

Where the chart is concerned, `render-check.sh` holds the objects, the operator's `Role` rule by rule, and every refusal above, each broken on purpose.

*The run this page was checked against, with its ids, is recorded in [the agent page](../../../../.agents/docs/guides/deploy/run-pods.md).*

### What was walked

On 2026-11-27, on a throwaway kind cluster (Kubernetes v1.35.8), the operator chart was upgraded with the values above. The real API server accepted the `ValidatingAdmissionPolicy`, its binding and the `PriorityClass`, the new operator pods became ready, and a `Role` for run pods appeared in the watched namespace. No `RuntimeClass` object was rendered. A second walk, on a fresh kind cluster, ran the combined `helm upgrade` of the install, Platform API and run pods values: the operator pods and the run pods objects came up, and the release ended `failed` only because the API's placeholder issuer left the API pod unready (see the Platform API page). The corrected `can-i` pair gave `create statefulsets` yes and `create pods` no for the operator's account in an agent namespace. The older form of the check, with the account named in the agent namespace, answered `no` for both, so it could not fail. No coder ran, so no run pod was made. The cluster was deleted afterwards. With the Platform API on and a `workVolume`, the API's `--check` accepted the rendered file, which then lists the size class.

### What is unverified

- **The sandbox on a real node.** The sandbox start is proven on a container node only, with `ignore-cgroups` and unenforced limits. A real node, nodes with gVisor installed (for example by a node distribution's extension), and the cost of a real build under runsc are unproven.
- **The agent's pods under the class.** The coder's own pod with its git sandbox, projected token, egress proxy and store's connections under `runsc` is unverified (slice K14d). That is why `agent.runtimeClassName` stays empty.
- **`hostUsers: false` beside the class.** Untested on a real node.
- **Kubernetes 1.37.** The match-condition `params` were verified on v1.35.8 only; `run-pods-e2e` on v1.37.0 is unverified until CI has run it.
- **Tools other than `curl` and `npm` through the proxy.** git, cargo, pip and go are documented to read the proxy variables and are not tried.
- **Pod Security admission, and an agent whose image lacks `adam-egress` or `adam-git-sandbox`.**
- **What the proxy does not cover.** Domain fronting, what an allowed host accepts, DNS as a channel, and the proxy's lack of authentication (its policy says who may reach it).
- **A CNI that does not enforce `NetworkPolicy`.** `run-pods-e2e` requires kindnet to refuse. Yours may not.
