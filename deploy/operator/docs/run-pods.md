# aap-operator (the chart): Run pods

This page is part of [aap-operator (the chart)](../README.md).

## Run pods

A coder can run the commands of a run in **pods of their own** instead of in its own container (adam-rs [#131](https://github.com/vymalo/another-adam-rs/pull/131)): it makes a pod from a template, runs `exec` in it, and deletes it. That needs, besides the coder, a template, an account that may make pods, a quota, a network policy that is **deny by default** with an **egress proxy** as the one way out (D15c, adam-rs's ADR 0042), and a guard that stops the account making any other pod. adam-rs's coder chart renders them; with `runPods.enabled` this chart and the operator do, for an `AgentConfig` that sets `coder.runPods.sizeClass`, and for no other (slices D15a and D15c, [§60a](../../../docs/architecture/README.md), the *D15a built* and *D15c built* notes). Since D15d they also run **the coder's own git in a sidecar that holds no secret** ([below](run-pods-what-the-operator-makes.md#the-git-sandbox-of-the-coders-pod)): a repository's configuration can make git run a program, and that program must not be able to read the coder's token, key and model key.

```mermaid
sequenceDiagram
  participant P as a person or GitOps
  participant O as the operator
  participant K as the API server
  participant G as admission: the chart's policy
  participant W as the coder's worker
  P->>K: AgentConfig with coder.runPods.sizeClass
  O->>K: ConfigMap <service>-run-pods-policy (the guard's parameters)
  O->>K: ServiceAccount, ResourceQuota
  O->>K: the egress proxy (file, account, Deployment, Service, budget, policy), then the run pods' NetworkPolicy (deny by default)
  O->>K: RoleBinding <service>-run-pods (the right to make pods), then the Service and the workers (with the git sandbox sidecar, and the token as a volume of the coder container alone)
  W->>K: create a pod from the template, as the account
  K->>G: the 9 rules, with the account's parameters
  G-->>K: admitted, or refused with the message of the rule it breaks
  P->>K: the config stops asking, or the service is deleted
  O->>K: delete the RoleBinding first, then the run pods
  O->>K: apply the workers without the account (and null both names it has for it)
  O->>K: delete the quota, then the egress proxy and its policy (the run pods' policy last of the policies), then the parameters and the template, and the accounts last
```

```mermaid
stateDiagram-v2
  [*] --> NoRunPods: no sizeClass
  NoRunPods --> Guarded: sizeClass set (parameters, account, quota, egress proxy, network policy)
  Guarded --> MayMakePods: the RoleBinding is applied
  MayMakePods --> Removing: sizeClass removed, or the service deleted
  Removing --> NoRunPods: binding and pods gone, workers freed of the account, then the proxy, network policies, quota, parameters, template, accounts gone
  MayMakePods --> Unguarded: a person deletes the parameters
  Unguarded --> MayMakePods: the next reconcile makes them again
```
