#!/bin/sh
# shellcheck disable=SC2016  # the jq programs are single-quoted on purpose: $limit in them is jq's variable, not the shell's
# The kind end-to-end of the CPU guard of run pods (plat Q179, S7): the half of the guard that this repository owns, shown against a real
# metrics-server and the real RBAC of a real API server. The coder's own judgement (the window, the flag, the stop) is adam-rs's and has its own tests
# there; the script says so again at the end.
#
#   sh deploy/operator/tests/e2e/cpuguard-e2e.sh        (from the repository root, kubectl pointed at a kind cluster)
#
# What it does, in order, and asserts as it goes:
#   1. the CRDs and the operator's chart with run pods on and the guard OFF: the Role of run pods has no `metrics.k8s.io` rule, the operator's file has no
#      `cpuGuard` key, and the account of a coder (made here, bound to that Role as the operator binds it for an agent) may not read pod metrics;
#   2. metrics-server (v0.9.1, the release's manifest checked against its SHA-256 and its image pinned by digest, with `--kubelet-insecure-tls` because kind's kubelets have no certificate
#      the cluster trusts): the `metrics.k8s.io` API is Available;
#   3. the same chart upgraded with the guard ON (cpuguard.values.yaml): the operator's file holds the nine numbers, the Role gains the one read-only rule
#      and nothing else, and the account may now `get` and `list` pod metrics in its own namespace and nowhere else;
#   4. two pods with the labels of a run pod and a CPU limit of 200m: one burns CPU in a loop, the other sleeps. Read as the coder's account, from outside
#      the pods, through the metrics API: the burner is at or above `highFraction` of its limit (the guard's own test) and the sleeper is far below it.
#
# What it does NOT prove, and why: that the coder FLAGS or STOPS a run. That needs the real coder (3 GB) and a run that holds a pod with no tool in use
# for quietSecs (60 s at least) plus sustainedSecs (120 s at least); a scripted model cannot hold a streamed answer that long inside the coder's own
# request timeout without an answer the coder reads as a failure, so the script does not pretend to. The window, the flag, the stop (the run cancelled
# first, with reason `cpu_guard`, then the pod deleted and never made again) and the log fields are adam-rs's tests (`crates/adam-env-kubernetes/src/sweep.rs`
# at the pinned revision), and the variables the coder reads are the parity test's (`coder-run-pods-cpuguard`). What is shown here is the part between them:
# the rule the guard needs is rendered, is the only one, works under real RBAC, and the number the guard reads is really there for a pod over its budget.
#
# Safety. As meter-e2e.sh: it installs and uninstalls a Helm release, applies CRDs, installs metrics-server when the cluster has none and deletes a
# namespace, so it runs only against a throwaway cluster and touches only what it made:
#   * kubectl's current context must be a kind cluster's (`kind-<name>`); AAP_E2E_ALLOW_ANY_CONTEXT=1 says that another cluster is a throwaway one too.
#   * everything lives in the namespace AAP_E2E_NAMESPACE (default aap-e2e-cpuguard), made here with the label aap-e2e/made-by=cpuguard-e2e. A namespace
#     that exists without the label is never used.
#   * metrics-server is installed only when the cluster has no `v1beta1.metrics.k8s.io` APIService, and removed again only then.
#
# Needs kubectl, helm, jq, curl and sha256sum; a cluster that has the operator image and the stand-in (`aap-stub:ci`, the pods' image) loaded
# (kind load docker-image): OPERATOR_IMAGE_* (default operator:smoke). The cluster pulls registry.k8s.io (metrics-server). Every wait is bounded.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../../.." && pwd)

step() { printf '\n== %s\n' "$1"; }
ok() { printf 'ok   %s\n' "$*"; }
die() { printf 'FAIL %s\n' "$*" >&2; exit 1; }

for t in kubectl helm jq curl sha256sum; do command -v "$t" >/dev/null 2>&1 || die "$t is not installed"; done
context=$(kubectl config current-context 2>/dev/null) || context=''
case $context in
  kind-*) ;;
  *)
    [ "${AAP_E2E_ALLOW_ANY_CONTEXT:-}" = 1 ] \
      || die "kubectl's current context is '${context:-none}', not a kind cluster's (kind-<name>): this script installs a Helm release and deletes a namespace, so it will not run against it. AAP_E2E_ALLOW_ANY_CONTEXT=1 says that this cluster is a throwaway one"
    printf '::warning::%s\n' "kubectl's context '${context:-none}' is not a kind cluster's: AAP_E2E_ALLOW_ANY_CONTEXT=1 says it is a throwaway one"
    ;;
