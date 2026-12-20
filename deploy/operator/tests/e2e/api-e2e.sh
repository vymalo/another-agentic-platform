#!/bin/sh
# The kind end-to-end of the Platform API (D7b2): the API, installed from the operator chart with `api.enabled`, creates a folder agent through
# its REST interface, the operator makes it Ready, and the API lists it, reads it, exports it, refuses what it must and deletes it.
#
#   sh deploy/operator/tests/e2e/api-e2e.sh        (from the repository root, kubectl pointed at a kind cluster)
#
# What it does, in order, and asserts as it goes:
#   1. the CRDs of the platform (deploy/operator-crds, server-side, as Argo CD does) and the ExternalSecret CRD of the objects crate (a pinned
#      copy), the test issuer (crates/auth-oidc/examples/test-issuer.rs) started on THIS machine at the host's address on the docker network
#      of kind, and from a pod: the issuer's discovery document is reachable and its control port, which mints tokens, is not;
#   2. the Secrets the agent will read (dummy values, one of them a sentinel the script then looks for everywhere), the ExternalSecret that
#      offers the model's API key, and the chart with the API on and the images of the job: the API Deployment is Available (its /readyz:
#      the issuer's keys were fetched and the API listed ModelEndpoints under its own Role), the pod runs as 65532 on a read-only root file
#      system, and the API's service account has its Role's rights, none on Secrets, none on the operator's workloads;
#   3. the API, through `kubectl port-forward`, with tokens the issuer minted: no token and a garbage token are 401, a token without the
#      permission is 403 naming it, `GET /v1/me`, `/v1/info` and the offered keys (the ExternalSecret, and no value);
#   4. a model endpoint is created (it names a Secret key: 403 without `platform:secrets.pick`), then a folder agent that pins the stand-in
#      image: no precondition is 428 and writes nothing, an image from a registry the deployment does not allow is 422 on the field
#      `image`, the create is 201 with an ETag and the label of the dashboard, a second create is 409;
#   5. the operator makes it `Ready`; the API lists it (kind folder, managedBy dashboard), reads it, exports it as YAML without a value or a
#      status, the Events of its objects (K8: an `events` array, newest first, each about this agent; 403 naming platform:agents.read without
#      it) and the OpenAPI document are served, and the model says the agent uses it and cannot be deleted under it (409);
#   6. a replace with the current ETag is 200, with the old one 412; a delete with no `If-Match` is 428 and with the old one 412; a delete with
#      the current one is accepted (204; 202 when the operator's finalizer outlasts the API's 5 s wait, and then the AgentConfig stays behind as
#      an orphan, which the script reports and removes), the operator's finalizer completes, the objects and the workload are gone, and then
#      the model can go;
#   6a. a ToolProvider made through the API and probed by the operator (K3b): the stub MCP server on this machine lists three tools, the operator
#      reaches it through the chart's `toolProbe` egress, and the provider's status is `Reachable: True` with those names; a second provider that
#      names a header is `Reachable: Unknown`, reason `NeedsHeader`, and the operator reads no Secret;
#   6b. aapctl (K9b-1, built here when AAPCTL_BIN is not set) drives the same API: a model from a file (created, then unchanged with no PUT), an
#      agent the API made and `aapctl export` printed, deleted with `--wait` and made again with `aapctl apply` (Ready; applied again, nothing
#      written), a stale `--if-match` that is exit 3, a reader that is exit 4 naming platform:agents.write, a token kept by `login --token-stdin`
#      in a file of mode 0600 and forgotten by `logout`, and the deletes. Its tokens and every byte it says are read by step 7 like the rest.
#   7. from a pod the NetworkPolicy of the API names the API answers; from one it does not name, which reaches the issuer, it is refused (kind's
#      network plugin, kindnet, enforces NetworkPolicies: anything but a dropped connection is a failure; AAP_E2E_CNI_MAY_IGNORE_POLICIES=1,
#      for a cluster whose plugin does not, turns that into a warning); no token and no secret value is in any answer or log (a log counts
#      only if its `kubectl logs` succeeded, it is not empty and it holds a line only that component logs).
#
# What it does NOT prove: a real Keycloak (the issuer is the testkit's: RS256, a flat roles claim), the edge (TLS, a JWT check, rate limits),
# the NetworkPolicy's enforcement on a plugin that has none, `preStop.sleep` and a rolling update under load, a real agent image (the
# stand-in answers /healthz), CloudNativePG, and any browser (CORS). deploy/operator/tests/e2e/README.md says what each step shows.
#
# Safety. This script installs and uninstalls a Helm release, applies CRDs, makes Secrets and deletes a namespace, so it runs only
# against a throwaway cluster and touches only what it made:
#   * kubectl's current context must be a kind cluster's (`kind-<name>`); AAP_E2E_ALLOW_ANY_CONTEXT=1 says that another cluster is a
#     throwaway one too. This is checked before anything is made and before the cleanup is armed.
#   * everything lives in a namespace of its own, AAP_E2E_NAMESPACE (default aap-e2e-api), that the script creates with the label
#     aap-e2e/made-by=api-e2e. A namespace that exists without the label is never used (another-agentic-system, kube-system, a
#     colleague's); one with it is a leftover of an earlier run and is used again. The Secrets have names of their own
#     (e2e-agent-models, e2e-a2a-bearer, e2e-chat-db-app), carry the label, and one that exists without it is never overwritten.
#   * the cleanup undoes only what this run got as far as making, each step recorded when it happens: the agent and the model (with the
#     operator still there to run the finalizer), the Helm release, and the namespace. A run that stops before any of that (a missing
#     tool, a failed build, a refused namespace) deletes and uninstalls nothing. The CRDs stay, as Argo CD would leave them.
#
# Needs kubectl, helm, jq, curl and openssl; a cluster that has the images already (kind load docker-image): OPERATOR_IMAGE_* (default
# operator:smoke), API_IMAGE_* (default api:smoke) and the stand-in AGENT_IMAGE (default aap-stub:ci, the one of bin/operator/tests/stub);
# and the test issuer, TEST_ISSUER_BIN, built with `cargo build --locked -p aap-auth-oidc --example test-issuer --features testkit` (the script
# runs that when the variable is not set). AAP_TEST_HOST_ADDR is the host's IPv4 address on the docker network `kind`, which the pods reach
# (the script asks docker when it is not set). Every wait is bounded; on a failure the cluster's state is printed.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../../.." && pwd)

step() { printf '\n== %s\n' "$1"; }
# printf, never echo, for anything that can hold a body: dash's echo interprets backslashes, and a JSON body has them.
ok() { printf 'ok   %s\n' "$*"; }
die() { printf 'FAIL %s\n' "$*" >&2; exit 1; }

# ---- before anything is made, and before the cleanup exists: the tools, and a cluster that is a throwaway one ----------------------------
for t in kubectl helm jq curl openssl; do command -v "$t" >/dev/null 2>&1 || die "$t is not installed"; done
context=$(kubectl config current-context 2>/dev/null) || context=''
case $context in
  kind-*) ;;
  *)
    [ "${AAP_E2E_ALLOW_ANY_CONTEXT:-}" = 1 ] \
      || die "kubectl's current context is '${context:-none}', not a kind cluster's (kind-<name>): this script installs a Helm release, applies CRDs and deletes a namespace, so it will not run against it. AAP_E2E_ALLOW_ANY_CONTEXT=1 says that this cluster is a throwaway one"
    printf '::warning::%s\n' "kubectl's context '${context:-none}' is not a kind cluster's: AAP_E2E_ALLOW_ANY_CONTEXT=1 says it is a throwaway one"
    ;;
esac
# helm resolves its context by itself (the current one of the same kubeconfig, unless told): the one that was just checked is the one it uses.
if [ -n "$context" ]; then export HELM_KUBECONTEXT="$context"; fi
ns=${AAP_E2E_NAMESPACE:-aap-e2e-api}
case $ns in '' | -* | *- | *[!a-z0-9-]*) die "AAP_E2E_NAMESPACE='$ns' is not a namespace name" ;; esac

api_name=aap-operator-api
api_sa="system:serviceaccount:$ns:$api_name"
operator_image_repository=${OPERATOR_IMAGE_REPOSITORY:-operator}
operator_image_tag=${OPERATOR_IMAGE_TAG:-smoke}
operator_pull_policy=${OPERATOR_PULL_POLICY:-Never}
api_image_repository=${API_IMAGE_REPOSITORY:-api}
api_image_tag=${API_IMAGE_TAG:-smoke}
api_pull_policy=${API_PULL_POLICY:-Never}
agent_image=${AGENT_IMAGE:-aap-stub:ci}
ready_timeout=${READY_TIMEOUT_SECS:-240}
gone_timeout=${GONE_TIMEOUT_SECS:-240}
audience=aap-e2e-api
roles_claim=agentic_roles
agent=e2e-chat
model=e2e-gateway
# The Secrets and the ExternalSecret are this script's own, with names no deployment uses (the chart's default for the bearer is
# `agent-a2a-bearer`, the Secret the real orchestrator's token lives in). The ledger of the agent is `{name}-db-app`, from api.values.yaml.
models_secret=e2e-agent-models
bearer_secret=e2e-a2a-bearer
offer=e2e-agent-models-es
# The label on the namespace and on everything the script makes in it: what it may overwrite and delete.
made_by_key=aap-e2e/made-by
made_by=api-e2e
work=$(mktemp -d)
curl_image='docker.io/curlimages/curl:8.22.0@sha256:58adaa4e8dca9c988bae2aba4ab3434a0bb2da16bbe3f92dec39ec7785166777'
# The value of the model's API key. It is in a Secret and nowhere else: the API holds no right on Secrets, and no answer of it and no log may
# hold this.
sentinel="e2e-secret-$(openssl rand -hex 16)"
issuer_pid=''
mcp_pid=''
fwd_pid=''
# The two pods that ask the API from inside the cluster, named for this run: a name that a pod of an earlier run, still terminating, holds
# would fail `kubectl run`.
run_id=$(openssl rand -hex 3)
client_pod=curl-$run_id
stranger_pod=stranger-$run_id
# What this run has made, recorded when it happens: the cleanup undoes these and nothing else.
ns_made=0       # the namespace (or a leftover of ours that is used again): the Secrets, the pods and the offer live in it and go with it
objects_made=0  # step 4 began: the model and the agent may exist (and the operator's finalizer is on the agent)
installed=0     # `helm upgrade --install` was started
: > "$work/tokens"
: > "$work/seen"
printf '%s\n' "$sentinel" > "$work/secrets"

