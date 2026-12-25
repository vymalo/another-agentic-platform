#!/bin/sh
# shellcheck disable=SC2016  # the jq programs given to jqok are single-quoted on purpose: $name in them is jq's variable, not the shell's
# The kind end-to-end of the shared kinds (AD-088 to AD-091): the CRDs of the platform, an agent that reads an AgentEnvironment, a SecurityProfile, a
# ToolUniverse and an AccessPolicy through its references, the block that a deleted SecurityProfile puts on the service, and an
# AgentRoute that makes an Ingress. ONE operator, installed from its chart with a route provider of kind `ingress`, reconciles ONE agent.
#
#   sh deploy/operator/tests/e2e/shared-kinds-e2e.sh        (from the repository root, kubectl pointed at a kind cluster)
#
# What it does, in order, and asserts as it goes:
#   1. the tools, and a cluster that is a throwaway one; the namespace name;
#   2. one namespace, made by this script with the label aap-e2e/made-by=shared-kinds-e2e and never used without it;
#   3. the CRDs (deploy/crds/agents.vymalo.com.yaml, server-side): every kind of the platform, each Established;
#   4. the agent's Secrets (a sentinel for the model's key, a random A2A bearer, a ledger URI that is never opened) and the chart
#      installed with a route provider `web` of kind `ingress`: the operator's pod is Ready and did not restart;
#   5. an AgentEnvironment, a SecurityProfile, a ToolUniverse that `extends` a parent, the parent, and an AccessPolicy are created and
#      accepted: the API server takes them and each one's `Accepted` condition is True;
#   6. an AgentConfig that names the environment, the profile and the universe (`environmentRef`, `securityRef`, `toolUniverseRef`) and
#      an AgentService that names the policy (`authorization.policyRef`): the service is Ready, and its Deployment carries what the
#      objects say: the environment's image, resources and termination grace, the profile's three numbers, and the servers of the
#      universe (the child's own and the parent's) in the MCP file the pod mounts. Every shared object lists the service in
#      `status.usedBy`, the parent universe included;
#   7. the SecurityProfile deleted: the service is Blocked, its ConfigResolved condition False and naming the profile, and what runs is
#      left alone (the same Deployment, the same pod, still Ready as a pod); the profile made again: the service is Ready again, with
#      the same Deployment and the same pod;
#   8. an AgentRoute with the `web` provider: Accepted and Programmed, and an Ingress of the route's name with its hostname, the
#      provider's class, the agent's Service as its backend and the route as its owner; the route deleted: the Ingress is gone and the
#      agent is untouched;
#   9. no secret value is in the operator's log, which holds no panic;
#  10. the cleanup undoes only what this run made: the objects of this script (with the operator still there to run their finalizers),
#      the release, and the namespace (labelled, and only that). The CRDs stay: they are the cluster's, as Argo CD would leave them.
#
# What it does NOT prove: a real agent (the pod is the stand-in: it answers /healthz and a card and reads nothing, so the MCP servers
# are named in a file no agent reads), a model, a task, a store; that a controller serves the Ingress (the cluster has none); a route
# of the `none` provider, a public route or a TLS Secret (the route controller's tests judge them); an AccessPolicy's audience reaching
# Keycloak (the policy is named by the service and listed in `usedBy`, and that is all the operator does with it); the Platform API
# (off) and its routes for these kinds (api-e2e's), the registry, run pods, more than one namespace or one operator replica.
#
# Safety. As cargo xtask cluster namespaces-e2e: this script installs and uninstalls a Helm release, applies CRDs, makes Secrets and deletes a
# namespace, so it runs only against a throwaway cluster and touches only what it made:
#   * kubectl's current context must be a kind cluster's (`kind-<name>`); AAP_E2E_ALLOW_ANY_CONTEXT=1 says that another cluster is a
#     throwaway one too. This is checked before anything is made and before the cleanup is armed.
#   * the namespace, AAP_E2E_NAMESPACE (default aap-e2e-shared), is the script's: one that exists without the label
#     aap-e2e/made-by=shared-kinds-e2e is never used, and one with it is a leftover of an earlier run and is used again. Every object
#     it makes carries the label, and one that exists without it is never overwritten.
#   * the cleanup undoes only what this run got as far as making, each step recorded when it happens. A run that stops before any of
#     that (a missing tool, a refused context or namespace) deletes and uninstalls nothing. The CRDs stay.
#
# Needs kubectl, helm, jq and openssl; a cluster that has the operator image already (kind load docker-image): OPERATOR_IMAGE_* (default
# operator:smoke) and the stand-in AGENT_IMAGE (default aap-stub:ci, bin/operator/tests/stub), both with pullPolicy Never. The agent's
# image is the AgentEnvironment's `image.ref`; an environment has no pull policy, so the operator renders `IfNotPresent` and the kubelet
# finds the image kind loaded, pulling nothing. No other image is pulled. Every wait is bounded; on a failure the cluster's state is
# printed.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../../.." && pwd)

