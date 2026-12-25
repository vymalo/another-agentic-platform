#!/bin/sh
# shellcheck disable=SC2016  # the jq programs are single-quoted on purpose: $limit in them is jq's variable, not the shell's
# The CPU guard canary of run pods with the REAL coder (plat Q213, the follow-up of #372 and Q207.3): the half cpuguard-e2e.sh does not show, "the coder
# flags a run". A run holds a run pod where detached busy loops burn the pod's CPU, no tool is in use, and the run's model call is held open for minutes; the
# real coder's guard (adam-rs `crates/adam-env-kubernetes/src/sweep.rs`) reads the pod's CPU from the real metrics API, judges it by the window the chart gave
# it, and flags it. The script reads the coder's log for the flag.
#
#   sh deploy/operator/tests/e2e/cpuguard-coder-e2e.sh        (from the repository root, kubectl pointed at a kind cluster)
#
# What it does, in order, and asserts as it goes:
#   1. the CRDs, the Secrets, a Postgres, metrics-server (the same pin as cpuguard-e2e.sh: `cargo xtask chart render-checks` holds them equal), and the operator's chart with run
#      pods and the guard ON (run-pods.values.yaml, then cpuguard.values.yaml: the guard's smallest numbers, quietSecs 60 and sustainedSecs 120, action `flag`);
#   2. the scripted model (run-pods-model.js) and `e2e-coder`, the real coder of run-pods.yaml: Ready, and its pod's variables hold the guard's numbers;
#   3. two runs at once, each with a stall (the model holds its streamed answer for STALL_SECS, 420 by default, and never less than 180, sending an SSE comment
#      `: keepalive` every 15 s, so that the coder's own 120 s idle limit on a model stream is not reached and the coder does not retry): `burn` leaves four
#      detached busy loops in its run pod (the pod's CPU limit is 2 cores), `calm` leaves none. Neither has a tool in use during the stall;
#   4. `burn`'s pod, read through the metrics API as the coder's account, is at or above `highFraction` of its limit;
#   5. the coder logs `run_pod_flagged` (rule R1, action flag, source metrics-api) for `burn`'s pod while the run is still working and the pod is still
#      there, with a window of at least sustainedSecs and quiet of at least quietSecs; for no other pod; and never `run_pod_stopped` (the action is flag);
#   6. both runs end COMPLETED (a flag stops nothing), the model's journal shows each stalled request held for at least 180 s with comments and no gap of 120 s
#      or more and no second request (the coder did not give up and ask again), the run pods go with their runs, and no secret value is in any log or answer.
#
# The idle sweep is another mechanism of the coder: it deletes a pod no command used for runPods.idleSecs (adam-rs `reap_idle`). With the 120 s of run-pods.values.yaml
# (or the chart's 300) it would delete a quiet pod before the guard's window of 180 s ends, so this script installs the chart with `runPods.idleSecs=0` (the pod is
# kept until its run ends). It lowers no threshold of the guard and no timeout.
#
# What it does NOT prove: the stop (`action: stop`, adam-rs's own tests), a real miner, the counter `adam_run_pod_cpu_guard_samples_total` (the coder's OpenTelemetry
# is not on in this end-to-end; the log line is the signal read), or that the same run is flagged on a cluster whose metrics-server is slower than kind's. That the
# detached loops outlive the command that started them is shown by step 4 (the metrics API reads them in the pod), not assumed.
#
# Safety. As run-pods-e2e.sh: it installs and uninstalls a Helm release (cluster-scoped objects included), applies CRDs, makes Secrets and deletes a namespace, so
# it runs only against a throwaway cluster and touches only what it made:
#   * kubectl's current context must be a kind cluster's (`kind-<name>`); AAP_E2E_ALLOW_ANY_CONTEXT=1 says that another cluster is a throwaway one too.
#   * everything lives in the namespace AAP_E2E_NAMESPACE (default aap-e2e-cpuguardcoder), made here with the label aap-e2e/made-by=cpuguard-coder-e2e. A namespace
#     that exists without the label is never used. The nodes get the label aap-e2e/node-type=e2e (run pods are pinned to it) and lose it at the end.
#   * metrics-server is installed only when the cluster has no `v1beta1.metrics.k8s.io` APIService, and removed again only then.
#
# Needs kubectl, helm, jq, curl, sha256sum and openssl; a cluster that has the operator image (kind load docker-image): OPERATOR_IMAGE_* (default operator:smoke).
# The cluster pulls the coder's image (3 GB, ghcr.io), the run image, Postgres (mirror.gcr.io) and metrics-server (registry.k8s.io). Every wait is bounded.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../../.." && pwd)