# redact: stdin to stdout without any line that holds the secret value or a token of this run. The diagnostics print logs and answers, and a failure
# that found a secret (step 7) must not print it again. The two files may not exist yet (a failure before they are written) or may be empty: the
# output is then unfiltered, and nothing is lost for it.
redact() {
  { cat "$work/secrets" "$work/tokens" | grep -v '^$' > "$work/redact.patterns"; } 2>/dev/null || true
  if [ -s "$work/redact.patterns" ]; then grep -vF -f "$work/redact.patterns" || true; else cat; fi
}
diagnostics() {
  echo "::group::what the cluster says"
  kubectl -n "$ns" get agentservices,agentconfigs,modelendpoints,externalsecrets,deployments,services,networkpolicies,pods -o wide 2>&1 | redact || true
  kubectl -n "$ns" get agentservice "$agent" -o yaml 2>&1 | redact | tail -n 80 || true
  kubectl -n "$ns" get events --sort-by=.lastTimestamp 2>&1 | redact | tail -n 60 || true
  echo "::endgroup::"
  echo "::group::the API's log"
  kubectl -n "$ns" logs "deployment/$api_name" --tail=200 2>&1 | redact || true
  kubectl -n "$ns" describe pod -l app.kubernetes.io/component=api 2>&1 | redact | tail -n 80 || true
  echo "::endgroup::"
  echo "::group::the operator's log"
  kubectl -n "$ns" logs deployment/aap-operator --tail=150 2>&1 | redact || true
  echo "::endgroup::"
  echo "::group::the agent pod"
  kubectl -n "$ns" describe pod -l "app.kubernetes.io/instance=$agent" 2>&1 | redact | tail -n 80 || true
  echo "::endgroup::"
  echo "::group::the test issuer and the last answer of the API"
  redact 2>/dev/null < "$work/issuer.log" || true
  printf 'last status %s, headers:\n' "${code:-none}"; redact 2>/dev/null < "$work/headers" || true
  echo "last body:"; redact 2>/dev/null < "$work/body" | head -c 1500 || true; echo
  echo "::endgroup::"
}
cleanup() {
  status=$?
  trap - EXIT
  # A second ^C or a second TERM must not stop the undoing half-way.
  trap '' INT TERM HUP
  if [ "$status" -ne 0 ] && [ "$ns_made" = 1 ]; then diagnostics; fi
  if [ -n "$fwd_pid" ]; then kill "$fwd_pid" 2>/dev/null || true; fi
  # What this run made and only that, in the order that lets the operator, which is still there, run the finalizer of the agent: the agent
  # and the model, then the release, then the namespace (and with it the Secrets, the offer and the pods). The CRDs stay: they are the
  # cluster's, as Argo CD would leave them.
  if [ "$objects_made" = 1 ]; then
    kubectl -n "$ns" delete "agentservice/$agent" "agentconfig/$agent" "modelendpoint/$model" --ignore-not-found --wait=true --timeout=120s >/dev/null 2>&1 || true
    for r in "agentservice/$agent" "agentconfig/$agent"; do
      # A finalizer that did not run (the operator was not there) must not keep the object, nor the namespace, for the next run.
      if kubectl -n "$ns" get "$r" >/dev/null 2>&1; then
        kubectl -n "$ns" patch "$r" --type=merge -p '{"metadata":{"finalizers":null}}' >/dev/null 2>&1 || true
      fi
    done
  fi
  if [ "$installed" = 1 ]; then helm uninstall aap-operator --namespace "$ns" --timeout 120s >/dev/null 2>&1 || true; fi
  if [ "$ns_made" = 1 ]; then kubectl delete namespace "$ns" --ignore-not-found --wait=false >/dev/null 2>&1 || true; fi
  if [ -n "$issuer_pid" ]; then kill "$issuer_pid" 2>/dev/null || true; fi
  if [ -n "$mcp_pid" ]; then kill "$mcp_pid" 2>/dev/null || true; fi
  rm -rf "$work"
  exit "$status"
}
trap cleanup EXIT
# dash (sh on the runners) runs the EXIT trap on `exit` and not when a signal ends the script: ^C, a cancelled job and a SIGTERM would leave the
# release, the namespace and the issuer behind. Each signal becomes an exit, with the usual status, and the cleanup runs.
trap 'exit 130' INT
trap 'exit 143' TERM HUP

# jp <resource> <jsonpath>: a field of an object of the namespace, empty when it is not there.
jp() { kubectl -n "$ns" get "$1" -o "jsonpath=$2" 2>/dev/null || true; }
# not_foreign <kind/name>: the object is not there, or it carries this script's label. Anything else is somebody's, and is not overwritten.
not_foreign() {
  if out=$(kubectl -n "$ns" get "$1" -o json 2>"$work/err"); then
    [ "$(printf '%s' "$out" | jq -r --arg k "$made_by_key" '.metadata.labels[$k] // ""')" = "$made_by" ] \
      || die "$1 exists in $ns and this script did not make it (no label $made_by_key=$made_by): it is not overwritten"
  else
    grep -q 'NotFound' "$work/err" || die "cannot tell whether $1 is this script's: $(cat "$work/err")"
  fi
}
# until_ok <seconds> <description> <command...>: poll every 3 s.
# The output of the last attempt is what the failure shows.
until_ok() {
  limit=$1; what=$2; shift 2
  deadline=$(( $(date +%s) + limit ))
  while ! last=$("$@" 2>&1); do
    [ "$(date +%s)" -lt "$deadline" ] || die "gave up after ${limit}s waiting for: $what. The last attempt said: $(printf '%s' "$last" | tail -c 600)"
    sleep 3
  done
}
# gone <kind/name>...: none of them exists any more. Only the API server's NotFound says so: any other error (it cannot be asked, a denial) is
# not "gone", and is printed so that until_ok can show it.
gone() {
  for r in "$@"; do
    if kubectl -n "$ns" get "$r" -o name >/dev/null 2>"$work/gone.err"; then
      printf '%s is still there\n' "$r" >&2
      return 1
    fi
    if ! grep -q 'NotFound' "$work/gone.err"; then
      printf '%s\n' "cannot tell whether $r is gone: $(head -c 300 "$work/gone.err")" >&2
      return 1
    fi
  done
}
# no_agent_pod: the agent has no pod (a list that fails is not an empty one).
no_agent_pod() {
  if ! names=$(kubectl -n "$ns" get pod -l "app.kubernetes.io/instance=$agent" -o name 2>"$work/gone.err"); then
    printf '%s\n' "cannot list the pods of $agent: $(head -c 300 "$work/gone.err")" >&2
    return 1
  fi
  [ -z "$names" ] || { printf 'still there: %s\n' "$names" >&2; return 1; }
}
# In a pod of the cluster: the status code of a request (the body in /tmp/b of the pod), or 000.
req() { # req <pod> <curl args...>
  pod=$1; shift
  kubectl -n "$ns" exec "$pod" -- curl -s -o /tmp/b -w '%{http_code}' -m 10 "$@" 2>/dev/null || true
}
# can <verb> <resource> [kubectl args]: whether the API's service account may.
can() { kubectl auth can-i "$@" --as="$api_sa" 2>/dev/null || true; }

# ---- the API, from this machine ----------------------------------------------------------------------------------------------------

# start_forward: `kubectl port-forward` to the API's Service on a free local port (kubectl picks it). The pod network is not used by it.
start_forward() {
  if [ -n "$fwd_pid" ]; then kill "$fwd_pid" 2>/dev/null || true; fi
  : > "$work/forward.log"
  kubectl -n "$ns" port-forward "service/$api_name" :8080 > "$work/forward.log" 2>&1 &
  fwd_pid=$!
  n=0
  until grep -q 'Forwarding from 127.0.0.1:' "$work/forward.log" 2>/dev/null; do
    n=$((n + 1))
    kill -0 "$fwd_pid" 2>/dev/null || die "kubectl port-forward stopped: $(cat "$work/forward.log")"
    [ "$n" -le 30 ] || die "kubectl port-forward did not start: $(cat "$work/forward.log")"
    sleep 1
  done
  local_port=$(sed -n 's/^Forwarding from 127\.0\.0\.1:\([0-9][0-9]*\) -> .*/\1/p' "$work/forward.log" | head -n 1)
  [ -n "$local_port" ] || die "no local port in: $(cat "$work/forward.log")"
  base="http://127.0.0.1:$local_port"
}
# tok <subject> <permission,permission,...>: a token of the test issuer for that person (a fresh one each time: it lasts five minutes).
tok() {
  t=$(curl -sSf --noproxy '*' -m 10 -G --data-urlencode "sub=$1" --data-urlencode "roles=$2" "$control/token") \
    || die "the test issuer's control port gave no token"
  # What must never be found in an answer or a log: the token, and its payload and its signature on their own (a cut or a half-logged token).
  printf '%s\n' "$t" >> "$work/tokens"
  printf '%s\n' "$t" | awk -F. 'NF == 3 { if (length($2) >= 20) print $2; if (length($3) >= 20) print $3 }' >> "$work/tokens"
  printf '%s' "$t"
}
# api <token|-> <METHOD> <path> [curl args...]: the status is in $code, the body in $work/body and the headers in $work/headers.
api() {
  tk=$1; method=$2; path=$3; shift 3
  if [ "$tk" = - ]; then
    set -- -H 'Accept: application/json' "$@"
  else
    set -- -H 'Accept: application/json' -H "Authorization: Bearer $tk" "$@"
  fi
  attempt=1
  while :; do
    code=$(curl -s --noproxy '*' -m 30 -o "$work/body" -D "$work/headers" -w '%{http_code}' -X "$method" "$@" "$base$path" 2>"$work/curl.err") || code=000
    # A port-forward that died is started again once; the API is not what failed.
    if [ "$code" != 000 ] || [ "$attempt" -ge 2 ]; then break; fi
    attempt=$((attempt + 1))
    printf '%s\n' "     (no answer: $(head -c 200 "$work/curl.err"); the port-forward is started again)"
    start_forward
  done
  # Everything the API said, the headers included, is what the secret and the tokens are looked for in.
  cat "$work/headers" "$work/body" >> "$work/seen"
}
# as <subject> <permission,...> <METHOD> <path> [curl args...]: api, with a token for that person.
as() {
  who=$1; perms=$2; shift 2
  tk=$(tok "$who" "$perms")
  api "$tk" "$@"
}
header() { # header <name>: the value of a header of the last answer
  tr -d '\r' < "$work/headers" | awk -F': ' -v n="$(printf '%s' "$1" | tr '[:upper:]' '[:lower:]')" 'tolower($1) == n { print substr($0, length($1) + 3); exit }'
}
expect() { # expect <status> <what>
  [ "$code" = "$1" ] || die "$2: wanted $1, got $code: $(head -c 600 "$work/body")"
}
# expect_problem <status> <slug> <what>: an RFC 9457 problem of the API.
expect_problem() {
  expect "$1" "$3"
  [ "$(header content-type)" = application/problem+json ] || die "$3: the content type is '$(header content-type)', not application/problem+json"
  [ "$(jq -r .type "$work/body")" = "urn:vymalo:agents:problem:$2" ] || die "$3: the problem is $(jq -r .type "$work/body"), not $2"
}
agent_row() { # the list row of the agent, as JSON, or nothing
  jq -c --arg n "$agent" '.agents[]? | select(.name == $n)' "$work/body" 2>/dev/null || true
}
# fresh_etag: the ETag of the agent as it is now (the operator writes its status, which moves it), in $etag.
fresh_etag() {
  as admin platform:agents.read GET "/v1/agents/$agent"
  expect 200 "read the agent"
  etag=$(header etag)
  [ -n "$etag" ] || die "the agent was read with no ETag"
}

