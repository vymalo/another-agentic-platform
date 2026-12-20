# Turn on run pods: The CPU guard

This page is part of [Turn on run pods](../run-pods.md). It is a draft: the values are the owner's to reconcile in an AD.

## The CPU guard

A run pod runs a repository's commands. A hostile dependency can leave a miner behind that burns the pod's CPU with nothing to show for it. The CPU guard finds that pod and, if you ask, stops its run. The coder does the work. This chart only hands the coder its settings and one read right.

The guard is **off by default**. With `runPods.cpuGuard.enabled: false` the chart renders nothing of it. The operator's file has no `cpuGuard` key. No coder gets a `RUN_POD_CPU_GUARD*` variable. The Role of run pods has no new rule. The render does not move by one byte.

## Before you turn it on

1. **Install metrics-server.** The coder reads each pod's CPU from the metrics API (`metrics.k8s.io`), from outside the pod, so a process in the pod cannot fake it. **This chart does not ship metrics-server and the guard needs it.** Without it the coder judges nothing and stops nothing. It counts each read as `unavailable` and logs it once for each pod. Check it with `kubectl top pods -n <agent-namespace>`.
2. **The coder's image must hold the guard** (adam-rs, the revision after its pull request 990). With an older image the variables below are not read, and the guard does nothing. The chart cannot tell which image a coder runs.
3. Run pods must be on (`runPods.enabled: true`). The chart refuses `cpuGuard.enabled` without them.

## The values

```yaml
runPods:
  enabled: true
  cpuGuard:
    enabled: true
    action: flag          # flag first; read the coder's logs; then stop
```

Every value, its default and its bounds. The bounds are adam-rs's own (`deploy/coder/templates/_validate.tpl`; the record is in [the agent page](../../../../.agents/docs/guides/deploy/run-pods.md)). The chart refuses a value outside them when it renders. The coder checks them again when it starts.

| Value | Coder variable | Default | Bounds |
|---|---|---|---|
| `runPods.cpuGuard.enabled` | `RUN_POD_CPU_GUARD` | `false` | `true` or `false` |
| `runPods.cpuGuard.action` | `RUN_POD_CPU_GUARD_ACTION` | `stop` | `flag` or `stop` |
| `runPods.cpuGuard.source` | `RUN_POD_CPU_GUARD_SOURCE` | `metrics-api` | only `metrics-api` |
| `runPods.cpuGuard.sampleSecs` | `RUN_POD_CPU_GUARD_SAMPLE_SECS` | `30` | whole number, 10 to 300 |
| `runPods.cpuGuard.highFraction` | `RUN_POD_CPU_GUARD_HIGH_FRACTION` | `0.8` | number, 0.5 to 1.0 |
| `runPods.cpuGuard.quietSecs` | `RUN_POD_CPU_GUARD_QUIET_SECS` | `300` | whole number, 60 to 3600; with `stop`, at most `sustainedSecs` |
| `runPods.cpuGuard.sustainedSecs` | `RUN_POD_CPU_GUARD_SUSTAINED_SECS` | `600` | whole number, 120 to 7200, at least twice `sampleSecs` |
| `runPods.cpuGuard.warmupSecs` | `RUN_POD_CPU_GUARD_WARMUP_SECS` | `120` | whole number, 0 to 900 |
| `runPods.cpuGuard.warnSecs` | `RUN_POD_CPU_GUARD_WARN_SECS` | `0` (off) | `0`, or a whole number from 600 to 86400 |

The numbers must be numbers, not quoted text. The chart also refuses an unknown key under `cpuGuard`.

The thresholds are the deployment's. An `AgentConfig` cannot lower them. Its `extraEnv` may not name a `RUN_POD_CPU_GUARD*` variable: the operator refuses it, as it does for the other run pod variables.

## What it does

Every `sampleSecs` the coder looks at each ready run pod of its own. A pod is **suspect** while two things hold. Its CPU is at or above `highFraction` of its limit (its request, when it has no limit). No tool has used it for `quietSecs`. The coder **flags** a pod that stays suspect for `sustainedSecs`, with no gap in the samples. A low sample, any tool activity, or metrics that cannot be read start the window again.

A build or a test run is inside a tool call, so it is activity and is never flagged however hot the CPU is. The guard catches detached work and idle runs. It does not catch a miner hidden inside an unending stream of tool calls. The egress proxy is the wall against a mining pool. `warnSecs` (rule R2) is the weak second signal: it only warns and never stops a run.

With `action: flag` the coder logs one `run_pod_flagged` warning and counts it. With `action: stop` it cancels the run first (reason `cpu_guard`), then deletes the pod, and makes no pod for that run again. At the defaults a miner burns about 15 minutes of a pod's limit (5 quiet, 10 sustained) before the coder stops it.

## The one new right

With the guard on, the Role of run pods (`aap-operator-run-pods`, one for each watched namespace) gains one rule and nothing else:

```yaml
- apiGroups: ["metrics.k8s.io"]
  resources: ["pods"]
  verbs: ["get", "list"]
```

It is read only. The operator makes a RoleBinding of the Role for each agent that asks for run pods, as before. With the guard off, the Role is the two rules it was. Check it:

```sh
kubectl auth can-i list pods.metrics.k8s.io --as system:serviceaccount:<agent-namespace>:<service> -n <agent-namespace>   # yes, with the guard on
```

## Turn it on in steps

1. Install metrics-server and check `kubectl top pods`.
2. Set `cpuGuard.enabled: true` with `action: flag` and upgrade. The coders roll once: their variables changed.
3. Read the coder's `run_pod_flagged` lines and the counter `adam_run_pod_cpu_guard_samples_total{result}`. If `unavailable` dominates, metrics-server is the problem, not the guard.
4. When the flags are what you expect, set `action: stop`.

The job `cpuguard-e2e` tests this repository's half on a kind cluster with metrics-server. It checks that the Role gains the one rule only with the guard on. It also checks that a pod over its CPU limit reads at or above `highFraction` through the metrics API, as the coder's account. A red run withholds the image push. The job `cpuguard-coder-e2e` runs the real coder. It flags a run with detached busy loops and no tool in use (`run_pod_flagged`). It does not flag a calm run. adam-rs tests the stop.