step() { printf '\n== %s\n' "$1"; }
# printf, never echo, for anything that can hold a body: dash's echo interprets backslashes, and a JSON body has them.
ok() { printf 'ok   %s\n' "$*"; }
die() { printf 'FAIL %s\n' "$*" >&2; exit 1; }

# ---- 1. before anything is made, and before the cleanup exists: the tools, a cluster that is a throwaway one, and the name -------------
step "1. a throwaway cluster, the tools, and the namespace this script works in"
for t in kubectl helm jq openssl; do command -v "$t" >/dev/null 2>&1 || die "$t is not installed"; done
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

ns=${AAP_E2E_NAMESPACE:-aap-e2e-shared}
case $ns in '' | -* | *- | *[!a-z0-9-]*) die "'$ns' is not a namespace name" ;; esac

operator_image_repository=${OPERATOR_IMAGE_REPOSITORY:-operator}
operator_image_tag=${OPERATOR_IMAGE_TAG:-smoke}
operator_pull_policy=${OPERATOR_PULL_POLICY:-Never}
agent_image=${AGENT_IMAGE:-aap-stub:ci}
ready_timeout=${READY_TIMEOUT_SECS:-300}
gone_timeout=${GONE_TIMEOUT_SECS:-180}
ok "kubectl's context is ${context:-none}; everything lives in $ns"

# ---- the names of what this script makes, and the values that must be found nowhere else -------------------------------------------
release=aap-operator       # the chart's fullname (fullnameOverride): the Deployment, the ServiceAccount, the Role
agent=sk                   # the AgentService and the AgentConfig, and so the Deployment, the Service and the pod
env_name=e2e-env           # the AgentEnvironment
profile=e2e-strict         # the SecurityProfile
base=e2e-base              # the ToolUniverse that is the parent
universe=e2e-review        # the ToolUniverse the config names; it extends $base
policy=e2e-readers         # the AccessPolicy
route=sk-route             # the AgentRoute, and so the Ingress
route_host=sk.e2e.example.test
agent_secret=sk-secrets    # the A2A bearer and the model's key
db_secret=sk-db-app        # the ledger's URI: nothing opens it
# The numbers and strings the shared objects carry, each one distinct from the operator's own default, so that an equal value in the pod
# can only have come from the object.
env_cpu=20m
env_memory_limit=96Mi
env_grace=17
profile_user=10123
profile_group=10124
profile_fsgroup=10125
docs_url=https://mcp-docs.e2e.invalid/mcp
search_url=https://mcp-search.e2e.invalid/mcp
model_sentinel="e2e-model-key-$(openssl rand -hex 16)"
a2a_token=$(openssl rand -hex 24)
db_uri="postgres://e2e:$(openssl rand -hex 8)@postgres.invalid:5432/e2e"
made_by_key=aap-e2e/made-by
made_by=shared-kinds-e2e
esc=$(printf '\033')
work=$(mktemp -d)
# The kinds this script makes, for the cleanup and the diagnostics.
kinds=agentroute,agentservice,agentconfig,agentenvironment,securityprofile,tooluniverse,accesspolicy
# What the cleanup undoes, recorded when it happens.
ns_made=0       # the namespace is this run's, or a leftover of an earlier run of its own
installed=0     # `helm upgrade --install` was started
objects_made=0  # an object of this script may exist
: > "$work/seen"
printf '%s\n%s\n%s\n' "$model_sentinel" "$a2a_token" "$db_uri" > "$work/secrets"