# ---- the form of the folder agent ----------------------------------------------------------------------------------------------------

agent_form() { # agent_form <title> [image]
  jq -n --arg name "$agent" --arg title "$1" --arg model "$model" --arg image "${2:-$agent_image}" '{
    name: $name, title: $title, description: "An agent made through the Platform API in the kind end-to-end.",
    tags: ["e2e"], model: {endpoint: $model, model: "e2e-model"}, image: $image, audience: ["agent.use:\($name)"],
    agent: {kind: "folder", files: {"instructions.md": "---\nname: \($name)\ndescription: A stand-in.\ncard:\n  name: \($name)\n---\nYou are \($name).\n"}}
  }'
}

# ensure_namespace: the namespace of this script exists and is ours. Absent: made, with the label. Present with the label: a leftover of an
# earlier run, used again (a Terminating one is waited for). Present without it: never used, whatever is in it.
ensure_namespace() {
  n=0
  while :; do
    if out=$(kubectl get namespace "$ns" -o json 2>"$work/err"); then
      [ "$(printf '%s' "$out" | jq -r --arg k "$made_by_key" '.metadata.labels[$k] // ""')" = "$made_by" ] \
        || die "the namespace $ns exists and this script did not make it (no label $made_by_key=$made_by): it is not used. Set AAP_E2E_NAMESPACE to a name that is free"
      if [ "$(printf '%s' "$out" | jq -r '.status.phase // ""')" != Terminating ]; then ns_made=1; return 0; fi
      n=$((n + 1))
      [ "$n" -le 60 ] || die "the namespace $ns of an earlier run is still terminating after 180s"
      sleep 3
    else
      grep -q 'NotFound' "$work/err" || die "cannot read the namespace $ns: $(cat "$work/err")"
      printf 'apiVersion: v1\nkind: Namespace\nmetadata:\n  name: %s\n  labels:\n    %s: %s\n' "$ns" "$made_by_key" "$made_by" | kubectl create -f - >/dev/null
      ns_made=1
      return 0
    fi
  done
}

step "0. what the script needs"
ok "kubectl's context is $context; everything this script makes is in the namespace $ns, which it makes itself"
kubectl get nodes
host_addr=${AAP_TEST_HOST_ADDR:-}
if [ -z "$host_addr" ] && command -v docker >/dev/null 2>&1; then
  host_addr=$(docker network inspect kind --format '{{range .IPAM.Config}}{{println .Gateway}}{{end}}' 2>/dev/null | grep -E '^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$' | head -n 1 || true)
fi
[ -n "$host_addr" ] || die "no IPv4 address for this machine on the docker network kind: set AAP_TEST_HOST_ADDR"
ok "pods reach this machine at $host_addr"
issuer_bin=${TEST_ISSUER_BIN:-}
if [ -z "$issuer_bin" ]; then
  (cd "$repo" && cargo build --locked -p aap-auth-oidc --example test-issuer --features testkit)
  issuer_bin="${CARGO_TARGET_DIR:-$repo/target}/debug/examples/test-issuer"
fi
[ -x "$issuer_bin" ] || die "the test issuer is not there: $issuer_bin"
# aapctl (K9b-1), the command line of the platform: step 6b drives the deployed API with it. Built here when AAPCTL_BIN is not set, as the issuer is.
aapctl_bin=${AAPCTL_BIN:-}
if [ -z "$aapctl_bin" ]; then
  (cd "$repo" && cargo build --locked -p aap-cli)
  aapctl_bin="${CARGO_TARGET_DIR:-$repo/target}/debug/aapctl"
fi
[ -x "$aapctl_bin" ] || die "aapctl is not there: $aapctl_bin"
ensure_namespace
ok "the namespace $ns is this script's (label $made_by_key=$made_by)"

step "1. the CRDs, and the test issuer on this machine"
helm template aap-operator-crds "$repo/deploy/operator-crds" | kubectl apply --server-side -f -
kubectl apply --server-side -f "$repo/crates/objects-kubernetes/tests/crds/external-secrets.io_externalsecrets.yaml"
kubectl wait --for=condition=Established --timeout=60s crd/agentconfigs.agents.vymalo.com crd/agentservices.agents.vymalo.com \
  crd/modelendpoints.agents.vymalo.com crd/toolproviders.agents.vymalo.com crd/externalsecrets.external-secrets.io
ok "the CRDs of the platform the run uses and the ExternalSecret's are installed and Established"
"$issuer_bin" --bind 0.0.0.0:0 --public-host "$host_addr" --audience "$audience" --roles-claim "$roles_claim" > "$work/issuer.log" 2>&1 &
issuer_pid=$!
n=0
until grep -qx ready "$work/issuer.log" 2>/dev/null; do
  n=$((n + 1))
  kill -0 "$issuer_pid" 2>/dev/null || die "the test issuer stopped: $(cat "$work/issuer.log")"
  [ "$n" -le 30 ] || die "the test issuer did not start: $(cat "$work/issuer.log")"
  sleep 1