esac
if [ -n "$context" ]; then export HELM_KUBECONTEXT="$context"; fi
ns=${AAP_E2E_NAMESPACE:-aap-e2e-cpuguard}
case $ns in '' | -* | *- | *[!a-z0-9-]*) die "AAP_E2E_NAMESPACE='$ns' is not a namespace name" ;; esac

operator_image_repository=${OPERATOR_IMAGE_REPOSITORY:-operator}
operator_image_tag=${OPERATOR_IMAGE_TAG:-smoke}
operator_pull_policy=${OPERATOR_PULL_POLICY:-Never}
# metrics-server v0.9.1: the release's own manifest, pinned by the SHA-256 of the file, and its image by digest (below) (*verified 2026-12-18*: downloaded from the release's assets, and the
# image it names is registry.k8s.io/metrics-server/metrics-server:v0.9.1).
ms_url=https://github.com/kubernetes-sigs/metrics-server/releases/download/v0.9.1/components.yaml
ms_sha256=3c7f57cdbee0f57fb0259a150e8f6d6cb4f29d72d1aa5dce8803151dd6d4c2a1
# The image the manifest names, by the digest of the tag's index (*verified 2026-12-19* from two sources: `docker buildx imagetools inspect` and the registry's
# own `docker-content-digest` header for registry.k8s.io/metrics-server/metrics-server:v0.9.1, and the promoter manifest of kubernetes/k8s.io,
# registry.k8s.io/images/k8s-staging-metrics-server/images.yaml, which lists this digest for v0.9.1). The script rewrites the manifest's tag to this digest
# before it applies it, so a tag that is moved in the registry is not what runs.
ms_image=registry.k8s.io/metrics-server/metrics-server:v0.9.1
ms_digest=sha256:9b0ba1926e1d3089673f45461c3c1416109dea33b3ba3434048defd380df329b
ms_timeout=${METRICS_SERVER_TIMEOUT_SECS:-300}
burn_timeout=${BURN_TIMEOUT_SECS:-240}

op=aap-operator                  # the chart's fullname
run_role=$op-run-pods            # the Role of run pods (the chart's)
sa=e2e-coder                     # the account of a coder, as the operator makes one for an agent with run pods
sa_user="system:serviceaccount:$ns:$sa"
high_fraction=0.8                # cpuguard.values.yaml
limit_cores=0.2                  # the CPU limit of both pods below (200m)
made_by_key=aap-e2e/made-by
made_by=cpuguard-e2e
work=$(mktemp -d)
ns_made=0
installed=0
ms_made=0
pods_made=0

