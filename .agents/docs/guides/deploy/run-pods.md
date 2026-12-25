# run pods — evidence

The page for people is [`docs/guides/deploy/run-pods.md`](../../../../docs/guides/deploy/run-pods.md). This page holds the evidence that left it when the docs for people and the docs for agents were split (AD-074), quoted verbatim.

*Verified 2026-11-27* with `gh run view`: `run-pods-e2e` ended in success in run 45922615533 of `operator-image.yml`, on `main` at `1d17e42`, the commit whose tag is `sha-1d17e42`, checked on 2026-11-27. Written down by the project: the run of 2026-10-27 in which a kubelet started the git sandbox and the coder, the sidecar held no token, key or Secret, and `curl` and `npm` went through the proxy (run 40520862547, job 122249371008). `gvisor-k3d` is cited as it is in the workflow's header: *verified 2026-11-26* on a hosted runner in run 45889453084 (PR #112). It was not re-run for this page.

- The \`params\` match condition was *verified 2026-10-26* on Kubernetes v1.35.8 (the design statement is on the page for people).

## Sources for the sandboxed runtime pages (2026-12-14)

- *Verified 2026-12-10*, siderolabs/extensions `container-runtime/gvisor/README.md` on `main`. Handlers: `runsc` and `runsc-kvm`. KVM "requires nested virtualization or bare-metal".
  It needs `user.max_user_namespaces: "11255"`. The README warns that this disables a KSPP best-practice setting. Cited on `check-a-cluster.md`.
- *Verified 2026-12-10*, gvisor.dev "Production guide". Outside GKE Sandbox, use bare metal with the KVM platform for best performance.
  In a virtual machine use systrap, which "will lag behind" KVM. gvisor.dev "Platforms": the ptrace platform is expected to be removed.
- *Verified 2026-12-10*, kubernetes/website `runtime-class.md` on `main`. A missing `RuntimeClass`, or a CRI that cannot run the handler, leaves the pod in the `Failed` phase.
  `scheduling` (node selector, tolerations) and `overhead` exist. With `scheduling` unset, the class is assumed to be supported by every node. Cited on `putting-it-together.md`.
- The limits canary (`cargo xtask cluster limits-canary`) ran on a kind node (Kubernetes 1.37.0) with a class whose handler is `runc`: exit 0. The other ends were written by hand on an API server with no node: completed and evicted, exit codes 1 and 2. It has not run under `runsc`.
  It has not run on a cluster.

## Sources for the CPU guard (2026-12-15)

- *Verified 2026-12-15*, vymalo/another-adam-rs pull request 990 (merged as `b6ff2ba`, stacked on 989). `deploy/coder/templates/_validate.tpl` holds the bounds. `sampleSecs` is 10 to 300. `quietSecs` is 60 to 3600. `sustainedSecs` is 120 to 7200. `warmupSecs` is 0 to 900. `highFraction` is 0.5 to 1.0. `warnSecs` is 0 or 600 to 86400. `source` is only `metrics-api`. `sustainedSecs` is at least twice `sampleSecs`. With `stop`, `quietSecs` is at most `sustainedSecs`.
- The same pull request: `deploy/coder/templates/run-pods-rbac.yaml` adds `metrics.k8s.io` `pods` `get`, `list` only with the guard on. `deploy/coder/templates/_config.tpl` names the nine variables.
- The operator's chart writes the block to the operator's file only when it is on. `aap_domain::CpuGuardSettings` checks the same bounds. The parity goldens (`crates/domain/tests/golden`) are at adam-rs `abdbd67`, before the guard, so they hold it off. A golden with it on follows the next move of the pin. This change does not move the pin.
- The owner decided on 2026-12-15 (Q164): the coder holds the guard. The default action is `stop`. `enabled` keeps it off. metrics-server is a documented prerequisite, and no chart here ships it.
- Run since Q179 (S7): `cpuguard-e2e` on kind with metrics-server pinned by digest (it gates the image push since Q207). It shows the Role's one rule under real RBAC. It also shows a burning pod read through the metrics API. `cpuguard-coder-e2e` (Q213) does not gate the push. It runs the real coder with a stalled model (SSE keepalives, 420 s). The coder flags a run pod with detached busy loops and no tool in use (`run_pod_flagged`, R1, flag), and not a calm one. Not run: the stop (adam-rs tests it) and the OpenTelemetry counter. The limits canary note above says why a stub is not enough.