done
issuer=$(sed -n 's/^issuer=//p' "$work/issuer.log")
control=$(sed -n 's/^control=//p' "$work/issuer.log")
issuer_port=${issuer##*:}
control_port=${control##*:}
[ "$issuer" = "http://$host_addr:$issuer_port" ] || die "the issuer names itself '$issuer', not http://$host_addr:$issuer_port"
case $control in http://127.0.0.1:*) ;; *) die "the control port is '$control', not on 127.0.0.1" ;; esac
[ "$(curl -s --noproxy '*' -m 10 "$issuer/.well-known/openid-configuration" | jq -r .issuer)" = "$issuer" ] \
  || die "the issuer's discovery document does not name the issuer"
ok "the test issuer is $issuer (audience $audience, roles at $roles_claim); its tokens come from $control"
kubectl -n "$ns" run "$client_pod" --image="$curl_image" --labels=aap-e2e/client=true --restart=Never --command -- sleep 3600 >/dev/null
kubectl -n "$ns" run "$stranger_pod" --image="$curl_image" --restart=Never --command -- sleep 3600 >/dev/null
kubectl -n "$ns" wait "pod/$client_pod" "pod/$stranger_pod" --for=condition=Ready --timeout=180s
[ "$(req "$client_pod" "$issuer/.well-known/openid-configuration")" = 200 ] || die "a pod cannot reach the issuer at $issuer: the API pod could not fetch its keys"
ok "a pod reaches the issuer's discovery document at $issuer"
[ "$(req "$client_pod" "http://$host_addr:$control_port/token?sub=x")" = 000 ] || die "a pod reached the control port that mints tokens"
ok "a pod does not reach the control port that mints tokens ($control is on the loopback)"
# The stub MCP server of K3b, on this machine at the host's address, as the issuer is: the operator probes it through the chart's
# `toolProbe` egress, and the provider's status names the tools it lists.
mcp_bin=${TEST_MCP_BIN:-}
if [ -z "$mcp_bin" ]; then
  (cd "$repo" && cargo build --locked -p aap-tool-probe --example test-mcp --features testkit)
  mcp_bin="${CARGO_TARGET_DIR:-$repo/target}/debug/examples/test-mcp"
fi
[ -x "$mcp_bin" ] || die "the stub MCP server is not there: $mcp_bin"
"$mcp_bin" --listen 0.0.0.0:0 --tools list_pods,get_pod,list_namespaces > "$work/mcp.log" 2>&1 &
mcp_pid=$!
n=0
until grep -q '^listening on ' "$work/mcp.log" 2>/dev/null; do
  n=$((n + 1))
  kill -0 "$mcp_pid" 2>/dev/null || die "the stub MCP server stopped: $(cat "$work/mcp.log")"
  [ "$n" -le 30 ] || die "the stub MCP server did not start: $(cat "$work/mcp.log")"
  sleep 1
done
mcp_line=$(sed -n 's/^listening on //p' "$work/mcp.log" | head -n 1)
mcp_port=${mcp_line##*:}
mcp_port=${mcp_port%%/*}
case $mcp_port in '' | *[!0-9]*) die "no port in the stub MCP server's line: $(cat "$work/mcp.log")" ;; esac
case $mcp_line in
  "http://0.0.0.0:$mcp_port/mcp" | "http://127.0.0.1:$mcp_port/mcp") ;;
  *) die "the stub MCP server names itself '$mcp_line', not http://0.0.0.0:$mcp_port/mcp or http://127.0.0.1:$mcp_port/mcp" ;;
esac
mcp_server_url="http://$host_addr:$mcp_port/mcp"
ok "the stub MCP server is at $mcp_server_url (three tools); the operator will reach it through toolProbe"

step "2. the Secrets, the offer, and the chart with the API on"
# secret <name> <kubectl create secret generic args...>: a Secret of this script, with the label. One that exists and is not this script's is
# never overwritten (the namespace is the script's too, so this is a second lock, on the one thing `kubectl apply` would replace).
secret() {
  name=$1; shift
  not_foreign "secret/$name"
  kubectl -n "$ns" create secret generic "$name" "$@" --dry-run=client -o json \
    | jq --arg k "$made_by_key" --arg v "$made_by" '.metadata.labels = ((.metadata.labels // {}) + {($k): $v})' \
    | kubectl apply -f - >/dev/null
}
# The model's API key, the A2A bearer every new agent reads, and the ledger of the agent (`{name}-db-app`): what the pod of the stand-in is
# handed and never uses. Dummy values, but for the first, which is the sentinel.
secret "$models_secret" "--from-literal=GATEWAY_API_KEY=$sentinel"
secret "$bearer_secret" "--from-literal=AGENT_REGISTRY_AGENT_TOKEN=$(openssl rand -hex 24)"
secret "$agent-db-app" "--from-literal=uri=postgres://postgres:e2e-throwaway@unused.$ns.svc:5432/$agent"
# The CRD was Established a moment ago; the API server's discovery may need one more to know the kind (to be asked about it, and to accept one).
until_ok 60 "the API server to know the kind ExternalSecret" kubectl -n "$ns" get externalsecrets.external-secrets.io
not_foreign "externalsecret/$offer"
until_ok 60 "the API server to accept an ExternalSecret" kubectl -n "$ns" apply -f "$here/api-offer.yaml"
[ "$(jp "externalsecret/$offer" '{.spec.target.name}')" = "$models_secret" ] \
  || die "api-offer.yaml does not offer the Secret $models_secret as $offer (its target is '$(jp "externalsecret/$offer" '{.spec.target.name}')')"
ok "the Secrets exist, and the ExternalSecret $offer offers GATEWAY_API_KEY of $models_secret (the key is in no file of the repository)"
cat > "$work/e2e.values.yaml" <<EOF
image:
  repository: $operator_image_repository
  tag: $operator_image_tag
  pullPolicy: $operator_pull_policy
api:
  image:
    repository: $api_image_repository
    tag: $api_image_tag
    pullPolicy: $api_pull_policy
  config:
    oidc:
      issuer: $issuer
      audiences: [$audience]
      rolesClaim: $roles_claim
    defaults:
      # The Secret key every new agent reads its A2A bearer tokens from: the script's own Secret.
      a2aBearer:
        name: $bearer_secret
        key: AGENT_REGISTRY_AGENT_TOKEN
      allowFrom:
        - namespaceSelector:
            matchLabels:
              kubernetes.io/metadata.name: $ns
  networkPolicy:
    issuer:
      to:
        - ipBlock:
            cidr: $host_addr/32
      ports: [$issuer_port]
# K3b: the operator probes the stub MCP server on this machine, at the host's address, through exactly this peer and port. The
# chart turns the probe on with a non-empty toolProbe.to (toolProbe.enabled in the operator's configuration file) and keeps its DNS
# rule from values.yaml.
toolProbe:
  to:
    - ipBlock:
        cidr: $host_addr/32
  ports: [$mcp_port]
EOF
installed=1
helm upgrade --install aap-operator "$repo/deploy/operator" --namespace "$ns" -f "$here/api.values.yaml" -f "$work/e2e.values.yaml" \
  --wait --timeout 300s
ok "the operator and the API are Ready (/readyz of the API: the issuer's keys fetched, a ModelEndpoint listed under its own Role)"
[ "$(jp "deployment/$api_name" '{.status.readyReplicas}')" = 1 ] || die "the API has no ready replica"
pod=$(kubectl -n "$ns" get pod -l app.kubernetes.io/component=api -o jsonpath='{.items[0].metadata.name}')
[ "$(jp "pod/$pod" '{.spec.securityContext.runAsUser}')" = 65532 ] || die "the API pod does not run as 65532"
[ "$(jp "pod/$pod" '{.spec.containers[0].securityContext.readOnlyRootFilesystem}')" = true ] || die "the API's root filesystem is not read-only"
[ "$(jp "pod/$pod" '{.status.containerStatuses[0].ready}')" = true ] || die "the API container is not ready"
[ "$(jp "pod/$pod" '{.status.containerStatuses[0].restartCount}')" = 0 ] || die "the API container restarted"
[ "$(jp "pod/$pod" '{.spec.containers[0].lifecycle.preStop.sleep.seconds}')" = 5 ] || die "the API pod has no preStop sleep of 5 s"
ok "the API pod is Ready, ran as 65532 on a read-only root file system, did not restart, and has its preStop sleep (its effect on a rollout is not measured)"
# What the Role allows, asked of the API server as the API's service account: exactly crates/objects-kubernetes/tests/rbac.yaml.
for v in "create agentservices.agents.vymalo.com" "get agentservices.agents.vymalo.com" "list agentservices.agents.vymalo.com" \
         "patch agentservices.agents.vymalo.com" "delete agentservices.agents.vymalo.com" "create agentconfigs.agents.vymalo.com" \
         "patch modelendpoints.agents.vymalo.com" "delete toolproviders.agents.vymalo.com" "list externalsecrets.external-secrets.io"; do
  # shellcheck disable=SC2086
  [ "$(can $v -n "$ns")" = yes ] || die "the API may not: $v"
done
for v in "get secrets" "list secrets" "create secrets" "get externalsecrets.external-secrets.io" "watch agentservices.agents.vymalo.com" \
         "update agentservices.agents.vymalo.com" "patch agentservices.agents.vymalo.com --subresource=status" \
         "patch agentservices.agents.vymalo.com --subresource=finalizers" "create deployments.apps" "create statefulsets.apps" \
         "create pods" "delete pods" "create networkpolicies.networking.k8s.io" "create clusterroles.rbac.authorization.k8s.io"; do
  # shellcheck disable=SC2086
  [ "$(can $v -n "$ns")" = no ] || die "the API may: $v"
done
[ "$(can list agentservices.agents.vymalo.com -n kube-system)" = no ] || die "the API may list agentservices in kube-system"
[ "$(can list agentservices.agents.vymalo.com --all-namespaces)" = no ] || die "the API may list agentservices in every namespace"
ok "the API's service account has the Role's rights and none on Secrets, none on workloads, none outside $ns"
[ "$(kubectl -n "$ns" get networkpolicy "$api_name" -o json | jq -c --arg cidr "$host_addr/32" --argjson port "$issuer_port" \
  '([.spec.egress[].to[]? | select(.ipBlock) | .ipBlock.cidr] == [$cidr]) and (([.spec.egress[].ports[]?.port] | index($port)) != null)')" = true ] \
  || die "the API's NetworkPolicy has no egress rule for the issuer at $host_addr:$issuer_port"
ok "the API's NetworkPolicy is installed, with one rule to $host_addr/32 on port $issuer_port for the issuer"

step "3. the API, through a port-forward, with tokens of the issuer"
start_forward
ok "the API answers at $base"
api - GET /v1/me
expect_problem 401 missing-token "no token"
[ -n "$(header www-authenticate)" ] || die "a 401 carries no WWW-Authenticate"
api not-a-token GET /v1/me
expect_problem 401 invalid-token "a token that is not one"
as nobody "" GET /v1/me
expect 200 "a token that holds nothing, /v1/me"
[ "$(jq -c .permissions "$work/body")" = '[]' ] || die "a person with no permission holds some: $(cat "$work/body")"
as nobody "" GET /v1/agents
expect_problem 403 forbidden "the list with no permission"
[ "$(jq -r .permission "$work/body")" = platform:agents.read ] || die "the 403 does not name the permission: $(cat "$work/body")"
as reader platform:agents.read GET /v1/me
expect 200 "/v1/me"
[ "$(jq -c .permissions "$work/body")" = '["platform:agents.read"]' ] || die "/v1/me says $(cat "$work/body")"
as reader platform:agents.read GET /v1/info
expect 200 "/v1/info"
[ "$(jq -r .namespace "$work/body")" = "$ns" ] || die "/v1/info names the namespace '$(jq -r .namespace "$work/body")'"
[ "$(jq -r .offerLabel "$work/body")" = agents.vymalo.com/offer ] || die "/v1/info names the offer label '$(jq -r .offerLabel "$work/body")'"
as reader platform:agents.read GET /v1/agents
expect 200 "the list"
[ "$(jq -c .agents "$work/body")" = '[]' ] || die "the cluster has agents the script did not make: $(cat "$work/body")"
as reader platform:agents.read GET /v1/secret-keys
expect_problem 403 forbidden "the offered keys without platform:secrets.pick"
[ "$(jq -r .permission "$work/body")" = platform:secrets.pick ] || die "the 403 does not name platform:secrets.pick: $(cat "$work/body")"
as picker platform:secrets.pick GET /v1/secret-keys
expect 200 "the offered keys"
jq -e --arg secret "$models_secret" --arg offer "$offer" '.keys | map(select(.secret == $secret and .key == "GATEWAY_API_KEY" and .externalSecret == $offer)) | length == 1' "$work/body" >/dev/null \
  || die "the ExternalSecret's key is not offered: $(cat "$work/body")"
ok "401 without a valid token, 403 naming the permission, /v1/me, /v1/info; the key of the ExternalSecret is offered (read under the Role, with no right on Secrets)"

step "4. a model endpoint, then a folder agent, created through the API"
objects_made=1
model_form=$(jq -n --arg name "$model" --arg secret "$models_secret" '{name: $name, title: "E2E gateway", baseUrl: {value: "http://model.invalid/v1"},
  apiKey: {secret: $secret, key: "GATEWAY_API_KEY"}, models: ["e2e-model"]}')
as modeler platform:models.write PUT "/v1/models/$model" -H 'If-None-Match: *' -H 'Content-Type: application/json' -d "$model_form"
expect_problem 403 forbidden "a model that names a secret key, without platform:secrets.pick"
[ "$(jq -r .permission "$work/body")" = platform:secrets.pick ] || die "the 403 does not name platform:secrets.pick: $(cat "$work/body")"
gone "modelendpoint/$model" || die "a refused write created the model"
as modeler "platform:models.write,platform:secrets.pick" PUT "/v1/models/$model" -H 'If-None-Match: *' -H 'Content-Type: application/json' -d "$model_form"
expect 201 "create the model"
[ -n "$(header etag)" ] || die "the model was created with no ETag"
model_created_etag=$(header etag)
[ "$(jp "modelendpoint/$model" '{.metadata.labels.app\.kubernetes\.io/managed-by}')" = dashboard.agents.vymalo.com ] || die "the model has not the dashboard's label"
[ "$(jp "modelendpoint/$model" '{.spec.apiKeySecretRef.name}/{.spec.apiKeySecretRef.key}')" = "$models_secret/GATEWAY_API_KEY" ] || die "the model does not name the Secret key"
ok "the model endpoint is created (201, with an ETag), by reference to $models_secret/GATEWAY_API_KEY, and not without platform:secrets.pick"

form=$(agent_form "E2E chat")
all_agents=platform:agents.read,platform:agents.write
as writer "$all_agents" PUT "/v1/agents/$agent" -H 'Content-Type: application/json' -d "$form"
expect_problem 428 precondition-required "a write with no precondition"
gone "agentservice/$agent" || die "a write with no precondition created the agent"
as reader platform:agents.read PUT "/v1/agents/$agent" -H 'If-None-Match: *' -H 'Content-Type: application/json' -d "$form"
expect_problem 403 forbidden "a write by a reader"
[ "$(jq -r .permission "$work/body")" = platform:agents.write ] || die "the 403 does not name platform:agents.write: $(cat "$work/body")"
elsewhere=$(agent_form "E2E chat" "evil.example/agent:1")
as writer "$all_agents" PUT "/v1/agents/$agent" -H 'If-None-Match: *' -H 'Content-Type: application/json' -d "$elsewhere"
expect_problem 422 validation "an image of a registry the deployment does not allow"
jq -e '.errors | map(select(.field == "image")) | length == 1' "$work/body" >/dev/null || die "the 422 does not name the field image: $(cat "$work/body")"
gone "agentservice/$agent" || die "a refused image created the agent"
ok "no precondition is 428, a reader is 403 naming platform:agents.write, an image from evil.example is 422 on the field image: nothing was written"
as writer "$all_agents" PUT "/v1/agents/$agent" -H 'If-None-Match: *' -H 'Content-Type: application/json' -d "$form"
expect 201 "create the folder agent"
[ "$(header location)" = "/v1/agents/$agent" ] || die "the Location is '$(header location)'"
[ -n "$(header etag)" ] || die "the agent was created with no ETag"
[ "$(jq -r .managedBy "$work/body")" = dashboard ] || die "the created agent is managed by $(jq -r .managedBy "$work/body")"
[ "$(jp "agentservice/$agent" '{.metadata.labels.app\.kubernetes\.io/managed-by}')" = dashboard.agents.vymalo.com ] || die "the AgentService has not the dashboard's label"
[ "$(jp "agentconfig/$agent" '{.metadata.labels.app\.kubernetes\.io/managed-by}')" = dashboard.agents.vymalo.com ] || die "the AgentConfig has not the dashboard's label"
kubectl -n "$ns" get agentservice "$agent" --show-managed-fields -o json | jq -e '[.metadata.managedFields[].manager] | index("agents.vymalo.com/dashboard") != null' >/dev/null \
  || die "the API's field manager agents.vymalo.com/dashboard owns nothing of the AgentService"
[ "$(jp "agentconfig/$agent" '{.spec.model.endpointRef.name}')" = "$model" ] || die "the AgentConfig does not name the model by reference"
[ "$(jp "agentconfig/$agent" '{.spec.environment.image.ref}')" = "$agent_image" ] || die "the AgentConfig does not pin the image '$agent_image'"
as writer "$all_agents" PUT "/v1/agents/$agent" -H 'If-None-Match: *' -H 'Content-Type: application/json' -d "$form"
expect_problem 409 already-exists "a second create"
ok "the agent is created (201, Location, ETag), under the field manager and the label of the dashboard, the model by reference; a second create is 409"

step "5. the operator makes it Ready, and the API lists and reads it"
start=$(date +%s)
deadline=$((start + ready_timeout))
blocked=0
while :; do
  as reader platform:agents.read GET /v1/agents
  expect 200 "the list"
  row=$(agent_row)
  [ -n "$row" ] || die "the agent is not listed"
  state=$(printf '%s' "$row" | jq -r .state)
  [ "$state" != ready ] || break
  [ "$(date +%s)" -lt "$deadline" ] || die "the agent is not ready after ${ready_timeout}s (state: $state): $row"
  # Blocked is the operator refusing the spec or a missing object: waiting does not help. Three looks in a row (a pass that runs before the
  # operator sees the config is not a refusal).
  if [ "$state" = blocked ]; then blocked=$((blocked + 1)); else blocked=0; fi
  [ "$blocked" -lt 3 ] || die "the agent is blocked: $(printf '%s' "$row" | jq -c .conditions)"
  printf '%s\n' "     $(( $(date +%s) - start ))s: $state, pod: $(kubectl -n "$ns" get pod -l "app.kubernetes.io/instance=$agent" --no-headers 2>/dev/null | head -n 1 | tr -s ' ' | cut -d' ' -f2-3 || true)"
  sleep 5
done
ok "the agent is listed as ready after $(( $(date +%s) - start ))s"
printf '%s' "$row" | jq -e --arg n "$agent" '.name == $n and .kind == "folder" and .managedBy == "dashboard" and .title == "E2E chat"
  and .deleting == false and .suspend == false and .tags == ["e2e"] and .audience == ["agent.use:\($n)"] and (.configDigest | type == "string")' >/dev/null \
  || die "the row is not what was created: $row"
[ "$(jp "agentservice/$agent" '{.status.state}')" = Ready ] || die "the AgentService is not Ready for kubectl: $(jp "agentservice/$agent" '{.status}')"
for c in ConfigResolved StoreReady RuntimeReady Ready; do
  [ "$(jp "agentservice/$agent" "{.status.conditions[?(@.type==\"$c\")].status}")" = True ] || die "condition $c is not True"
done
[ "$(jp "deployment/$agent" '{.status.availableReplicas}')" = 1 ] || die "the agent's Deployment has no available replica"
[ "$(jp "deployment/$agent" '{.spec.template.spec.containers[0].image}')" = "$agent_image" ] || die "the agent does not run the stand-in image"
card=$(jp "agentservice/$agent" '{.status.endpoints.agentCard}')
[ "$card" = "http://$agent.$ns.svc:8080/.well-known/agent-card.json" ] || die "status.endpoints.agentCard is '$card'"
[ "$(req "$client_pod" "$card")" = 200 ] || die "GET $card is not 200"
ok "the operator's view agrees: the AgentService is Ready (four conditions True), its Deployment is Available on the stand-in, its card answers through the Service"

fresh_etag
agent_etag_a=$etag
jq -e --arg n "$agent" '.name == $n and .state == "ready" and (.representation.form.form.title == "E2E chat")
  and (.representation.form.form.model.endpoint | . == "'"$model"'") and (.status.state == "Ready") and has("configStatus")' "$work/body" >/dev/null \
  || die "the detail is not the agent: $(head -c 3000 "$work/body")"
as admin platform:agents.read GET "/v1/agents/$agent/yaml"
expect 200 "the YAML"
[ "$(header content-type)" = application/yaml ] || die "the YAML's content type is '$(header content-type)'"
for want in 'kind: AgentConfig' 'kind: AgentService' "$model"; do
  grep -qF -- "$want" "$work/body" || die "the YAML does not hold '$want'"
done
for lack in 'status:' 'managedFields' 'resourceVersion' "$sentinel"; do
  if grep -qF -- "$lack" "$work/body"; then die "the YAML holds '$lack'"; fi
done
# K8: the Events of the agent's objects, and the OpenAPI document. *Unverified until CI has run it* (it runs only there). A rollout always
# leaves events (the Deployment's ScalingReplicaSet, the ReplicaSet's SuccessfulCreate), so the list must not be empty: it is read again for
# at most 60 s, because the API server writes an Event a moment after the object changes. What is asserted holds whatever the cluster wrote:
# an object with `incomplete` and an `events` array, newest first, at most 100, **every event about an object of this agent** (its name is
# the agent's or starts with the agent's name and a dash: not `$agent` + anything), a type, a count, a message of at most 1 KiB with no
# control character, a time in the API's form and an attribution; and **one event is about the agent's own object, by its exact name or by uid**.
# shellcheck disable=SC2016  # $a is jq's own variable (--arg a), not the shell's
events_jq='(.events | type == "array" and length >= 1 and length <= 100) and (.incomplete | type == "boolean")
  and (.events | all(.[]; (.type == "Normal" or .type == "Warning") and (.by == "uid" or .by == "name")
       and (.object.name == $a or (.object.name | startswith($a + "-"))) and .count >= 1
       and (.message | length <= 1024 and (test("[[:cntrl:]]") | not)) and (.lastSeen | test("^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:]{8}Z$"))))
  and (.events | any(.[]; .by == "uid" or .object.name == $a))
  and ([.events[].lastSeen] == ([.events[].lastSeen] | sort | reverse))'
events_deadline=$(( $(date +%s) + 60 ))
while :; do
  as reader platform:agents.read GET "/v1/agents/$agent/events"
  expect 200 "the events of the agent"
  if jq -e --arg a "$agent" "$events_jq" "$work/body" >/dev/null 2>&1; then break; fi
  [ "$(date +%s)" -lt "$events_deadline" ] || die "the events are not an object with a newest-first, non-empty array of events of this agent after 60s: $(head -c 1500 "$work/body")"
  sleep 3
done
as nobody "" GET "/v1/agents/$agent/events"
expect_problem 403 forbidden "the events without platform:agents.read"
[ "$(jq -r .permission "$work/body")" = platform:agents.read ] || die "the 403 does not name platform:agents.read: $(cat "$work/body")"
as reader platform:agents.read GET "/v1/agents/no-such-agent-e2e/events"
expect_problem 404 not-found "the events of an agent that is not there"
as reader platform:agents.read GET /v1/openapi.json
expect 200 "the OpenAPI document"
jq -e '.openapi == "3.1.0" and (.paths | has("/v1/agents/{name}/events")) and (.paths["/v1/agents/{name}/events"].get["x-permission"] == "platform:agents.read")' "$work/body" >/dev/null \
  || die "the OpenAPI document does not describe the events route: $(head -c 600 "$work/body")"
as nobody "" GET /v1/openapi.json
expect_problem 403 forbidden "the OpenAPI document without platform:agents.read"
ok "the Events of the agent's objects (an array, newest first, each about this agent, 403 naming platform:agents.read without it, 404 for another name) and the OpenAPI document are served"

as reader platform:agents.read GET "/v1/models/$model"
expect 200 "read the model"
[ "$(jq -c .usedBy "$work/body")" = "[\"$agent\"]" ] || die "the model is used by $(jq -c .usedBy "$work/body"), not by the agent"
# K2: the operator's own status of the shared object, written a moment after the agent is Ready (its controller sees the agent's
# status change), read through the API from the object it already gets. Unverified until CI has run it: no kind exists where it was written.
status_deadline=$(( $(date +%s) + 60 ))
until [ "$(jq -c '.status.usedBy // empty' "$work/body")" = "[\"$agent\"]" ] \
  && jq -e '.status.conditions | map(select(.type == "AgentsReady" and .status == "True")) | length == 1' "$work/body" >/dev/null 2>&1; do
  [ "$(date +%s)" -lt "$status_deadline" ] || die "the model's status does not list the agent as its only user, Ready, after 60s: $(jq -c .status "$work/body")"
  sleep 3
  as reader platform:agents.read GET "/v1/models/$model"
  expect 200 "read the model's status"
done
jq -e '.status.conditions | map(select(.type == "Accepted" and .status == "True" and .reason == "Valid")) | length == 1' "$work/body" >/dev/null \
  || die "the model is not Accepted: $(jq -c .status "$work/body")"
jq -e '.status.conditions | map(select(.type == "InUse" and .status == "True" and .reason == "Referenced")) | length == 1' "$work/body" >/dev/null \
  || die "the model is not InUse: $(jq -c .status "$work/body")"
[ "$(jp "modelendpoint/$model" '{.status.usedBy[0]}')" = "$agent" ] || die "the ModelEndpoint's status on the cluster does not list the agent"
# A status holds names and reasons, never a value: not the Secret's, not a token.
if grep -qF -- "$sentinel" "$work/body"; then die "the model's status holds the Secret's value"; fi
ok "the model's status, written by the operator and read through GET /v1/models/$model, lists the agent as its only user (usedBy == [$agent]), is Accepted, InUse and AgentsReady, and holds no value"
# The token read at the create is still the model's after the operator's status writes (its token is the generation and the uid,
# not the resourceVersion): a replace with it, of what the model already says, is 200.
as modeler "platform:models.write,platform:secrets.pick" PUT "/v1/models/$model" -H "If-Match: $model_created_etag" -H 'Content-Type: application/json' -d "$model_form"
expect 200 "replace the model with the token read at its create, after the operator wrote its status"
ok "a status write by the operator does not make the token of a shared object stale: the replace with the token of the create is 200"
model_etag=$(header etag)
as modeler "platform:models.write,platform:secrets.pick" DELETE "/v1/models/$model" -H "If-Match: $model_etag"
expect_problem 409 referenced "a delete of the model the agent names"
[ "$(jq -r .agentCount "$work/body")" = 1 ] || die "the 409 does not count the agent: $(cat "$work/body")"
[ "$(jq -c 'has("agents")' "$work/body")" = false ] || die "the 409 names the agents to a person who may not read them: $(cat "$work/body")"
[ "$(jp "modelendpoint/$model" '{.metadata.name}')" = "$model" ] || die "a refused delete deleted the model"
ok "the detail holds the form, the status and the config's; the YAML has both objects and neither a status nor a managed field nor a value; the model says the agent uses it and is not deleted under it (409, the agent's name only to a reader)"

step "6. a replace and a delete, with their preconditions"
replaced=0
for attempt in 1 2 3 4 5; do
  fresh_etag
  as writer "$all_agents" PUT "/v1/agents/$agent" -H "If-Match: $etag" -H 'Content-Type: application/json' -d "$(agent_form 'E2E chat, renamed')"
  if [ "$code" = 200 ]; then replaced=1; break; fi
  # The operator writes its status: the tag moved between our read and our write, which is what a 412 is for. Read again.
  [ "$code" = 412 ] || die "the replace: wanted 200 or 412, got $code: $(head -c 600 "$work/body")"
  printf '%s\n' "     (412 on attempt $attempt: the operator wrote its status; reading again)"
  sleep 1
done
[ "$replaced" = 1 ] || die "five replaces in a row were 412"
[ -n "$(header etag)" ] || die "the replace answered with no ETag"
[ "$(jq -r .representation.form.form.title "$work/body")" = 'E2E chat, renamed' ] || die "the replace did not rename the agent"
[ "$(jp "agentservice/$agent" '{.spec.registry.title}')" = 'E2E chat, renamed' ] || die "the AgentService was not renamed"
as writer "$all_agents" PUT "/v1/agents/$agent" -H "If-Match: $agent_etag_a" -H 'Content-Type: application/json' -d "$(agent_form 'E2E chat, stale')"
expect_problem 412 stale "a replace with the ETag of before the first one"
[ "$(jp "agentservice/$agent" '{.spec.registry.title}')" = 'E2E chat, renamed' ] || die "a stale replace changed the agent"
as writer "$all_agents" DELETE "/v1/agents/$agent"
expect_problem 428 precondition-required "a delete with no If-Match"
as writer "$all_agents" DELETE "/v1/agents/$agent" -H "If-Match: $agent_etag_a"
expect_problem 412 stale "a delete with a stale ETag"
[ "$(jp "agentservice/$agent" '{.metadata.name}')" = "$agent" ] || die "a refused delete deleted the agent"
ok "a replace with the current ETag is 200 and renames both objects; with the old one it is 412 and changes nothing; a delete with no If-Match is 428 and with the old one 412"

deleted=0
for attempt in 1 2 3 4 5; do
  fresh_etag
  as writer "$all_agents" DELETE "/v1/agents/$agent" -H "If-Match: $etag"
  case $code in
    202 | 204) deleted=1; break ;;
    412) printf '%s\n' "     (412 on attempt $attempt: the operator wrote its status; reading again)"; sleep 1 ;;
    *) die "the delete: wanted 202 or 204, got $code: $(head -c 600 "$work/body")" ;;
  esac
done
[ "$deleted" = 1 ] || die "five deletes in a row were 412"
delete_code=$code
ok "the delete is accepted ($delete_code)"
orphan_removed=0
if [ "$delete_code" = 204 ]; then
  # 204: the API saw the service go within its wait (DELETE_WAIT, 5 s) and deleted the config after it. Both are gone.
  until_ok "$gone_timeout" "the AgentService and the AgentConfig to be gone (the operator's finalizer, then the API's last step)" \
    gone "agentservice/$agent" "agentconfig/$agent"
else
  # 202: the operator's finalizer took longer than the API waits for it. The API returns, the agent is `deleting`, and the config is not
  # deleted by it: the operator finishes later and the config stays behind as an orphan (aap-objects-kubernetes, "A delete"). The service
  # must go; the config is then removed here, so that the run ends clean and the model can go.
  jq -e --arg n "$agent" '.name == $n and .deleting == true' "$work/body" >/dev/null \
    || die "the delete was 202 and its body does not say that the agent is being deleted: $(head -c 600 "$work/body")"
  until_ok "$gone_timeout" "the AgentService to be gone (the operator's finalizer)" gone "agentservice/$agent"
  if gone "agentconfig/$agent"; then
    printf '%s\n' "     (the config is gone too: the operator was done before the API looked again)"
  else
    printf '%s\n' "::warning::the delete was 202: the operator's finalizer took longer than the API waits for it (5 s), so the AgentConfig $agent stays behind as an orphan (D5); the script removes it with kubectl"
    kubectl -n "$ns" delete "agentconfig/$agent" --ignore-not-found --wait=true --timeout=60s
    orphan_removed=1
  fi
fi
until_ok 120 "the Deployment, the Service and the pod of the agent to be gone" gone "deployment/$agent" "service/$agent"
until_ok 120 "the pod of the agent to be gone" no_agent_pod
as reader platform:agents.read GET "/v1/agents/$agent"
expect_problem 404 not-found "the deleted agent"
as reader platform:agents.read GET /v1/agents
expect 200 "the list"
[ "$(jq -c .agents "$work/body")" = '[]' ] || die "the deleted agent is still listed: $(cat "$work/body")"
if [ "$orphan_removed" = 1 ]; then
  ok "the AgentService, its Deployment, Service and pod are gone, the listing is empty and the agent is 404; the AgentConfig was an orphan (the delete was 202) and the script removed it"
else
  ok "the AgentService and the AgentConfig, the Deployment, the Service and the pod of the agent are gone, the listing is empty and the agent is 404"
fi
as reader platform:agents.read GET "/v1/models/$model"
expect 200 "read the model"
[ "$(jq -c .usedBy "$work/body")" = '[]' ] || die "the model is still used by $(jq -c .usedBy "$work/body")"
model_etag=$(header etag)
as modeler "platform:models.write,platform:secrets.pick" DELETE "/v1/models/$model" -H "If-Match: $model_etag"
expect 204 "delete the model, now that no agent names it"
gone "modelendpoint/$model" || die "the model is still there"
ok "no agent names the model any more: its delete is 204"

step "6a. a ToolProvider, probed by the operator (K3b)"
# The provider form: the stub MCP server's URL and no header, so the operator probes it. The API passes the status through, so the
# tools the stub lists and the `Reachable` condition are read here, through the deployed API.
tool_form=$(jq -n --arg name e2e-mcp --arg url "$mcp_server_url" '{
  name: $name, title: "E2E MCP", url: $url, headers: {}, tools: [], optional: false
}')
tooler_tk=$(tok tooler "platform:toolproviders.write,platform:agents.read,platform:secrets.pick")
api "$tooler_tk" PUT "/v1/tool-servers/e2e-mcp" -H 'If-None-Match: *' -H 'Content-Type: application/json' -d "$tool_form"
expect 201 "create the tool provider"
[ -n "$(header etag)" ] || die "the tool provider was created with no ETag"
probed=0
n=0
while [ "$n" -lt 60 ]; do
  api "$tooler_tk" GET "/v1/tool-servers/e2e-mcp"
  expect 200 "read the tool provider"
  if [ "$(jq -r '.status.conditions[]? | select(.type == "Reachable") | .status' "$work/body" 2>/dev/null)" = True ]; then
    probed=1
    break
  fi
  n=$((n + 1))
  sleep 2
done
[ "$probed" = 1 ] || die "the operator did not probe e2e-mcp: $(head -c 600 "$work/body")"
[ "$(jq -r '.status.conditions[]? | select(.type == "Reachable") | .reason' "$work/body")" = Probed ] \
  || die "Reachable is not Probed: $(head -c 600 "$work/body")"
[ "$(jq -c '.status.probe.tools' "$work/body")" = '["get_pod","list_namespaces","list_pods"]' ] \
  || die "the tools are not the stub's: $(head -c 600 "$work/body")"
ok "the operator probed the stub MCP server through toolProbe: Reachable True, Probed, tools get_pod, list_namespaces, list_pods"

# A provider that names a header: the operator reads no Secret, so it is `Unknown`, `NeedsHeader`, and it is not probed.
header_form=$(jq -n --arg name e2e-mcp-header --arg url "$mcp_server_url" --arg secret "$models_secret" '{
  name: $name, title: "E2E MCP with a header", url: $url,
  headers: {Authorization: {prefix: "Bearer ", secret: {secret: $secret, key: "GATEWAY_API_KEY"}}},
  tools: [], optional: false
}')
api "$tooler_tk" PUT "/v1/tool-servers/e2e-mcp-header" -H 'If-None-Match: *' -H 'Content-Type: application/json' -d "$header_form"
expect 201 "create the tool provider that names a header"
unknown=0
n=0
while [ "$n" -lt 60 ]; do
  api "$tooler_tk" GET "/v1/tool-servers/e2e-mcp-header"
  expect 200 "read the tool provider that names a header"
  if [ "$(jq -r '.status.conditions[]? | select(.type == "Reachable") | .status' "$work/body" 2>/dev/null)" = Unknown ]; then
    unknown=1
    break
  fi
  n=$((n + 1))
  sleep 2
done
[ "$unknown" = 1 ] || die "the header provider was not reported Unknown: $(head -c 600 "$work/body")"
[ "$(jq -r '.status.conditions[]? | select(.type == "Reachable") | .reason' "$work/body")" = NeedsHeader ] \
  || die "the reason is not NeedsHeader: $(head -c 600 "$work/body")"
[ "$(jq -r '.status.probe // "none"' "$work/body")" = none ] \
  || die "a provider that needs a header has probe tools: $(head -c 600 "$work/body")"
ok "a provider that names a header is Reachable Unknown, reason NeedsHeader, with no probe tools (the operator read no Secret)"
for name in e2e-mcp e2e-mcp-header; do
  api "$tooler_tk" GET "/v1/tool-servers/$name"
  expect 200 "read $name"
  etag=$(header etag)
  api "$tooler_tk" DELETE "/v1/tool-servers/$name" -H "If-Match: $etag"
  expect 204 "delete $name"
done
ok "both tool providers are deleted with their ETags"

step "6b. aapctl against the deployed API"
# K9b-1. It passed in CI (run 43706119020 at 970afa0, verified 2026-11-15); no container daemon and no kind exist where it was written (the command
# line it drives is held by bin/cli/tests/remote.rs against the same router over the Memory ports). The command line is a second client of the
# API's contract: a model from a file (it names a Secret key, so the token holds platform:secrets.pick), an agent that the API made and `aapctl
# export` printed, deleted with `--wait` and made again from that file by `aapctl apply` (the create compares the file's deployment part with the
# server's defaults, which are the ones that made it), Ready, applied again with nothing to write, a stale `--if-match` that is exit 3, a token
# without platform:agents.write that is exit 4 naming it, a token kept in a file of mode 0600, and the deletes. Every token comes from the
# issuer and is in $work/tokens; every byte aapctl says, `--verbose` trace included, is in $work/seen, which step 7 reads for them and for the secret.
# aapctl_run <AAPCTL_TOKEN (may be empty)> <args...>: the status is in $ctl_code, stdout in $work/ctl.out and stderr in $work/ctl.err. The server is the
# port-forward, the configuration file is this run's own, the proxy variables are dropped (the runner may set one; aapctl never sends a plain-http
# loopback request, which the port-forward is, through a proxy, since the review of K9b-1, and dropping them keeps this step from depending on that rule)
# and standard input is the caller's.
aapctl_run() {
  art=$1; shift
  ctl_code=0
  env -u HTTPS_PROXY -u https_proxy -u HTTP_PROXY -u http_proxy -u ALL_PROXY -u all_proxy NO_PROXY=127.0.0.1,localhost AAPCTL_TOKEN="$art" \
    "$aapctl_bin" "$@" --server "$base" --config "$work/aapctl.yaml" --verbose > "$work/ctl.out" 2> "$work/ctl.err" || ctl_code=$?
  cat "$work/ctl.out" "$work/ctl.err" >> "$work/seen"
}
ctl() { aapctl_run "$@" < /dev/null; }
# ctl_as <subject> <permission,...> <args...>: a fresh token for that person (they last five minutes, and a wait is longer).
ctl_as() {
  cwho=$1; cperms=$2; shift 2
  ctk=$(tok "$cwho" "$cperms")
  ctl "$ctk" "$@"
}
expect_ctl() { # expect_ctl <exit code> <what>
  [ "$ctl_code" = "$1" ] || die "$2: wanted exit $1, got $ctl_code: $(redact < "$work/ctl.err" | head -c 800)"
}
expect_ctl_out() { # expect_ctl_out <the one line of stdout> <what>
  [ "$(cat "$work/ctl.out")" = "$1" ] || die "$2: wanted '$1', got '$(head -c 300 "$work/ctl.out")'"
}
ctl_everything=platform:agents.read,platform:agents.write,platform:models.write,platform:secrets.pick

# The model, from a file: a create, and then nothing to write.
cat > "$work/aapctl-model.yaml" <<EOF
apiVersion: agents.vymalo.com/v1alpha1
kind: ModelEndpoint
metadata:
  name: $model
  namespace: $ns
spec:
  title: E2E gateway
  baseUrl:
    value: http://model.invalid/v1
  apiKeySecretRef:
    name: $models_secret
    key: GATEWAY_API_KEY
  models:
    - e2e-model
EOF
ctl_as aapctl-writer "$ctl_everything" apply -f "$work/aapctl-model.yaml"
expect_ctl 0 "apply the model"
expect_ctl_out "model/$model created" "apply the model"
[ "$(jp "modelendpoint/$model" '{.metadata.labels.app\.kubernetes\.io/managed-by}')" = dashboard.agents.vymalo.com ] || die "aapctl's model has not the dashboard's label"
ctl_as aapctl-writer "$ctl_everything" apply -f "$work/aapctl-model.yaml"
expect_ctl 0 "apply the model again"
expect_ctl_out "model/$model unchanged" "apply the model again"
if grep -q '^> PUT' "$work/ctl.err"; then die "applying an unchanged model sent a PUT: $(redact < "$work/ctl.err" | head -c 600)"; fi
ctl_as aapctl-reader platform:agents.read get models -o json
expect_ctl 0 "list the models"
jq -e --arg m "$model" '.models | map(.name) | index($m) != null' "$work/ctl.out" >/dev/null || die "aapctl does not list the model: $(head -c 600 "$work/ctl.out")"
ok "aapctl applies the model from a file (created, then unchanged with no PUT) and lists it"

# The agent: the API makes it, `export` prints it, `delete --wait` takes it away, `apply` makes it again from the file.
as writer "$all_agents" PUT "/v1/agents/$agent" -H 'If-None-Match: *' -H 'Content-Type: application/json' -d "$(agent_form 'E2E aapctl chat')"
expect 201 "create the agent for aapctl to export"
ctl_as aapctl-reader platform:agents.read export agent "$agent"
expect_ctl 0 "export the agent"
cp "$work/ctl.out" "$work/aapctl-agent.yaml"
for want in 'kind: AgentConfig' 'kind: AgentService' "$model" 'E2E aapctl chat'; do
  grep -qF -- "$want" "$work/aapctl-agent.yaml" || die "the export does not hold '$want'"
done
ctl_as aapctl-writer "$ctl_everything" delete agent "$agent" --wait --timeout "$gone_timeout"
expect_ctl 0 "delete the agent with --wait"
gone "agentservice/$agent" || die "aapctl delete --wait returned and the AgentService is still there"
until_ok 120 "the agent's Deployment and Service to be gone" gone "deployment/$agent" "service/$agent"
ctl_as aapctl-writer "$ctl_everything" apply -f "$work/aapctl-agent.yaml"
expect_ctl 0 "apply the exported agent"
expect_ctl_out "agent/$agent created" "apply the exported agent"
[ "$(jp "agentservice/$agent" '{.metadata.labels.app\.kubernetes\.io/managed-by}')" = dashboard.agents.vymalo.com ] || die "the agent aapctl made has not the dashboard's label"
start=$(date +%s)
deadline=$((start + ready_timeout))
while :; do
  ctl_as aapctl-reader platform:agents.read get agent "$agent" -o json
  expect_ctl 0 "read the agent"
  state=$(jq -r .state "$work/ctl.out")
  [ "$state" != ready ] || break
  [ "$(date +%s)" -lt "$deadline" ] || die "the agent aapctl made is not ready after ${ready_timeout}s (state: $state)"
  printf '%s\n' "     $(( $(date +%s) - start ))s: $state"
  sleep 5
done
ctl_as aapctl-writer "$ctl_everything" apply -f "$work/aapctl-agent.yaml"
expect_ctl 0 "apply the agent again"
expect_ctl_out "agent/$agent unchanged" "apply the agent again"
if grep -q '^> PUT' "$work/ctl.err"; then die "applying an unchanged agent sent a PUT: $(redact < "$work/ctl.err" | head -c 600)"; fi
ok "the agent the API made, aapctl exported, deleted with --wait and made again from that file is ready, and applying it again writes nothing"

# A tag that is stale is exit 3 and never a write; a person without platform:agents.write is exit 4 and the 403 names it.
ctl_as aapctl-reader platform:agents.read get agent "$agent" -o etag
expect_ctl 0 "the agent's tag"
old_tag=$(cat "$work/ctl.out")
[ -n "$old_tag" ] || die "aapctl printed no tag"
moved=0
for attempt in 1 2 3 4 5; do
  fresh_etag
  as writer "$all_agents" PUT "/v1/agents/$agent" -H "If-Match: $etag" -H 'Content-Type: application/json' -d "$(agent_form 'E2E aapctl chat, moved')"
  if [ "$code" = 200 ]; then moved=1; break; fi
  [ "$code" = 412 ] || die "moving the agent: wanted 200 or 412, got $code: $(head -c 600 "$work/body")"
  printf '%s\n' "     (412 on attempt $attempt: the operator wrote its status; reading again)"
  sleep 1
done
[ "$moved" = 1 ] || die "five replaces in a row were 412"
ctl_as aapctl-writer "$ctl_everything" apply -f "$work/aapctl-agent.yaml" --if-match "$old_tag"
expect_ctl 3 "apply with the tag of before the change"
grep -q '412 stale' "$work/ctl.err" || die "the stale apply does not say 412 stale: $(redact < "$work/ctl.err" | head -c 600)"
[ "$(jp "agentservice/$agent" '{.spec.registry.title}')" = 'E2E aapctl chat, moved' ] || die "a stale apply changed the agent"
ctl_as aapctl-writer "$ctl_everything" apply -f "$work/aapctl-agent.yaml"
expect_ctl 0 "apply without a tag"
expect_ctl_out "agent/$agent configured" "apply without a tag"
[ "$(jp "agentservice/$agent" '{.spec.registry.title}')" = 'E2E aapctl chat' ] || die "apply did not put the file's title back"
sed 's/E2E aapctl chat/E2E aapctl edited/' "$work/aapctl-agent.yaml" > "$work/aapctl-agent-edited.yaml"
grep -qF 'E2E aapctl edited' "$work/aapctl-agent-edited.yaml" || die "the edited copy of the file has no new title"
ctl_as aapctl-reader platform:agents.read apply -f "$work/aapctl-agent-edited.yaml"
expect_ctl 4 "apply by a reader"
grep -q 'platform:agents.write' "$work/ctl.err" || die "the refusal does not name platform:agents.write: $(redact < "$work/ctl.err" | head -c 600)"
[ "$(jp "agentservice/$agent" '{.spec.registry.title}')" = 'E2E aapctl chat' ] || die "a refused apply changed the agent"
ok "a stale --if-match is exit 3 (412 stale) and writes nothing, apply with no tag puts the file back (configured), a reader is exit 4 naming platform:agents.write"

# A token kept in a file: written by `login --token-stdin` (the server has to accept it), 0600, used by the next commands, forgotten by `logout`.
# The token is read from a file and not from a pipe: a pipeline would run aapctl_run in a subshell, and $ctl_code would stay the last command's.
ltk=$(tok aapctl-login platform:agents.read)
(umask 077 && printf '%s\n' "$ltk" > "$work/aapctl-login.token")
aapctl_run "" login --token-stdin < "$work/aapctl-login.token"
rm -f "$work/aapctl-login.token"
expect_ctl 0 "login --token-stdin"
[ -f "$work/aapctl.yaml" ] || die "login wrote no configuration file"
[ "$(stat -c %a "$work/aapctl.yaml" 2>/dev/null || stat -f %Lp "$work/aapctl.yaml")" = 600 ] || die "the configuration file is not mode 0600"
ctl "" whoami
expect_ctl 0 "whoami with the kept token"
grep -qF 'platform:agents.read' "$work/ctl.out" || die "whoami does not list the permission: $(head -c 400 "$work/ctl.out")"
ctl "" logout
expect_ctl 0 "logout"
ctl "" whoami
expect_ctl 4 "whoami after logout"
ok "login --token-stdin keeps the token in a file of mode 0600, whoami uses it and logout forgets it (exit 4 after)"

# The deletes, with aapctl: the agent (waited for), then the model it named.
ctl_as aapctl-writer "$ctl_everything" delete agent "$agent" --wait --timeout "$gone_timeout"
expect_ctl 0 "delete the agent"
until_ok "$gone_timeout" "the AgentService, its Deployment and Service to be gone" gone "agentservice/$agent" "deployment/$agent" "service/$agent"
until_ok 120 "the pod of the agent to be gone" no_agent_pod
if ! gone "agentconfig/$agent"; then
  # The delete was 202 and the config stays behind as an orphan (D5), as in step 6: removed here so that the model can go and the run ends clean.
  kubectl -n "$ns" delete "agentconfig/$agent" --ignore-not-found --wait=true --timeout=60s
fi
ctl_as aapctl-writer "$ctl_everything" delete model "$model"
expect_ctl 0 "delete the model"
gone "modelendpoint/$model" || die "aapctl delete model returned and the model is still there"
ok "aapctl deletes the agent (waiting for the operator's finalizer) and then the model"

step "7. the NetworkPolicy, and nothing secret anywhere"
as_pod() { # as_pod <pod> <token>: GET /v1/me from a pod, through the Service
  req "$1" -H "Authorization: Bearer $2" "http://$api_name.$ns.svc:8080/v1/me"
}
tk=$(tok pod-client platform:agents.read)
[ "$(as_pod "$client_pod" "$tk")" = 200 ] || die "a pod the API's NetworkPolicy names cannot reach the API through its Service"
kubectl -n "$ns" exec "$client_pod" -- cat /tmp/b > "$work/pod-body"
cat "$work/pod-body" >> "$work/seen"
jq -e '.permissions == ["platform:agents.read"]' "$work/pod-body" >/dev/null || die "the API answered a pod with something else than /v1/me"
ok "a pod the API's NetworkPolicy names (aap-e2e/client) reaches the API through its Service, with a token"
# The pod the policy does not name has a network: it reaches the issuer, which no policy of this namespace selects. So a refusal by the API's
# policy is the only way it is not answered.
[ "$(req "$stranger_pod" "$issuer/.well-known/openid-configuration")" = 200 ] \
  || die "the pod that the API's NetworkPolicy does not name cannot reach the issuer either: its network does not work, so it proves nothing about the policy"
stranger_status=$(as_pod "$stranger_pod" "$tk")
if [ "${AAP_E2E_CNI_MAY_IGNORE_POLICIES:-}" = 1 ]; then
  # Only for a cluster whose network plugin is known not to enforce NetworkPolicies. kind's (kindnet) does, so CI does not set this.
  case $stranger_status in
    000) ok "a pod the API's NetworkPolicy does not name cannot reach the API (status 000): the cluster enforces NetworkPolicies" ;;
    [0-9][0-9][0-9])
      printf '%s\n' "::warning::a pod that the API's NetworkPolicy does not name read the API (status $stranger_status): this cluster does not enforce NetworkPolicies and AAP_E2E_CNI_MAY_IGNORE_POLICIES=1 says that is expected, so the policy is installed and valid and its enforcement is not proven here"
      ok "NetworkPolicies are NOT enforced here (AAP_E2E_CNI_MAY_IGNORE_POLICIES=1): the policy is installed and valid, and its enforcement is not proven"
      ;;
    *) die "the pod that the API's NetworkPolicy does not name could not be asked (no status): $stranger_pod" ;;
  esac
else
  # kind's network plugin, kindnet, enforces NetworkPolicies. A 401 or a 5xx is the API answering: the request got through.
  [ "$stranger_status" = 000 ] \
    || die "a pod that the API's NetworkPolicy does not name was not refused: status '${stranger_status:-none}', wanted 000 (the connection dropped). The policy is not enforced here, or does not select the API; AAP_E2E_CNI_MAY_IGNORE_POLICIES=1 accepts a cluster whose network plugin has no NetworkPolicy support"
  ok "a pod the API's NetworkPolicy does not name cannot reach the API (status 000) though it reaches the issuer: the cluster enforces NetworkPolicies, and the API's three egress rules and its ingress rule were enough for it to be Ready"
fi
# The logs, as plain text: tracing-subscriber writes colour codes unless it is told not to, and a pod is not a terminal.
# A log counts only if `kubectl logs` SUCCEEDED, it is not empty, and it holds a line that only a real log of that component has: a log that could not be
# read, or is another pod's, or is the cluster's error, would hold no secret and no panic, and every check below would pass on it.
esc=$(printf '\033')
# read_log <deployment> <file> <text only that component's log holds> <what that line is>
read_log() {
  kubectl -n "$ns" logs "deployment/$1" --tail=-1 > "$work/$2.raw" 2> "$work/$2.err" \
    || die "kubectl logs deployment/$1 failed, so its log was not read: $(head -c 400 "$work/$2.err")"
  sed "s/${esc}\[[0-9;]*m//g" "$work/$2.raw" > "$work/$2"
  [ -s "$work/$2" ] || die "the log of deployment/$1 is empty (kubectl's stderr: '$(head -c 300 "$work/$2.err")')"
  grep -qF -- "$3" "$work/$2" \
    || die "the log of deployment/$1 does not hold $4 ($3), so it is not the log of that component or the component did not start: $(redact < "$work/$2" | head -c 600)"
}
read_log "$api_name" api.log '"route":"/v1/agents"' "a request line for /v1/agents"
read_log aap-operator operator.log 'the caches are synced' "the line the operator logs when its caches have listed the cluster"
for f in api.log operator.log seen; do
  if grep -qF -- "$sentinel" "$work/$f"; then die "the value of the model's API key is in $f"; fi
done
if [ -s "$work/tokens" ] && grep -qF -f "$work/tokens" "$work/api.log" "$work/operator.log" "$work/seen"; then
  die "a token the issuer minted (or its payload or its signature) is in the API's log, the operator's log or an answer"
fi
# The Rust panic message, and not the words: a third party's log (a dependency's, a library's) may say "panic" or "backtrace" in a harmless sentence.
if grep -q 'panicked at' "$work/api.log"; then die "the API's log holds a panic ('panicked at')"; fi
ok "the secret value is in no answer, header or log ($(wc -c < "$work/seen") bytes of answers read; the API's and the operator's logs, each read by a kubectl logs that succeeded and holds a line of its own component), no token minted by this run is in either log or in an answer, and the API's log has a line per request and no panic"

printf '\nPlatform API end-to-end passed\n'