# redact: stdin to stdout without any line that holds a secret value of this run.
redact() {
  if [ -s "$work/secrets" ]; then grep -vF -f "$work/secrets" || true; else cat; fi
}
diagnostics() {
  echo "::group::what the cluster says"
  kubectl -n "$ns" get "$kinds",deployments,services,configmaps,pods,ingresses,networkpolicies,roles,rolebindings 2>&1 | redact || true
  kubectl -n "$ns" get agentservice,securityprofile,tooluniverse,agentenvironment,accesspolicy,agentroute -o yaml 2>&1 | redact | tail -n 200 || true
  kubectl -n "$ns" get deployment "$agent" -o yaml 2>&1 | redact | tail -n 120 || true
  kubectl -n "$ns" get events --sort-by=.lastTimestamp 2>&1 | redact | tail -n 40 || true
  echo "::endgroup::"
  echo "::group::the operator's log"
  kubectl -n "$ns" logs "deployment/$release" --tail=250 2>&1 | redact || true
  echo "::endgroup::"
}
cleanup() {
  status=$?
  trap - EXIT
  # A second ^C or a second TERM must not stop the undoing half-way.
  trap '' INT TERM HUP
  if [ "$status" -ne 0 ] && [ "$ns_made" = 1 ]; then diagnostics; fi
  # What this run made and only that, in the order that lets the operator, which is still there, run the finalizers: the objects, then
  # the release, then the namespace. The CRDs stay: they are the cluster's.
  if [ "$objects_made" = 1 ]; then
    kubectl -n "$ns" delete "$kinds" -l "$made_by_key=$made_by" --ignore-not-found --wait=true --timeout=120s >/dev/null 2>&1 || true
    for r in $(kubectl -n "$ns" get "$kinds" -l "$made_by_key=$made_by" -o name 2>/dev/null || true); do
      # A finalizer that did not run (the operator was not there) must not keep the object, nor the namespace, for the next run.
      kubectl -n "$ns" patch "$r" --type=merge -p '{"metadata":{"finalizers":null}}' >/dev/null 2>&1 || true
    done
  fi
  if [ "$installed" = 1 ]; then helm uninstall "$release" --namespace "$ns" --timeout 120s >/dev/null 2>&1 || true; fi
  if [ "$ns_made" = 1 ]; then kubectl delete namespace "$ns" --ignore-not-found --wait=false >/dev/null 2>&1 || true; fi
  rm -rf "$work"
  exit "$status"
}
trap cleanup EXIT
# dash (sh on the runners) runs the EXIT trap on `exit` and not when a signal ends the script: each signal becomes an exit, with the usual
# status, and the cleanup runs.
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
    grep -q 'NotFound' "$work/err" || die "cannot tell whether $1 in $ns is this script's: $(cat "$work/err")"
  fi
}
# until_ok <seconds> <description> <command...>: poll every 3 s. The output of the last attempt is what the failure shows.
until_ok() {
  limit=$1; what=$2; shift 2
  deadline=$(( $(date +%s) + limit ))
  while ! last=$("$@" 2>&1); do
    [ "$(date +%s)" -lt "$deadline" ] || die "gave up after ${limit}s waiting for: $what. The last attempt said: $(printf '%s' "$last" | tail -c 600)"
    sleep 3
  done
}
# absent <kubectl args...>: `kubectl <args> -o name` says NotFound. Only that says so: any other error is not "absent".
absent() {
  if kubectl "$@" -o name >/dev/null 2>"$work/absent.err"; then
    printf '%s is still there\n' "$*" >&2
    return 1
  fi
  if ! grep -q 'NotFound' "$work/absent.err"; then
    printf '%s\n' "cannot tell whether $* is there: $(head -c 300 "$work/absent.err")" >&2
    return 1
  fi
}
# jqok <file> <description> [jq options...] <jq filter>: the filter is true of the JSON file.
jqok() {
  f=$1; what=$2; shift 2
  jq -e "$@" "$f" >/dev/null 2>"$work/jq.err" || die "$what (jq said: $(head -c 200 "$work/jq.err"); the object: $(redact < "$f" | head -c 700))"
}
# object_is <kind/name> [jq options...] <jq filter>: the object, read now, satisfies the filter. For until_ok.
object_is() {
  o_name=$1; shift
  kubectl -n "$ns" get "$o_name" -o json > "$work/poll.json" 2>"$work/poll.err" || { head -c 300 "$work/poll.err" >&2; return 1; }
  jq -e "$@" "$work/poll.json" >/dev/null 2>&1 || { printf '%s does not satisfy the filter: %s\n' "$o_name" "$(jq -c '.status // {}' "$work/poll.json" | head -c 400)" >&2; return 1; }
}
# secret <name> <kubectl create secret generic args...>: a Secret of this script, with the label.
secret() {
  s_name=$1; shift
  not_foreign "secret/$s_name"
  kubectl -n "$ns" create secret generic "$s_name" "$@" --dry-run=client -o json \
    | jq --arg k "$made_by_key" --arg v "$made_by" '.metadata.labels = ((.metadata.labels // {}) + {($k): $v})' \
    | kubectl apply -f - >/dev/null
}
# apply_object <kind/name> <manifest file>: an object of this script, and the run may now have to undo it.
apply_object() {
  not_foreign "$1"
  objects_made=1
  kubectl -n "$ns" apply -f "$2" >/dev/null
}
# ensure_namespace: the namespace exists and is ours. Absent: made, with the label. Present with the label: a leftover of an earlier run,
# used again (a Terminating one is waited for). Present without it: never used, whatever is in it.
ensure_namespace() {
  n=0
  while :; do
    if out=$(kubectl get namespace "$ns" -o json 2>"$work/err"); then
      [ "$(printf '%s' "$out" | jq -r --arg k "$made_by_key" '.metadata.labels[$k] // ""')" = "$made_by" ] \
        || die "the namespace $ns exists and this script did not make it (no label $made_by_key=$made_by): it is not used. Remove it, or set AAP_E2E_NAMESPACE to a name that is free"
      if [ "$(printf '%s' "$out" | jq -r '.status.phase // ""')" != Terminating ]; then
        ns_made=1
        return 0
      fi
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
# await_ready: the AgentService is Ready with its four conditions True and its pod is Ready, or in a state that waiting does not improve.
await_ready() {
  start=$(date +%s)
  deadline=$((start + ready_timeout))
  blocked=0
  while [ "$(jp "agentservice/$agent" '{.status.state}')" != Ready ]; do
    state=$(jp "agentservice/$agent" '{.status.state}')
    [ "$(date +%s)" -lt "$deadline" ] || die "$agent is not Ready after ${ready_timeout}s (state: ${state:-none})"
    # Blocked is the operator refusing the spec or a missing object: waiting does not help. Three looks in a row, so that the first pass
    # that runs before an object is visible is not taken for a refusal.
    if [ "$state" = Blocked ]; then blocked=$((blocked + 1)); else blocked=0; fi
    [ "$blocked" -lt 3 ] || die "$agent is Blocked: $(jp "agentservice/$agent" '{.status.conditions}')"
    printf '     %ss: %s is %s, pod: %s\n' "$(( $(date +%s) - start ))" "$agent" "${state:-none}" \
      "$(kubectl -n "$ns" get pod -l "app.kubernetes.io/instance=$agent" --no-headers 2>/dev/null | tr -s ' ' | cut -d' ' -f2-3 || true)"
    sleep 5
  done
  kubectl -n "$ns" wait pod -l "app.kubernetes.io/instance=$agent" --for=condition=Ready --timeout=180s >/dev/null
  for c in ConfigResolved StoreReady RuntimeReady Ready; do
    [ "$(jp "agentservice/$agent" "{.status.conditions[?(@.type==\"$c\")].status}")" = True ] \
      || die "condition $c of $agent is not True"
  done
}
# service_ready: for until_ok, the service is Ready again.
service_ready() { object_is "agentservice/$agent" '.status.state == "Ready" and ([.status.conditions[] | select(.type == "ConfigResolved") | .status] == ["True"])'; }
# used_by <kind/name>: for until_ok, the shared object lists the service, and only it, in `status.usedBy`.
used_by() { object_is "$1" --arg a "$agent" '.status.usedBy == [$a]'; }

# ---- 2. the namespace ----------------------------------------------------------------------------------------------------------------
step "2. the namespace $ns, labelled $made_by_key=$made_by"
ensure_namespace
kubectl get namespace "$ns" -o json | jq -e --arg k "$made_by_key" --arg v "$made_by" '.metadata.labels[$k] == $v' >/dev/null \
  || die "the namespace $ns does not carry $made_by_key=$made_by"
ok "$ns exists and is this script's; a namespace of that name without the label is refused"

# ---- 3. the CRDs ---------------------------------------------------------------------------------------------------------------------
step "3. the CRDs of the platform, server-side"
crds="agentconfigs agentservices modelendpoints toolproviders agentroutes tooluniverses accesspolicies securityprofiles agentenvironments agentrevisions"
kubectl apply --server-side -f "$repo/deploy/crds/agents.vymalo.com.yaml" >/dev/null
for c in $crds; do
  grep -qx "  name: $c.agents.vymalo.com" "$repo/deploy/crds/agents.vymalo.com.yaml" || die "deploy/crds/agents.vymalo.com.yaml does not define $c"
  kubectl wait --for=condition=Established --timeout=60s "crd/$c.agents.vymalo.com" >/dev/null
done
ok "the CRDs of the platform ($crds) are installed and Established"

# ---- 4. the Secrets and the chart ----------------------------------------------------------------------------------------------------
step "4. the agent's Secrets, and the chart with a route provider of kind ingress"
secret "$agent_secret" "--from-literal=A2A_BEARER_TOKENS=$a2a_token" "--from-literal=MODEL_API_KEY=$model_sentinel"
secret "$db_secret" "--from-literal=uri=$db_uri"
# The control of step 9: each value the scan looks for is really in a Secret of this run.
got=$(kubectl -n "$ns" get secret "$agent_secret" -o jsonpath='{.data.MODEL_API_KEY}' 2>/dev/null | base64 -d) || got=''
[ "$got" = "$model_sentinel" ] || die "the model's key in $ns/$agent_secret is not the sentinel"
got=$(kubectl -n "$ns" get secret "$agent_secret" -o jsonpath='{.data.A2A_BEARER_TOKENS}' 2>/dev/null | base64 -d) || got=''
[ "$got" = "$a2a_token" ] || die "the A2A bearer in $ns/$agent_secret is not this run's"
got=$(kubectl -n "$ns" get secret "$db_secret" -o jsonpath='{.data.uri}' 2>/dev/null | base64 -d) || got=''
[ "$got" = "$db_uri" ] || die "the ledger's URI in $ns/$db_secret is not this run's"
cat > "$work/e2e.values.yaml" <<EOF
image:
  repository: $operator_image_repository
  tag: $operator_image_tag
  pullPolicy: $operator_pull_policy
EOF
installed=1
helm upgrade --install "$release" "$repo/deploy/operator" --namespace "$ns" \
  -f "$here/shared-kinds.values.yaml" -f "$work/e2e.values.yaml" --wait --timeout 300s
[ "$(jp "deployment/$release" '{.status.readyReplicas}')" = 1 ] || die "the operator has no ready replica"
op_pod=$(kubectl -n "$ns" get pod -l "app.kubernetes.io/name=$release" -o jsonpath='{.items[0].metadata.name}' 2>/dev/null) || op_pod=''
[ -n "$op_pod" ] || die "the operator has no pod"
[ "$(jp "pod/$op_pod" '{.status.containerStatuses[?(@.name=="operator")].restartCount}')" = 0 ] \
  || die "the operator's container restarted: it did not start cleanly"
ok "the operator ($op_pod) is Ready and did not restart"

# ---- 5. the shared objects ----------------------------------------------------------------------------------------------------------
step "5. an AgentEnvironment, a SecurityProfile, two ToolUniverses (one extends the other) and an AccessPolicy are accepted"
cat > "$work/shared.yaml" <<EOF
apiVersion: agents.vymalo.com/v1alpha1
kind: AgentEnvironment
metadata:
  name: $env_name
  labels:
    $made_by_key: $made_by
spec:
  image:
    ref: $agent_image
  resources:
    requests:
      cpu: $env_cpu
      memory: 32Mi
    limits:
      memory: $env_memory_limit
  terminationGracePeriodSeconds: $env_grace
---
apiVersion: agents.vymalo.com/v1alpha1
kind: ToolUniverse
metadata:
  name: $base
  labels:
    $made_by_key: $made_by
spec:
  mcpServers:
    docs:
      url: $docs_url
---
apiVersion: agents.vymalo.com/v1alpha1
kind: ToolUniverse
metadata:
  name: $universe
  labels:
    $made_by_key: $made_by
spec:
  extends:
    - name: $base
  mcpServers:
    search:
      url: $search_url
---
apiVersion: agents.vymalo.com/v1alpha1
kind: AccessPolicy
metadata:
  name: $policy
  labels:
    $made_by_key: $made_by
spec:
  title: Readers of the shared-kinds end-to-end
  audience:
    - agent.use:e2e
EOF
cat > "$work/profile.yaml" <<EOF
apiVersion: agents.vymalo.com/v1alpha1
kind: SecurityProfile
metadata:
  name: $profile
  labels:
    $made_by_key: $made_by
spec:
  title: Strict, for the shared-kinds end-to-end
  runAsUser: $profile_user
  runAsGroup: $profile_group
  fsGroup: $profile_fsgroup
  runAsNonRoot: true
  privileged: false
EOF
for r in "agentenvironment/$env_name" "tooluniverse/$base" "tooluniverse/$universe" "accesspolicy/$policy" "securityprofile/$profile"; do not_foreign "$r"; done
objects_made=1
kubectl -n "$ns" apply -f "$work/shared.yaml" -f "$work/profile.yaml" >/dev/null
# Accepted is the operator's own verdict on the object: the API server taking it is the schema's, and this is the controller's.
for r in "agentenvironment/$env_name" "tooluniverse/$base" "tooluniverse/$universe" "accesspolicy/$policy" "securityprofile/$profile"; do
  until_ok 120 "$r to be Accepted" object_is "$r" '[.status.conditions[]? | select(.type == "Accepted") | .status] == ["True"]'
done
ok "the AgentEnvironment, the SecurityProfile, both ToolUniverses (the child extends the parent) and the AccessPolicy exist, and the operator says Accepted=True of each"

# ---- 6. an agent that uses them ----------------------------------------------------------------------------------------------------
step "6. an AgentConfig and an AgentService that name them are Ready, and the workload carries what they say"
cat > "$work/agent.yaml" <<EOF
apiVersion: agents.vymalo.com/v1alpha1
kind: AgentService
metadata:
  name: $agent
  labels:
    $made_by_key: $made_by
spec:
  description: An agent of the shared-kinds end-to-end.
  configRef:
    name: $agent
  authorization:
    policyRef:
      name: $policy
  interfaces:
    a2a:
      enabled: true
      bearerTokensSecretRef:
        name: $agent_secret
        key: A2A_BEARER_TOKENS
  scaling:
    topology: combined
    workers: 1
  store:
    postgres:
      secretRef:
        name: $db_secret
        key: uri
  registry:
    title: Shared kinds
    tags: [e2e, shared-kinds]
---
apiVersion: agents.vymalo.com/v1alpha1
kind: AgentConfig
metadata:
  name: $agent
  labels:
    $made_by_key: $made_by
spec:
  harness:
    type: adam-rs
    adam:
      binary: adam-agent
      agent:
        folder:
          files:
            instructions.md: |
              ---
              name: $agent
              description: An agent of the shared-kinds end-to-end.
              card:
                name: Shared kinds
              ---
              You are Shared kinds.
  model:
    model: e2e-model
    baseUrl:
      value: https://model.invalid/v1
    apiKeySecretRef:
      name: $agent_secret
      key: MODEL_API_KEY
  environmentRef:
    name: $env_name
  securityRef:
    name: $profile
  toolUniverseRef:
    name: $universe
EOF
apply_object "agentservice/$agent" "$work/agent.yaml"
not_foreign "agentconfig/$agent"
start=$(date +%s)
await_ready
ok "$agent is Ready after $(( $(date +%s) - start ))s, with its four conditions True"

kubectl -n "$ns" get deployment "$agent" -o json > "$work/deployment.json" 2>/dev/null || die "$ns has no Deployment $agent"
jqok "$work/deployment.json" "the container does not run the AgentEnvironment's image" --arg i "$agent_image" \
  '.spec.template.spec.containers[0].image == $i'
jqok "$work/deployment.json" "the container's resources are not the AgentEnvironment's" --arg c "$env_cpu" --arg m "$env_memory_limit" \
  '.spec.template.spec.containers[0].resources | (.requests.cpu == $c) and (.requests.memory == "32Mi") and (.limits.memory == $m)'
jqok "$work/deployment.json" "the pod's termination grace is not the AgentEnvironment's" --argjson g "$env_grace" \
  '.spec.template.spec.terminationGracePeriodSeconds == $g'
jqok "$work/deployment.json" "the pod's security numbers are not the SecurityProfile's" \
  --argjson u "$profile_user" --argjson g "$profile_group" --argjson f "$profile_fsgroup" \
  '.spec.template.spec.securityContext | (.runAsUser == $u) and (.runAsGroup == $g) and (.fsGroup == $f) and (.runAsNonRoot == true)'
jqok "$work/deployment.json" "the container is not unprivileged, with every capability dropped" \
  '.spec.template.spec.containers[0].securityContext | (.privileged != true) and (.capabilities.drop == ["ALL"])'
jqok "$work/deployment.json" "the container is not told where the MCP file is" \
  '[.spec.template.spec.containers[0].env[] | select(.name == "ADAM_EXTRA_MCP_FILE") | .value] == ["/etc/adam/extra-mcp/mcp.json"]'
mcp_map=$(jq -r '[.spec.template.spec.volumes[] | select(.name == "extra-mcp") | .configMap.name] | first // ""' "$work/deployment.json")
[ -n "$mcp_map" ] || die "the pod mounts no extra-mcp volume from a ConfigMap"
kubectl -n "$ns" get configmap "$mcp_map" -o json > "$work/mcp.json" 2>/dev/null || die "the ConfigMap $mcp_map of the MCP file is not there"
jq -r '.data["mcp.json"]' "$work/mcp.json" > "$work/mcp-file.json"
jqok "$work/mcp-file.json" "the MCP file does not hold the servers of the ToolUniverse and of its parent" --arg d "$docs_url" --arg s "$search_url" \
  '(.mcpServers | keys) == ["docs", "search"] and (.mcpServers.docs.url == $d) and (.mcpServers.search.url == $s)'
ok "the Deployment of $agent runs $agent_image with cpu $env_cpu and a memory limit of $env_memory_limit, a termination grace of ${env_grace}s, runAsUser $profile_user, runAsGroup $profile_group and fsGroup $profile_fsgroup, and mounts an MCP file ($mcp_map) with the servers docs (the parent's) and search (the child's)"

for r in "agentenvironment/$env_name" "securityprofile/$profile" "tooluniverse/$universe" "tooluniverse/$base" "accesspolicy/$policy"; do
  until_ok 120 "$r to list $agent in status.usedBy" used_by "$r"
done
ok "status.usedBy of the AgentEnvironment, the SecurityProfile, the ToolUniverse, its parent and the AccessPolicy is [$agent]"

# ---- 7. the SecurityProfile deleted --------------------------------------------------------------------------------------------------
step "7. the SecurityProfile deleted: the service is blocked and what runs is left alone; made again: it is unblocked"
deployment_uid=$(jp "deployment/$agent" '{.metadata.uid}')
pod_uid=$(kubectl -n "$ns" get pod -l "app.kubernetes.io/instance=$agent,app.kubernetes.io/component=agent" -o jsonpath='{.items[0].metadata.uid}' 2>/dev/null) || pod_uid=''
if [ -z "$deployment_uid" ] || [ -z "$pod_uid" ]; then die "the Deployment or the pod of $agent has no uid"; fi
kubectl -n "$ns" delete securityprofile "$profile" --wait=true --timeout=60s >/dev/null
until_ok 120 "$agent to be Blocked, with ConfigResolved False naming the profile" object_is "agentservice/$agent" --arg p "$profile" \
  '.status.state == "Blocked" and ([.status.conditions[] | select(.type == "ConfigResolved")] | (length == 1) and (.[0].status == "False") and (.[0].message | contains($p)) and (.[0].message | contains("SecurityProfile")))'
ok "$agent is Blocked: ConfigResolved is False, and its message names the SecurityProfile $profile"
[ "$(jp "deployment/$agent" '{.metadata.uid}')" = "$deployment_uid" ] || die "the Deployment of $agent was replaced while the service was blocked"
[ "$(kubectl -n "$ns" get pod -l "app.kubernetes.io/instance=$agent,app.kubernetes.io/component=agent" -o jsonpath='{.items[*].metadata.uid}' 2>/dev/null)" = "$pod_uid" ] \
  || die "the pod of $agent was replaced or joined by another while the service was blocked"
[ "$(jp "deployment/$agent" '{.status.readyReplicas}')" = 1 ] || die "the Deployment of $agent is not ready while the service is blocked"
[ "$(jp "agentservice/$agent" '{.metadata.deletionTimestamp}')" = '' ] || die "the AgentService is being deleted"
ok "while $agent is blocked, its Deployment ($deployment_uid) and its pod ($pod_uid) are the ones that ran before, and the Deployment is ready: a missing profile stops the service's changes, not its workload"
apply_object "securityprofile/$profile" "$work/profile.yaml"
until_ok 180 "$agent to be Ready again with ConfigResolved True" service_ready
[ "$(jp "deployment/$agent" '{.metadata.uid}')" = "$deployment_uid" ] || die "the Deployment of $agent was replaced by the unblocking"
[ "$(kubectl -n "$ns" get pod -l "app.kubernetes.io/instance=$agent,app.kubernetes.io/component=agent" -o jsonpath='{.items[*].metadata.uid}' 2>/dev/null)" = "$pod_uid" ] \
  || die "the pod of $agent was replaced by the unblocking"
until_ok 120 "the new SecurityProfile to list $agent in status.usedBy" used_by "securityprofile/$profile"
ok "with the profile made again, $agent is Ready, ConfigResolved is True, the Deployment and the pod are still the first ones, and the profile lists $agent again"

# ---- 8. a route ---------------------------------------------------------------------------------------------------------------------
step "8. an AgentRoute with the ingress provider makes an Ingress; deleted, it takes the Ingress with it"
cat > "$work/route.yaml" <<EOF
apiVersion: agents.vymalo.com/v1alpha1
kind: AgentRoute
metadata:
  name: $route
  labels:
    $made_by_key: $made_by
spec:
  agentRef:
    name: $agent
  hostnames:
    - $route_host
  providerRef:
    name: web
EOF
apply_object "agentroute/$route" "$work/route.yaml"
until_ok 120 "the route to be Accepted and Programmed" object_is "agentroute/$route" \
  '([.status.conditions[]? | select(.type == "Accepted" or .type == "Programmed") | .status] | sort) == ["True", "True"]'
until_ok 60 "the Ingress $route to exist" kubectl -n "$ns" get "ingress/$route"
kubectl -n "$ns" get ingress "$route" -o json > "$work/ingress.json"
route_uid=$(jp "agentroute/$route" '{.metadata.uid}')
jqok "$work/ingress.json" "the Ingress does not route the hostname to the agent's Service" --arg h "$route_host" --arg a "$agent" \
  '[.spec.rules[] | select(.host == $h) | .http.paths[].backend.service.name] == [$a]'
jqok "$work/ingress.json" "the Ingress has not the provider's class" '.spec.ingressClassName == "aap-e2e-no-controller"'
jqok "$work/ingress.json" "the Ingress is not owned by the route" --arg u "$route_uid" '[.metadata.ownerReferences[]? | select(.kind == "AgentRoute") | .uid] == [$u]'
jqok "$work/ingress.json" "the Ingress is not the route provider's" '.metadata.labels["app.kubernetes.io/managed-by"] == "aap-route"'
ok "the route is Accepted and Programmed, and the Ingress $route sends $route_host to the Service $agent, with the class of the provider, the route as its owner and the label of the route provider (no ingress controller runs: the object is the claim)"
agent_uid=$(jp "deployment/$agent" '{.metadata.uid}')
[ "$agent_uid" = "$deployment_uid" ] || die "the route replaced the Deployment of $agent"
kubectl -n "$ns" delete agentroute "$route" --wait=true --timeout=60s >/dev/null
until_ok "$gone_timeout" "the Ingress $route to be gone" absent -n "$ns" get ingress "$route"
[ "$(jp "deployment/$agent" '{.metadata.uid}')" = "$deployment_uid" ] || die "deleting the route replaced the Deployment of $agent"
[ "$(jp "agentservice/$agent" '{.status.state}')" = Ready ] || die "$agent is not Ready after its route was deleted"
ok "the route deleted: the Ingress is gone, and $agent is Ready with the same Deployment"

# ---- 9. no secret value, no panic ----------------------------------------------------------------------------------------------------
step "9. no secret value in the operator's log, and no panic"
kubectl -n "$ns" logs "deployment/$release" --tail=-1 > "$work/operator.log.raw" 2> "$work/operator.log.err" \
  || die "kubectl logs deployment/$release failed, so its log was not read: $(head -c 400 "$work/operator.log.err")"
sed "s/${esc}\[[0-9;]*m//g" "$work/operator.log.raw" > "$work/operator.log"
[ -s "$work/operator.log" ] || die "the operator's log is empty"
# A line only the operator logs: a log that is not the operator's would pass the scan on nothing.
grep -qF -- 'the caches are synced' "$work/operator.log" \
  || die "the operator's log does not hold the line the operator logs when its caches have listed the cluster: $(redact < "$work/operator.log" | head -c 600)"
restarts=$(jp "pod/$op_pod" '{.status.containerStatuses[?(@.name=="operator")].restartCount}')
[ "$restarts" = 0 ] || die "the operator's container restarted $restarts time(s) during the run"
if grep -qF -f "$work/secrets" "$work/operator.log"; then
  die "a secret value (the model's key, the A2A bearer or the ledger's URI) is in the operator's log"
fi
# The Rust panic message, and not the words: a third party's log may say "panic" or "backtrace" in a harmless sentence.
if grep -q 'panicked at' "$work/operator.log"; then die "the operator's log holds a panic ('panicked at')"; fi
ok "none of the three secret values is in the operator's log ($(wc -c < "$work/operator.log") bytes, read by a kubectl logs that succeeded); the operator did not restart; and its log holds no panic"

step "10. the cleanup, which undoes only what this run made"
ok "the objects of $ns, the release and the labelled namespace go; the CRDs stay"
printf '\nShared-kinds end-to-end passed\n'