diagnostics() {
  echo "::group::what the cluster says"
  kubectl -n "$ns" get pods,serviceaccounts,rolebindings -o wide 2>&1 || true
  kubectl -n "$ns" get role "$run_role" -o yaml 2>&1 | tail -n 40 || true
  kubectl -n "$ns" get events --sort-by=.lastTimestamp 2>&1 | tail -n 30 || true
  kubectl get apiservice v1beta1.metrics.k8s.io -o yaml 2>&1 | tail -n 25 || true
  kubectl -n kube-system get pods -l k8s-app=metrics-server -o wide 2>&1 || true
  kubectl -n kube-system logs deployment/metrics-server --tail=40 2>&1 || true
  kubectl top pods -n "$ns" 2>&1 || true
  echo "::endgroup::"
  echo "::group::the operator's log"
  kubectl -n "$ns" logs "deployment/$op" --tail=100 2>&1 || true
  echo "::endgroup::"
}
cleanup() {
  status=$?
  trap - EXIT
  trap '' INT TERM HUP
  if [ "$status" -ne 0 ] && [ "$ns_made" = 1 ]; then diagnostics; fi
  if [ "$pods_made" = 1 ]; then kubectl -n "$ns" delete pod -l "$made_by_key=$made_by" --ignore-not-found --wait=true --timeout=60s >/dev/null 2>&1 || true; fi
  if [ "$installed" = 1 ]; then helm uninstall aap-operator --namespace "$ns" --timeout 120s >/dev/null 2>&1 || true; fi
  if [ "$ms_made" = 1 ]; then kubectl delete -f "$work/metrics-server.yaml" --ignore-not-found --wait=false >/dev/null 2>&1 || true; fi
  if [ "$ns_made" = 1 ]; then kubectl delete namespace "$ns" --ignore-not-found --wait=false >/dev/null 2>&1 || true; fi
  rm -rf "$work"
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM HUP

jp() { kubectl -n "$ns" get "$1" -o "jsonpath=$2" 2>/dev/null || true; }
# can <kubectl auth can-i args...>: yes or no, as the coder's account (kubectl exits 1 for a no).
can() { kubectl auth can-i "$@" --as="$sa_user" -n "$ns" 2>/dev/null || true; }
until_ok() {
  limit=$1; what=$2; shift 2
  deadline=$(( $(date +%s) + limit ))
  while ! last=$("$@" 2>&1); do
    [ "$(date +%s)" -lt "$deadline" ] || die "gave up after ${limit}s waiting for: $what. The last attempt said: $(printf '%s' "$last" | tail -c 600)"
    sleep 3
  done
}
ensure_namespace() {
  if out=$(kubectl get namespace "$ns" -o json 2>"$work/err"); then
    [ "$(printf '%s' "$out" | jq -r --arg k "$made_by_key" '.metadata.labels[$k] // ""')" = "$made_by" ] \
      || die "the namespace $ns exists and this script did not make it (no label $made_by_key=$made_by): it is not used. Set AAP_E2E_NAMESPACE to a name that is free"
    [ "$(printf '%s' "$out" | jq -r '.status.phase // ""')" != Terminating ] || die "the namespace $ns of an earlier run is still terminating"
  else
    grep -q 'NotFound' "$work/err" || die "cannot read the namespace $ns: $(cat "$work/err")"
    printf 'apiVersion: v1\nkind: Namespace\nmetadata:\n  name: %s\n  labels:\n    %s: %s\n' "$ns" "$made_by_key" "$made_by" | kubectl create -f - >/dev/null
  fi
  ns_made=1
}
helm_install() {
  helm upgrade --install aap-operator "$repo/deploy/operator" --namespace "$ns" \
    --set runPods.enabled=true --set "image.repository=$operator_image_repository" --set "image.tag=$operator_image_tag" --set "image.pullPolicy=$operator_pull_policy" \
    "$@" --wait --timeout 300s
}
operator_file() {
  out=$(kubectl -n "$ns" get "configmap/$op" -o 'jsonpath={.data.config\.yaml}' 2>"$work/operator-file.err") \
    || { printf 'cannot read configmap/%s: %s\n' "$op" "$(head -c 300 "$work/operator-file.err")" >&2; return 1; }
  [ -n "$out" ] || { printf 'configmap/%s holds no config.yaml\n' "$op" >&2; return 1; }
  printf '%s\n' "$out"
}
# pod_metrics <pod>: the pod's metrics as the coder's account reads them (the guard reads them the same way, from outside the pod).
pod_metrics() { kubectl --as="$sa_user" get --raw "/apis/metrics.k8s.io/v1beta1/namespaces/$ns/pods/$1"; }
# fraction <pod>: the pod's CPU in use over its limit, as a number (the guard's own ratio), or fails when there is no sample yet.
fraction() {
  pod_metrics "$1" | jq -e --argjson limit "$limit_cores" '
    def cores: if endswith("n") then (.[:-1] | tonumber) / 1e9 elif endswith("u") then (.[:-1] | tonumber) / 1e6
      elif endswith("m") then (.[:-1] | tonumber) / 1e3 else tonumber end;
    ([.containers[].usage.cpu | cores] | add) / $limit'
}
over_high() { f=$(fraction "$1") || return 1; printf 'fraction of the limit: %s\n' "$f" >&2; jq -n -e --argjson f "$f" --argjson h "$high_fraction" '$f >= $h' >/dev/null; }

step "0. the cluster"
ensure_namespace
ok "kubectl's context is $context; everything this script makes is in the namespace $ns (label $made_by_key=$made_by)"
minor=$(kubectl version -o json | jq -r '.serverVersion.minor' | tr -d '+')
case $minor in '' | *[!0-9]*) die "cannot read the cluster's Kubernetes version" ;; esac
[ "$minor" -ge 37 ] || die "the cluster is Kubernetes 1.$minor: the platform's floor is 1.37 (AD-067)"
ok "the cluster is Kubernetes 1.$minor"

step "1. the operator with run pods and the guard OFF"
helm template aap-operator-crds "$repo/deploy/operator-crds" | kubectl apply --server-side -f -
kubectl wait --for=condition=Established --timeout=60s crd/agentconfigs.agents.vymalo.com crd/agentservices.agents.vymalo.com \
  crd/modelendpoints.agents.vymalo.com crd/toolproviders.agents.vymalo.com
