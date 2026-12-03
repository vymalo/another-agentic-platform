# Run two replicas: What the chart refuses

This page is part of [Run two replicas](../replicas.md).

## What the chart refuses

Each row was run with `helm template`, with `replicas: 2` and one change:

| Change | Exit | The chart says |
|---|---|---|
| `replicaCount: 2` | 1 | `the operator's replica count is `replicas`, not `replicaCount`` |
| `retrySecs: 10` (not below `renewSecs`) | 1 | `leaderElection needs retrySecs < renewSecs < leaseSecs` |
| `leaderElection.leaseSecs: 15.5` (a fraction, as a values file gives it) | 1 | `leaderElection.leaseSecs must be a whole number of seconds, at least 1, got 15.5` |
| `tuning.reconcileTimeoutSecs: 10.5` (a fraction, as a values file gives it) | 1 | `tuning.reconcileTimeoutSecs must be a whole number of at least 1, got 10.5` |
| `renewSecs: 15` (not below `leaseSecs`) | 1 | the same sentence |
| `tuning.reconcileTimeoutSecs: 6` | 1 | `tuning.reconcileTimeoutSecs must be below leaseSecs - renewSecs while replicas > 1: the margin between the renew deadline and the earliest takeover, or a pass could write after losing the lease` |
| `replicas: 0` | 1 | `replicas must be a whole number of at least 1, got 0` |
| `toolProbe.to` and `toolProbe.dns.to` set, at the defaults | 1 | `toolProbe.timeoutSecs (5) does not fit the pass: the pass keeps 5 s for its other steps, so the probe needs tuning.reconcileTimeoutSecs of at least 10, but the pass is 4 s and the controller would give the probe 1 s. With the election on the pass must stay below leaderElection.leaseSecs - leaderElection.renewSecs, so that needs leaderElection.leaseSecs of at least 21 (renewSecs is 10): for example leaseSecs: 21, renewSecs: 10, tuning.reconcileTimeoutSecs: 10. Or lower toolProbe.timeoutSecs.` |

Every refusal prints the location of the template that includes `_validate.tpl`, not the check's — the exact line it prints is in [the agent page](../../../../.agents/docs/guides/operate/replicas.md). The control is the values block above, which renders and passes kubeconform. With one replica, the `leaderElection` keys are not read: `retrySecs: 99` at one replica renders, exit 0. A fraction is refused at any replica count: with more than one it would be written as `15.5` into a `u64` of the operator's file, which `operator run --check` refuses at start, and the chart keeps one rule for the key whether it is written or not. A fraction given with `--set` is a *string* to Helm and is refused for that reason; the shape a values file gives is `--set-json`.