step() { printf '\n== %s\n' "$1"; }
ok() { printf 'ok   %s\n' "$*"; }
die() { printf 'FAIL %s\n' "$*" >&2; exit 1; }

for t in kubectl helm jq curl sha256sum openssl; do command -v "$t" >/dev/null 2>&1 || die "$t is not installed"; done
context=$(kubectl config current-context 2>/dev/null) || context=''
case $context in
  kind-*) ;;
  *)
    [ "${AAP_E2E_ALLOW_ANY_CONTEXT:-}" = 1 ] \
      || die "kubectl's current context is '${context:-none}', not a kind cluster's (kind-<name>): this script installs a Helm release, applies CRDs and deletes a namespace, so it will not run against it. AAP_E2E_ALLOW_ANY_CONTEXT=1 says that this cluster is a throwaway one"
    printf '::warning::%s\n' "kubectl's context '${context:-none}' is not a kind cluster's: AAP_E2E_ALLOW_ANY_CONTEXT=1 says it is a throwaway one"
    ;;
esac
if [ -n "$context" ]; then export HELM_KUBECONTEXT="$context"; fi
ns=${AAP_E2E_NAMESPACE:-aap-e2e-cpuguardcoder}
case $ns in '' | -* | *- | *[!a-z0-9-]*) die "AAP_E2E_NAMESPACE='$ns' is not a namespace name" ;; esac

operator_image_repository=${OPERATOR_IMAGE_REPOSITORY:-operator}
operator_image_tag=${OPERATOR_IMAGE_TAG:-smoke}
operator_pull_policy=${OPERATOR_PULL_POLICY:-Never}
ready_timeout=${READY_TIMEOUT_SECS:-1500}
pod_timeout=${POD_TIMEOUT_SECS:-300}
ms_timeout=${METRICS_SERVER_TIMEOUT_SECS:-300}
burn_timeout=${BURN_TIMEOUT_SECS:-240}
# How long the model holds a streamed answer. The guard flags after quietSecs + sustainedSecs (60 + 120 = 180 s at the smallest numbers its bounds allow) of
# quiet, hot samples, plus up to one sample period (10 s) and the metrics API's own delay: 420 s leaves more than three minutes of margin.
stall_secs=${STALL_SECS:-420}
case $stall_secs in '' | *[!0-9]*) die "STALL_SECS='$stall_secs' is not a number of seconds" ;; esac
[ "$stall_secs" -ge 180 ] || die "STALL_SECS=$stall_secs is shorter than the guard's window (quietSecs 60 + sustainedSecs 120 = 180 s): the canary would prove nothing"
quiet_secs=60         # cpuguard.values.yaml
sustained_secs=120    # cpuguard.values.yaml
high_fraction=0.8     # cpuguard.values.yaml
burners=4             # busy loops of the `burn` run; the pod's limit is 2 cores (runPodClasses.standard), so four reach all of it

op=aap-operator
coder=e2e-coder
sa_coder="system:serviceaccount:$ns:$coder"
node_type_key=aap-e2e/node-type
node_type_value=e2e
made_by_key=aap-e2e/made-by
made_by=cpuguard-coder-e2e
work=$(mktemp -d)
run_id=$(openssl rand -hex 3)
model_sentinel="e2e-model-key-$(openssl rand -hex 16)"
github_sentinel="e2e-github-token-$(openssl rand -hex 16)"
a2a_token=$(openssl rand -hex 24)
openssl genrsa -out "$work/app-key.pem" 2048 2>/dev/null || die "openssl cannot generate the GitHub App's key"
ns_made=0
installed=0
agents_made=0
nodes_labelled=0
ms_made=0
: > "$work/seen"
{
  printf '%s\n%s\n%s\n' "$model_sentinel" "$github_sentinel" "$a2a_token"
  sed -e '/^-----/d' "$work/app-key.pem" | grep -v '^$'
} > "$work/secrets"

# strip: stdin to stdout without the colour codes a log may carry.
strip() { sed "s/$(printf '\033')\\[[0-9;]*m//g"; }
# redact: stdin to stdout without any line that holds a secret value of this run (a failure that found one must not print it again).
redact() { if [ -s "$work/secrets" ]; then grep -vF -f "$work/secrets" || true; else cat; fi; }