installed=1
helm_install --set runPods.cpuGuard.enabled=false
kubectl -n "$ns" get role "$run_role" -o json > "$work/role-off.json"
jq -e '[.rules[] | select(.apiGroups | index("metrics.k8s.io"))] | length == 0' "$work/role-off.json" >/dev/null || die "the Role of run pods names metrics.k8s.io with the guard off"
off_file=$(operator_file) || die "the operator's file cannot be read"
printf '%s\n' "$off_file" | grep -Fxq 'runPods:' || die "the operator's file does not name run pods (so the read of it below proves nothing)"
! printf '%s\n' "$off_file" | grep -q 'cpuGuard' || die "the operator's file names the CPU guard with the guard off"
# The account of a coder and the binding the operator makes for an agent with run pods (the Role of the chart, in this namespace): made here, as the
# cluster's administrator, because no coder runs in this end-to-end.
kubectl -n "$ns" create serviceaccount "$sa" --dry-run=client -o json | jq --arg k "$made_by_key" --arg v "$made_by" '.metadata.labels = {($k): $v}' | kubectl apply -f - >/dev/null
kubectl -n "$ns" create rolebinding "$sa" --role="$run_role" "--serviceaccount=$ns:$sa" --dry-run=client -o json \
  | jq --arg k "$made_by_key" --arg v "$made_by" '.metadata.labels = {($k): $v}' | kubectl apply -f - >/dev/null
[ "$(can get pods)" = yes ] || die "the account bound to the Role of run pods may not get pods (so a no below would prove nothing)"
[ "$(can list pods.metrics.k8s.io)" = no ] || die "the account may list pod metrics with the guard off"
ok "guard off: the Role has no metrics.k8s.io rule, the operator's file no cpuGuard key, and the coder's account may get pods but not list pod metrics"

step "2. metrics-server"
if kubectl get apiservice v1beta1.metrics.k8s.io >/dev/null 2>&1; then
  ok "the cluster already has a metrics API: it is used and left alone"
else
  curl -sSfL -o "$work/metrics-server.yaml" "$ms_url" || die "cannot download metrics-server's manifest"
  printf '%s  %s\n' "$ms_sha256" "$work/metrics-server.yaml" | sha256sum -c - || die "the manifest of metrics-server is not the one pinned (SHA-256)"
  # Pin the image by digest: the manifest names the tag alone, and exactly one line may be rewritten.
  [ "$(grep -c "image: $ms_image\$" "$work/metrics-server.yaml")" -eq 1 ] || die "the manifest of metrics-server does not name $ms_image exactly once"
  sed "s|image: $ms_image\$|image: $ms_image@$ms_digest|" "$work/metrics-server.yaml" > "$work/metrics-server.pinned.yaml"
  mv "$work/metrics-server.pinned.yaml" "$work/metrics-server.yaml"
  [ "$(grep -c "image: $ms_image@$ms_digest\$" "$work/metrics-server.yaml")" -eq 1 ] || die "the manifest of metrics-server is not pinned by digest"
  ms_made=1
  kubectl apply -f "$work/metrics-server.yaml" >/dev/null
  # kind's kubelets serve a certificate the cluster does not trust: the usual flag for a throwaway cluster.
  kubectl -n kube-system patch deployment metrics-server --type=json \
    -p '[{"op":"add","path":"/spec/template/spec/containers/0/args/-","value":"--kubelet-insecure-tls"}]' >/dev/null
  kubectl -n kube-system rollout status deployment/metrics-server --timeout="${ms_timeout}s"
  kubectl wait --for=condition=Available --timeout="${ms_timeout}s" apiservice/v1beta1.metrics.k8s.io
  ok "metrics-server v0.9.1 ($ms_digest) is installed and its API is Available"
fi

step "3. the same chart with the guard ON"
helm_install -f "$here/cpuguard.values.yaml"
kubectl -n "$ns" get role "$run_role" -o json > "$work/role-on.json"
jq -e --slurpfile off "$work/role-off.json" '
  (.rules | map(select(.apiGroups | index("metrics.k8s.io")))) as $new
  | ($new | length) == 1
  and $new[0].apiGroups == ["metrics.k8s.io"] and $new[0].resources == ["pods"] and ($new[0].verbs | sort) == ["get", "list"]
  and (.rules | map(select(.apiGroups | index("metrics.k8s.io") | not))) == $off[0].rules' "$work/role-on.json" >/dev/null \
  || die "the Role is not the Role with the guard off plus one read-only rule on pods of metrics.k8s.io: $(jq -c .rules "$work/role-on.json")"
