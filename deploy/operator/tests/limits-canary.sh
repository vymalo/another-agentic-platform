#!/bin/sh
# The limits canary (P-040, G2): does a pod under the sandboxed runtime class still have its memory limit enforced?
#
#   sh deploy/operator/tests/limits-canary.sh <namespace> <runtime-class>
#
# Run it on the cluster you mean to name a class on, BEFORE you set `runPods.runtimeClassName`. It makes two pods in <namespace>, as you,
# each with `limits.memory: 64Mi` and a program that tries to hold 256 MiB:
#
#   control   no runtime class (the node's own runtime). It must be killed, reason OOMKilled. If it is not, this cluster cannot show
#             a limit being enforced, and the answer for the class means nothing: the script exits 2.
#   sandbox   the class you pass. It must be killed the same way. If it completes, the class does not enforce limits on this node
#             (the case of a runsc that needs `ignore-cgroups`), and the quota and the template's limits do not protect the node from
#             a run pod: the script exits 1 and you do not name the class. Any other end (a pull error, a handler that fails, an eviction)
#             also exits 1, with a message that the class could not be checked.
#
# Exit 0: both were OOMKilled. It needs `kubectl` and the image below (the one gvisor-k3d.sh pins, by tag and digest); the pods are
# deleted on exit. <namespace> must exist and must not be one where the admission policy of run pods guards your own account.
set -eu

[ $# -eq 2 ] || { echo "usage: $0 <namespace> <runtime-class>" >&2; exit 2; }
ns=$1
class=$2
command -v kubectl >/dev/null 2>&1 || { echo "FAIL kubectl is not installed" >&2; exit 2; }
kubectl get runtimeclass "$class" >/dev/null 2>&1 || { echo "FAIL there is no RuntimeClass named $class" >&2; exit 2; }

image=mirror.gcr.io/library/alpine:3.23@sha256:469c9ea410b9215eaee7976ba6c0639039b444be8e5d638f7abbada189971eb2
# shellcheck disable=SC2016 # the program is for the pod's shell, not this one
prog='x=$(head -c 268435456 /dev/zero | tr "\0" a); echo "held ${#x} bytes"'
suffix=$(date +%s)
control=limits-canary-control-$suffix
sandbox=limits-canary-sandbox-$suffix
# shellcheck disable=SC2317 # called by the trap
cleanup() {
  kubectl -n "$ns" delete pod "$control" "$sandbox" --ignore-not-found --wait=false >/dev/null 2>&1 || true
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM HUP

# run_pod <name> <runtime-class or empty>: a pod that tries to hold 256 MiB under a 64Mi limit, restartPolicy Never.
run_pod() {
  {
    printf 'apiVersion: v1\nkind: Pod\nmetadata:\n  name: %s\nspec:\n  restartPolicy: Never\n' "$1"
    if [ -n "$2" ]; then printf '  runtimeClassName: %s\n' "$2"; fi
    printf '  containers:\n  - name: canary\n    image: %s\n' "$image"
    printf '    command: ["sh", "-c", %s]\n' "'$prog'"
    printf '    resources:\n      requests: {memory: 64Mi, cpu: 100m}\n      limits: {memory: 64Mi, cpu: 100m}\n'
  } | kubectl -n "$ns" create -f - >/dev/null
}

# finished <pod> <seconds>: 0 once the phase is Succeeded or Failed.
finished() {
  deadline=$(( $(date +%s) + $2 ))
  while :; do
    case $(kubectl -n "$ns" get pod "$1" -o jsonpath='{.status.phase}' 2>/dev/null) in Succeeded|Failed) return 0 ;; esac
    [ "$(date +%s)" -lt "$deadline" ] || return 1
    sleep 2
  done
}

# verdict <pod>: prints what the kubelet recorded; returns 0 when the container was OOMKilled.
verdict() {
  reason=$(kubectl -n "$ns" get pod "$1" -o jsonpath='{.status.containerStatuses[0].state.terminated.reason}' 2>/dev/null || true)
  printf '%s: reason=%s phase=%s\n' "$1" "${reason:-none}" "$(kubectl -n "$ns" get pod "$1" -o jsonpath='{.status.phase}' 2>/dev/null || true)"
  [ "$reason" = OOMKilled ]
}

run_pod "$control" ""
finished "$control" 180 || { echo "FAIL the control pod did not finish in 180 s (image pull, or no node)" >&2; exit 2; }
if ! verdict "$control"; then
  echo "FAIL the control pod was not OOMKilled, so this cluster cannot show a limit being enforced: the answer for $class means nothing" >&2
  exit 2
fi

run_pod "$sandbox" "$class"
finished "$sandbox" 180 || { echo "FAIL the pod under $class did not finish in 180 s: the class could not be checked (it may not start here)" >&2; exit 1; }
if verdict "$sandbox"; then
  echo "ok   memory limits are enforced under $class on this node"
  exit 0
fi
phase=$(kubectl -n "$ns" get pod "$sandbox" -o jsonpath='{.status.phase}' 2>/dev/null || true)
if [ "$phase" = Succeeded ]; then
  echo "FAIL a pod under $class held 256 MiB against a 64Mi limit and completed: limits are not enforced here, so do not name this class" >&2
else
  echo "FAIL the pod under $class ended for another reason than the limit (see the reason above): the class could not be checked" >&2
fi
exit 1