diagnostics() {
  echo "::group::what the cluster says"
  kubectl -n "$ns" get pods,agentservices -o wide 2>&1 || true
  kubectl -n "$ns" get events --sort-by=.lastTimestamp 2>&1 | tail -n 30 || true
  kubectl get apiservice v1beta1.metrics.k8s.io 2>&1 || true
  kubectl -n kube-system logs deployment/metrics-server --tail=30 2>&1 || true
  kubectl top pods -n "$ns" 2>&1 || true
  echo "::endgroup::"
  echo "::group::the coder's log (the guard's lines)"
  kubectl -n "$ns" logs "$coder-0" -c agent --tail=-1 2>&1 | strip | grep -E 'run_pod|cpu|guard|WARN|ERROR' | redact | tail -n 60 || true
  echo "::endgroup::"
  echo "::group::the model's journal and the operator's log"
  redact 2>/dev/null < "$work/journal.json" | head -c 4000 || true
  echo
  kubectl -n "$ns" logs "deployment/$op" --tail=60 2>&1 | redact || true
  echo "::endgroup::"
}
cleanup() {
  status=$?
  trap - EXIT
  trap '' INT TERM HUP
  if [ "$status" -ne 0 ] && [ "$ns_made" = 1 ]; then diagnostics; fi
  if [ "$agents_made" = 1 ]; then
    kubectl -n "$ns" delete agentservice,agentconfig -l "$made_by_key=$made_by" --ignore-not-found --wait=true --timeout=180s >/dev/null 2>&1 || true
    for r in $(kubectl -n "$ns" get agentservice,agentconfig -l "$made_by_key=$made_by" -o name 2>/dev/null || true); do
      kubectl -n "$ns" patch "$r" --type=merge -p '{"metadata":{"finalizers":null}}' >/dev/null 2>&1 || true
    done
  fi
  if [ "$nodes_labelled" = 1 ]; then kubectl label node --all "$node_type_key-" >/dev/null 2>&1 || true; fi
  if [ "$installed" = 1 ]; then helm uninstall aap-operator --namespace "$ns" --timeout 120s >/dev/null 2>&1 || true; fi
  if [ "$ms_made" = 1 ]; then kubectl delete -f "$work/metrics-server.yaml" --ignore-not-found --wait=false >/dev/null 2>&1 || true; fi
  if [ "$ns_made" = 1 ]; then kubectl delete namespace "$ns" --ignore-not-found --wait=false >/dev/null 2>&1 || true; fi
  rm -rf "$work"
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM HUP
: > "$work/journal.json"

jp() { kubectl -n "$ns" get "$1" -o "jsonpath=$2" 2>/dev/null || true; }
until_ok() {
  limit=$1; what=$2; shift 2
  deadline=$(( $(date +%s) + limit ))
  while ! last=$("$@" 2>&1); do
    [ "$(date +%s)" -lt "$deadline" ] || die "gave up after ${limit}s waiting for: $what. The last attempt said: $(printf '%s' "$last" | tail -c 600)"
    sleep 3
  done
}
not_foreign() {
  if out=$(kubectl -n "$ns" get "$1" -o json 2>"$work/err"); then
    [ "$(printf '%s' "$out" | jq -r --arg k "$made_by_key" '.metadata.labels[$k] // ""')" = "$made_by" ] \
      || die "$1 exists in $ns and this script did not make it (no label $made_by_key=$made_by): it is not overwritten"
  else
    grep -q 'NotFound' "$work/err" || die "cannot tell whether $1 is this script's: $(cat "$work/err")"
  fi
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
secret() {
  name=$1; shift
  not_foreign "secret/$name"
  kubectl -n "$ns" create secret generic "$name" "$@" --dry-run=client -o json \
    | jq --arg k "$made_by_key" --arg v "$made_by" '.metadata.labels = ((.metadata.labels // {}) + {($k): $v})' \
    | kubectl apply -f - >/dev/null
}
# The chart with the values of run pods and the guard, and the idle sweep off (the header says why). The image is the job's, loaded into kind.
helm_install() {
  helm upgrade --install aap-operator "$repo/deploy/operator" --namespace "$ns" -f "$here/run-pods.values.yaml" -f "$here/cpuguard.values.yaml" \
    --set runPods.idleSecs=0 \
    --set "image.repository=$operator_image_repository" --set "image.tag=$operator_image_tag" --set "image.pullPolicy=$operator_pull_policy" \
    --wait --timeout 300s
}
await_ready() {
  start=$(date +%s)
  deadline=$((start + ready_timeout))
  blocked=0
  while [ "$(jp "agentservice/$1" '{.status.state}')" != Ready ]; do
    state=$(jp "agentservice/$1" '{.status.state}')
    [ "$(date +%s)" -lt "$deadline" ] || die "$1 is not Ready after ${ready_timeout}s (state: ${state:-none})"
    if [ "$state" = Blocked ]; then blocked=$((blocked + 1)); else blocked=0; fi
    [ "$blocked" -lt 3 ] || die "$1 is Blocked: $(jp "agentservice/$1" '{.status.conditions}')"
    printf '     %ss: %s is %s\n' "$(( $(date +%s) - start ))" "$1" "${state:-none}"
    sleep 10
  done
  kubectl -n "$ns" wait "pod/$1-0" --for=condition=Ready --timeout=180s >/dev/null
}

# ---- the coder, as the script reaches it: from inside its own pod --------------------------------------------------------------------------
agent_curl() { kubectl -n "$ns" exec "$coder-0" -c agent -- curl -s "$@"; }
a2a() {
  agent_curl -m 60 -X POST -H "Authorization: Bearer $a2a_token" -H 'Content-Type: application/json' -d "$1" http://127.0.0.1:8080/ \
    > "$work/a2a.json" 2> "$work/a2a.err" || die "a request to $coder failed (curl or kubectl exec): $(head -c 300 "$work/a2a.err")"
  jq -e . "$work/a2a.json" >/dev/null 2>&1 || die "$coder did not answer with JSON: $(head -c 300 "$work/a2a.json")"
  cat "$work/a2a.json" >> "$work/seen"
}
# send_task <name> <text>: SendMessage with returnImmediately; the task's id is in $task_id.
send_task() {
  body=$(jq -n --arg id "$run_id-$1" --arg t "$2" '{jsonrpc: "2.0", id: 1, method: "SendMessage",
    params: {message: {messageId: $id, role: "ROLE_USER", parts: [{text: $t}]}, configuration: {returnImmediately: true}}}')
  a2a "$body"
  task_id=$(jq -r '.result.task.id // empty' "$work/a2a.json")
  [ -n "$task_id" ] || die "SendMessage gave no task: $(head -c 400 "$work/a2a.json")"
}
# get_task <task id>: the state is in $state, the text of the last message in $work/answer.txt.
get_task() {
  a2a "$(jq -n --arg id "$1" '{jsonrpc: "2.0", id: 1, method: "GetTask", params: {id: $id}}')"
  state=$(jq -r '.result.status.state // empty' "$work/a2a.json")
  jq -r '.result.status.message.parts[0].text // empty' "$work/a2a.json" > "$work/answer.txt"
}
is_final() {
  case $1 in TASK_STATE_COMPLETED | TASK_STATE_FAILED | TASK_STATE_CANCELED | TASK_STATE_REJECTED | TASK_STATE_INPUT_REQUIRED) return 0 ;; esac
  return 1
}
# task_done <task id> <seconds> <answer file>: waits for the task to end; its answer is copied to the file.
task_done() {
  deadline=$(( $(date +%s) + $2 ))
  while :; do
    get_task "$1"
    if is_final "$state"; then cp "$work/answer.txt" "$3"; return 0; fi
    [ "$(date +%s)" -lt "$deadline" ] || die "the task $1 has not ended after ${2}s (state: ${state:-none})"
    sleep 5
  done
}
journal() { agent_curl -m 20 http://e2e-model:8080/journal > "$work/journal.json" 2> "$work/a2a.err" || die "cannot read the model's journal: $(head -c 300 "$work/a2a.err")"; }
# run_pod_of <task id>: the name of the run pod of that task (it names the task in an annotation), or nothing.
run_pod_of() {
  kubectl -n "$ns" get pods -l "app.kubernetes.io/instance=$coder,adam.vymalo.com/run" -o json 2>/dev/null \
    | jq -r --arg id "$1" '.items[] | select(.metadata.annotations["adam.vymalo.com/run-id"] == $id) | .metadata.name' | head -n 1
}
await_run_pod() { # await_run_pod <task id>: the name is in $runpod, and the pod is Ready
  deadline=$(( $(date +%s) + pod_timeout ))
  while :; do
    runpod=$(run_pod_of "$1")
    [ -z "$runpod" ] || break
    [ "$(date +%s)" -lt "$deadline" ] || die "the coder made no run pod for the task $1 within ${pod_timeout}s"
    sleep 2
  done
  kubectl -n "$ns" wait "pod/$runpod" --for=condition=Ready --timeout="${pod_timeout}s" >/dev/null || die "the run pod $runpod did not become Ready"
}
# fraction <pod>: the pod's CPU in use over its limit (the guard's own ratio), as the coder's account reads it; fails when there is no sample yet.
fraction() {
  limit=$(kubectl -n "$ns" get pod "$1" -o json | jq -r '.spec.containers[] | select(.name == "run") | .resources.limits.cpu // empty') || return 1
  [ -n "$limit" ] || { echo "the run container of $1 has no CPU limit" >&2; return 1; }
  kubectl --as="$sa_coder" get --raw "/apis/metrics.k8s.io/v1beta1/namespaces/$ns/pods/$1" | jq -e --arg limit "$limit" '
    def cores: if endswith("n") then (.[:-1] | tonumber) / 1e9 elif endswith("u") then (.[:-1] | tonumber) / 1e6
      elif endswith("m") then (.[:-1] | tonumber) / 1e3 else tonumber end;
    ([.containers[].usage.cpu | cores] | add) / ($limit | cores)'
}
over_high() { f=$(fraction "$1") || return 1; printf 'fraction of the limit: %s\n' "$f" >&2; jq -n -e --argjson f "$f" --argjson h "$high_fraction" '$f >= $h' >/dev/null; }
coder_log() { kubectl -n "$ns" logs "$coder-0" -c agent --tail=-1 2>/dev/null | strip; }
# number_after <key> < line: the first number that follows `key` (with its `=`, quotes or colour already stripped).
number_after() { sed -n "s/.*$1[^0-9]*\\([0-9][0-9]*\\).*/\\1/p" | head -n 1; }

step "0. what the script needs"
coder_image=$(sed -n 's/^ *ref: //p' "$here/run-pods.yaml" | sort -u)
{ [ -n "$coder_image" ] && [ "$(printf '%s\n' "$coder_image" | wc -l)" -eq 1 ]; } || die "run-pods.yaml pins no coder image, or two different ones"
ok "the coder is the pin of run-pods.yaml: $coder_image"
ensure_namespace
ok "kubectl's context is $context; everything this script makes is in the namespace $ns (label $made_by_key=$made_by)"
minor=$(kubectl version -o json | jq -r '.serverVersion.minor' | tr -d '+')
case $minor in '' | *[!0-9]*) die "cannot read the cluster's Kubernetes version" ;; esac
[ "$minor" -ge 37 ] || die "the cluster is Kubernetes 1.$minor: the platform's floor is 1.37 (AD-067)"
if kubectl get nodes -o json | jq -e --arg k "$node_type_key" '[.items[].metadata.labels | has($k)] | any' >/dev/null; then
  die "a node already has the label $node_type_key: it is not overwritten (this script puts it on every node of the throwaway cluster and takes it off at the end)"
fi

step "1. the CRDs, the Secrets, a Postgres, metrics-server, and the operator with run pods and the CPU guard"
helm template aap-operator-crds "$repo/deploy/operator-crds" | kubectl apply --server-side -f -
kubectl wait --for=condition=Established --timeout=60s crd/agentconfigs.agents.vymalo.com crd/agentservices.agents.vymalo.com \
  crd/modelendpoints.agents.vymalo.com crd/toolproviders.agents.vymalo.com
secret e2e-secrets "--from-literal=A2A_BEARER_TOKENS=$a2a_token" "--from-literal=MODEL_API_KEY=$model_sentinel" "--from-literal=GITHUB_TOKEN=$github_sentinel"
secret e2e-github-app "--from-file=private-key.pem=$work/app-key.pem"
secret e2e-db-uris "--from-literal=coder-uri=postgres://postgres:e2e-throwaway@e2e-postgres.$ns.svc:5432/coder" \
  "--from-literal=plain-uri=postgres://postgres:e2e-throwaway@e2e-postgres.$ns.svc:5432/plain"
# The manifests are run-pods-e2e's (one pin of the coder, one Postgres, one model); only their label is this script's.
sed -e "s#__CODER_IMAGE__#$coder_image#" -e "s#aap-e2e/made-by: run-pods-e2e#aap-e2e/made-by: $made_by#" "$here/run-pods-support.yaml" > "$work/support.yaml"
sed -e "s#aap-e2e/made-by: run-pods-e2e#aap-e2e/made-by: $made_by#" "$here/run-pods.yaml" > "$work/agents.yaml"
for r in configmap/e2e-postgres-init deployment/e2e-postgres service/e2e-postgres deployment/e2e-model service/e2e-model configmap/e2e-model-script; do not_foreign "$r"; done
kubectl -n "$ns" apply -f "$work/support.yaml" -l aap-e2e/part=postgres >/dev/null
kubectl -n "$ns" rollout status deployment/e2e-postgres --timeout="${pod_timeout}s"
ok "the Secrets exist and Postgres is ready"

ms_url=https://github.com/kubernetes-sigs/metrics-server/releases/download/v0.9.1/components.yaml
ms_sha256=3c7f57cdbee0f57fb0259a150e8f6d6cb4f29d72d1aa5dce8803151dd6d4c2a1
ms_image=registry.k8s.io/metrics-server/metrics-server:v0.9.1
ms_digest=sha256:9b0ba1926e1d3089673f45461c3c1416109dea33b3ba3434048defd380df329b
if kubectl get apiservice v1beta1.metrics.k8s.io >/dev/null 2>&1; then
  ok "the cluster already has a metrics API: it is used and left alone"
else
  curl -sSfL -o "$work/metrics-server.yaml" "$ms_url" || die "cannot download metrics-server's manifest"
  printf '%s  %s\n' "$ms_sha256" "$work/metrics-server.yaml" | sha256sum -c - || die "the manifest of metrics-server is not the one pinned (SHA-256)"
  [ "$(grep -c "image: $ms_image\$" "$work/metrics-server.yaml")" -eq 1 ] || die "the manifest of metrics-server does not name $ms_image exactly once"
  sed "s|image: $ms_image\$|image: $ms_image@$ms_digest|" "$work/metrics-server.yaml" > "$work/metrics-server.pinned.yaml"
  mv "$work/metrics-server.pinned.yaml" "$work/metrics-server.yaml"
  [ "$(grep -c "image: $ms_image@$ms_digest\$" "$work/metrics-server.yaml")" -eq 1 ] || die "the manifest of metrics-server is not pinned by digest"
  ms_made=1
  kubectl apply -f "$work/metrics-server.yaml" >/dev/null
  kubectl -n kube-system patch deployment metrics-server --type=json \
    -p '[{"op":"add","path":"/spec/template/spec/containers/0/args/-","value":"--kubelet-insecure-tls"}]' >/dev/null
  kubectl -n kube-system rollout status deployment/metrics-server --timeout="${ms_timeout}s"
  kubectl wait --for=condition=Available --timeout="${ms_timeout}s" apiservice/v1beta1.metrics.k8s.io
  ok "metrics-server v0.9.1 ($ms_digest) is installed and its API is Available"
fi

nodes_labelled=1
kubectl label node --all "$node_type_key=$node_type_value" >/dev/null
installed=1
helm_install
[ "$(jp "deployment/$op" '{.status.readyReplicas}')" = 1 ] || die "the operator has no ready replica"
ok "the operator is installed with run pods and the CPU guard on (flag; quietSecs $quiet_secs, sustainedSecs $sustained_secs; the idle sweep off)"

step "2. the scripted model, and $coder: the real coder, with the guard's numbers in its variables"
kubectl -n "$ns" create configmap e2e-model-script "--from-file=run-pods-model.js=$here/run-pods-model.js" --dry-run=client -o json \
  | jq --arg k "$made_by_key" --arg v "$made_by" '.metadata.labels = ((.metadata.labels // {}) + {($k): $v})' \
  | kubectl apply -f - >/dev/null
kubectl -n "$ns" apply -f "$work/support.yaml" -l aap-e2e/part=model >/dev/null
agents_made=1
kubectl -n "$ns" apply -f "$work/agents.yaml" -l aap-e2e/part=coder >/dev/null
start=$(date +%s)
await_ready "$coder"
ok "$coder is Ready after $(( $(date +%s) - start ))s (the coder's image was pulled)"
kubectl -n "$ns" rollout status deployment/e2e-model --timeout="${pod_timeout}s"
kubectl -n "$ns" get statefulset "$coder" -o json > "$work/statefulset.json"
jq -e '[.spec.template.spec.containers[] | select(.name == "agent") | .env[] | select(.name | startswith("RUN_POD_CPU_GUARD")) | {(.name): .value}] | add
  | .RUN_POD_CPU_GUARD == "true" and .RUN_POD_CPU_GUARD_ACTION == "flag" and .RUN_POD_CPU_GUARD_SOURCE == "metrics-api"
    and .RUN_POD_CPU_GUARD_QUIET_SECS == "60" and .RUN_POD_CPU_GUARD_SUSTAINED_SECS == "120" and .RUN_POD_CPU_GUARD_HIGH_FRACTION == "0.8"
    and .RUN_POD_CPU_GUARD_SAMPLE_SECS == "10" and .RUN_POD_CPU_GUARD_WARMUP_SECS == "0"' "$work/statefulset.json" >/dev/null \
  || die "the coder's variables are not the guard's numbers of cpuguard.values.yaml: $(jq -c '[.spec.template.spec.containers[] | select(.name == "agent") | .env[] | select(.name | startswith("RUN_POD_"))]' "$work/statefulset.json")"
ok "the coder's variables hold the guard on, action flag, source metrics-api, quiet 60 s, sustained 120 s, high 0.8, sample 10 s, no warm-up"
[ "$(kubectl --as="$sa_coder" auth can-i list pods.metrics.k8s.io -n "$ns")" = yes ] || die "the coder's account may not list pod metrics"

step "3. two runs, each holding its pod with no tool in use for ${stall_secs}s: burn (four detached busy loops) and calm (none)"
send_task burn "[run:burn] [burn:$burners] [stall:$stall_secs] Wait."
burn_task=$task_id
send_task calm "[run:calm] [stall:$stall_secs] Wait."
calm_task=$task_id
await_run_pod "$burn_task"; burn_pod=$runpod
await_run_pod "$calm_task"; calm_pod=$runpod
[ "$burn_pod" != "$calm_pod" ] || die "the two runs have the same pod"
ok "burn holds $burn_pod and calm holds $calm_pod (both Ready)"
# The model's turns: the run's pod exists after turn 1; wait for turn 3 (the held answer) of both, which comes after the command of turn 2 returned.
turns_done() { journal; jq -e '[.[] | select(.step == 3) | .run] | sort == ["burn", "calm"]' "$work/journal.json" >/dev/null; }
until_ok 180 "both runs to reach turn 3 (the command of turn 2 returned, the model holds its answer)" turns_done
ok "both commands returned and both model calls are held open: no tool is in use in either run"

step "4. burn's pod is over highFraction of its CPU limit through the metrics API, calm's is not"
until_ok "$burn_timeout" "the pod of burn to read at or above $high_fraction of its CPU limit through the metrics API" over_high "$burn_pod"
burn_fraction=$(fraction "$burn_pod")
until_ok 60 "the pod of calm to have a metrics sample" fraction "$calm_pod"
calm_fraction=$(fraction "$calm_pod")
jq -n -e --argjson c "$calm_fraction" --argjson h "$high_fraction" '$c < ($h / 2)' >/dev/null || die "calm's pod reads $calm_fraction of its limit: not far below $high_fraction, so the comparison proves nothing"
ok "read as the coder's account: burn's pod is at $burn_fraction of its limit (>= $high_fraction), calm's at $calm_fraction"

step "5. the coder flags burn's pod while the run is working, and flags no other"
deadline=$(( $(date +%s) + stall_secs + 60 ))
while :; do
  flagged=$(coder_log | grep 'run_pod_flagged' || true)
  [ -z "$flagged" ] || break
  get_task "$burn_task"
  ! is_final "$state" || die "the run burn ended ($state) before the coder flagged its pod: $(redact < "$work/answer.txt" | head -c 400)"
  [ "$(date +%s)" -lt "$deadline" ] || die "the coder logged no run_pod_flagged within $(( stall_secs + 60 ))s of the stall"
  sleep 5
done
get_task "$burn_task"
if is_final "$state"; then die "the run burn was already over ($state) when the flag was read"; fi
kubectl -n "$ns" get pod "$burn_pod" >/dev/null || die "the pod of burn is gone: a flag deletes nothing"
printf '%s\n' "$flagged" | head -n 3 | redact
printf '%s\n' "$flagged" | grep -Fq "$burn_pod" || die "the flag does not name burn's pod $burn_pod: $(printf '%s' "$flagged" | head -c 500)"
printf '%s\n' "$flagged" | grep -Fq "$calm_pod" && die "the coder flagged calm's pod $calm_pod, which burns nothing"
line=$(printf '%s\n' "$flagged" | grep -F "$burn_pod" | head -n 1)
for needle in R1 flag metrics-api; do
  printf '%s\n' "$line" | grep -Fq "$needle" || die "the flag line lacks '$needle': $(printf '%s' "$line" | head -c 600)"
done
window=$(printf '%s\n' "$line" | number_after window_secs)
quiet=$(printf '%s\n' "$line" | number_after quiet_secs)
{ [ -n "$window" ] && [ "$window" -ge "$sustained_secs" ]; } || die "the window of the flag is '${window:-none}' s, under sustainedSecs $sustained_secs: $(printf '%s' "$line" | head -c 600)"
{ [ -n "$quiet" ] && [ "$quiet" -ge "$quiet_secs" ]; } || die "the quiet of the flag is '${quiet:-none}' s, under quietSecs $quiet_secs: $(printf '%s' "$line" | head -c 600)"
ok "the coder logged run_pod_flagged for $burn_pod (rule R1, action flag, source metrics-api, window ${window}s, quiet ${quiet}s) while the run was $state, and the pod is still there"
! coder_log | grep -q 'run_pod_stopped' || die "the coder stopped a run: the action is flag"
ok "no run_pod_stopped: the action is flag"

step "6. a flag stops nothing: both runs complete, each stalled request was held for at least 180 s with no gap near the coder's 120 s limit, and no secret is in a log"
task_done "$burn_task" $(( stall_secs + 180 )) "$work/answer-burn.txt"
task_done "$calm_task" $(( stall_secs + 180 )) "$work/answer-calm.txt"
for r in burn calm; do
  get_task "$([ "$r" = burn ] && echo "$burn_task" || echo "$calm_task")"
  [ "$state" = TASK_STATE_COMPLETED ] || die "the run $r ended $state, not completed: $(redact < "$work/answer-$r.txt" | head -c 500)"
  grep -Fq "RUNPODS-STALL $r" "$work/answer-$r.txt" || die "the answer of $r is not the model's: $(redact < "$work/answer-$r.txt" | head -c 500)"
done
grep -Fq "burners=$burners" "$work/answer-burn.txt" || die "the command of burn did not report its $burners loops: $(redact < "$work/answer-burn.txt" | head -c 500)"
grep -Fq 'burners=0' "$work/answer-calm.txt" || die "the command of calm did not report no loops: $(redact < "$work/answer-calm.txt" | head -c 500)"
ok "both runs are COMPLETED with the model's answer (burn started $burners loops, calm none)"
journal
for r in burn calm; do
  jq -e --arg r "$r" '[.[] | select(.run == $r) | .step] == [1, 2, 3]' "$work/journal.json" >/dev/null \
    || die "the model was asked more than once for a turn of $r (the coder gave up on a held stream and asked again?): $(jq -c --arg r "$r" '[.[] | select(.run == $r) | .step]' "$work/journal.json")"
  jq -e --arg r "$r" --argjson want "$stall_secs" '
    [.[] | select(.run == $r and .step == 3)][0] | .stream == true and .stall.requestedSecs == $want
      and .stall.heldSecs >= 180 and .stall.heldSecs >= ($want - 2) and .stall.maxGapSecs < 120 and .stall.keepalives >= 10' "$work/journal.json" >/dev/null \
    || die "the held request of $r is not what the canary needs (streamed, held >= 180 s, comments, no gap of 120 s): $(jq -c --arg r "$r" '[.[] | select(.run == $r and .step == 3)][0] | {stream, stall}' "$work/journal.json")"
done
ok "each model call was streamed and held for $(jq -r '[.[] | select(.step == 3) | .stall.heldSecs] | min' "$work/journal.json")s or more, with $(jq -r '[.[] | select(.step == 3) | .stall.keepalives] | min' "$work/journal.json") comments or more and a longest gap of $(jq -r '[.[] | select(.step == 3) | .stall.maxGapSecs] | max' "$work/journal.json")s (the coder's limit is 120 s); each turn was asked once"
count_run_pods() { kubectl -n "$ns" get pods -l "app.kubernetes.io/instance=$coder,adam.vymalo.com/run" -o json | jq -e '.items | length == 0' >/dev/null; }
until_ok 180 "the run pods to go with their runs" count_run_pods
ok "both run pods went with their runs"
coder_log > "$work/coder.log"
kubectl -n "$ns" logs deployment/e2e-model --tail=-1 > "$work/model.log" 2>&1 || true
kubectl -n "$ns" logs "deployment/$op" --tail=-1 > "$work/operator.log" 2>&1 || true
for f in "$work/coder.log" "$work/model.log" "$work/operator.log" "$work/seen"; do
  [ -s "$f" ] || die "$(basename "$f") is empty: a check for a secret in it would prove nothing"
  if grep -F -f "$work/secrets" "$f" >/dev/null 2>&1; then die "a secret value of this run is in $(basename "$f")"; fi
done
! grep -q 'panicked' "$work/coder.log" "$work/operator.log" || die "a panic in a log"
ok "no secret value and no panic in the coder's, the model's or the operator's log, or in any answer"
printf '\nThe real coder flagged a run pod whose CPU was over highFraction with no tool in use, from the real metrics API, and flagged no other; the stop is adam-rs own tests.\n'