on_file=$(operator_file) || die "the operator's file cannot be read after the upgrade"
for kv in 'action: flag' 'highFraction: 0.8' 'quietSecs: 60' 'sampleSecs: 10' 'source: metrics-api' 'sustainedSecs: 120' 'warmupSecs: 0' 'warnSecs: 0'; do
  printf '%s\n' "$on_file" | grep -Fq "$kv" || die "the operator's file does not hold '$kv' for the guard"
done
until_ok 30 "the account to list pod metrics" sh -c "[ \"\$(kubectl auth can-i list pods.metrics.k8s.io --as=$sa_user -n $ns 2>/dev/null)\" = yes ]"
[ "$(can get pods.metrics.k8s.io)" = yes ] || die "the account may not get pod metrics with the guard on"
for v in "create pods.metrics.k8s.io" "delete pods.metrics.k8s.io" "list nodes.metrics.k8s.io"; do
  # shellcheck disable=SC2086
  [ "$(can $v)" = no ] || die "the account may $v"
done
if kubectl --as="$sa_user" get --raw "/apis/metrics.k8s.io/v1beta1/namespaces/kube-system/pods" >"$work/other.out" 2>&1; then die "the account read the pod metrics of kube-system"; fi
grep -qi forbidden "$work/other.out" || die "the read of kube-system's metrics failed, but not as forbidden: $(head -c 300 "$work/other.out")"
ok "guard on: the Role gains exactly one rule (get, list, pods of metrics.k8s.io), the operator's file holds the numbers, the account reads pod metrics here, may not write them, may not read node metrics or another namespace's"

step "4. a pod over its CPU budget, and one under it, read as the coder reads them"
pods_made=1
for spec in 'e2e-burn|while :; do :; done' 'e2e-idle|sleep 3600'; do
  name=${spec%%|*}; cmd=${spec#*|}
  # The labels, the limit and the security context of a run pod; the script applies it as the cluster's administrator, so the chart's admission policy
  # (which judges a pod made by an agent's account, with that agent's parameters) does not select it.
  jq -n --arg n "$name" --arg c "$cmd" --arg k "$made_by_key" --arg v "$made_by" '{
    apiVersion: "v1", kind: "Pod",
    metadata: {name: $n, labels: {($k): $v, "app.kubernetes.io/managed-by": "adam-agent", "app.kubernetes.io/component": "run", "app.kubernetes.io/instance": "e2e-cpuguard", "adam.vymalo.com/run": "0123456789ab"}},
    spec: {restartPolicy: "Never", automountServiceAccountToken: false, securityContext: {runAsNonRoot: true, runAsUser: 10001},
      containers: [{name: "run", image: "aap-stub:ci", imagePullPolicy: "IfNotPresent", command: ["sh", "-c", $c],
        resources: {requests: {cpu: "100m", memory: "16Mi"}, limits: {cpu: "200m", memory: "64Mi"}},
        securityContext: {allowPrivilegeEscalation: false, privileged: false, readOnlyRootFilesystem: true, runAsNonRoot: true, runAsUser: 10001}}]}}' \
    | kubectl -n "$ns" apply -f - >/dev/null
done
kubectl -n "$ns" wait pod/e2e-burn pod/e2e-idle --for=condition=Ready --timeout=120s >/dev/null
ok "both pods are Ready (CPU limit 200m, request 100m)"
# The metrics API samples every 15 s and the first sample of a new pod can take a minute: poll, bounded.
until_ok "$burn_timeout" "the burning pod to read at or above ${high_fraction} of its CPU limit through the metrics API" over_high e2e-burn
burn=$(fraction e2e-burn)
until_ok 60 "the idle pod to have a metrics sample" fraction e2e-idle
idle=$(fraction e2e-idle)
jq -n -e --argjson i "$idle" --argjson h "$high_fraction" '$i < ($h / 2)' >/dev/null || die "the sleeping pod reads $idle of its limit: not far below $high_fraction, so the burner proves nothing"
ok "read as the coder's account: the burning pod is at $burn of its CPU limit (>= $high_fraction), the sleeping pod at $idle"
printf '\nThe guard reads what this script read. The coder window, flag and stop are adam-rs own tests: the header says what this does NOT prove.\n'
