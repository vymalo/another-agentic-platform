#!/bin/sh
# shellcheck disable=SC2016  # the jq programs given to jqok are single-quoted on purpose: $name in them is jq's variable, not the shell's
# The kind end-to-end of the shared PostgreSQL cluster (AD-024, amended): ONE operator, installed from its chart with `sharedPostgres` on,
# gives TWO agents a database, a role and a Secret each on ONE PostgreSQL server, and neither agent can read the other's database.
#
#   sh deploy/operator/tests/e2e/shared-postgres-e2e.sh        (from the repository root, kubectl pointed at a kind cluster)
#
# What it does, in order, and asserts as it goes:
#   1. the tools, and a cluster that is a throwaway one; the namespace name;
#   2. one namespace, made by this script with the label aap-e2e/made-by=shared-postgres-e2e and never used without it;
#   3. the CRDs (deploy/crds/agents.vymalo.com.yaml, server-side), Established;
#   4. a PostgreSQL server, and on it the operator's administrator: a login role with CREATEDB and CREATEROLE that is NOT a superuser, with
#      `createrole_self_grant = 'set, inherit'` on the server. A client pod, which is not the server: it logs in over the network;
#   5. the chart installed with `sharedPostgres` on. As the operator's ServiceAccount, asked of the real API server: `create` and `delete`
#      on Secrets is yes; `get`, `list` and `watch` is no;
#   6. two folder agents with `store.postgres.shared: {}`: both Ready with their four conditions True, each with the Secret `<name>-db`
#      owned by its AgentService, and each Deployment naming its own Secret and not the other's;
#   7. the server: one database for each agent, owned by the role of the same name; each role has no attribute but LOGIN and is a member of no role;
#   8. each agent, with the string of its own Secret, writes a row in its own database and reads it back;
#   9. THE POINT. With its own credentials, each agent is refused the other's database ("permission denied for database"), and cannot log in as the
#      other ("password authentication failed") nor become it ("permission denied to set role"). Then the control: once the server's superuser grants
#      CONNECT to PUBLIC, the same login succeeds, so what refused it is the operator's REVOKE and not a mistake of this script;
#  10. one agent deleted (`deletionPolicy: Delete`): its database, its role and its Secret are gone, and the other still reads its row;
#  11. no password or connection string is in the operator's log, which holds no panic;
#  12. the cleanup undoes only what this run made: the agents (with the operator still there to run their finalizers), the release, and the
#      namespace (labelled, and only that). The CRDs stay: they are the cluster's, as Argo CD would leave them.
#
# What it does NOT prove: a real agent (the pods are the stand-in: it reads nothing, so the logins are the client pod's, with the agents' own
# strings); TLS to the server; CloudNativePG as the server; `Retain` and the purge (crates/store-postgres/tests/postgres.rs); the
# Platform API making this store its default (`cargo xtask chart render-checks`); two watched namespaces on one server (tests/flow.rs). It also does not claim that an agent cannot
# see the NAMES of the other databases and roles: PostgreSQL shows `pg_database` and `pg_roles` to every login.
#
# Safety. As `cargo xtask cluster shared-kinds-e2e`: this script installs and uninstalls a Helm release, applies CRDs, makes Secrets and deletes a
# namespace, so it runs only against a throwaway cluster and touches only what it made:
#   * kubectl's current context must be a kind cluster's (`kind-<name>`); AAP_E2E_ALLOW_ANY_CONTEXT=1 says that another cluster is a
#     throwaway one too. This is checked before anything is made and before the cleanup is armed.
#   * the namespace, AAP_E2E_NAMESPACE (default aap-e2e-shared-pg), is the script's: one that exists without the label
#     aap-e2e/made-by=shared-postgres-e2e is never used, and one with it is a leftover of an earlier run and is used again.
#   * the cleanup undoes only what this run got as far as making, each step recorded when it happens. The CRDs stay.
#
# Needs kubectl, helm, jq and openssl; a cluster that has the operator image already (kind load docker-image): OPERATOR_IMAGE_* (default
# operator:smoke) and the stand-in AGENT_IMAGE (default aap-stub:ci, bin/operator/tests/stub), both with pullPolicy Never. The server and
# the client pull the PostgreSQL image postgres.yaml pins, and nothing else is pulled. Every wait is bounded; on a failure the cluster's
# state is printed.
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

ns=${AAP_E2E_NAMESPACE:-aap-e2e-shared-pg}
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
sa="system:serviceaccount:$ns:$release"
one=alpha                  # the two agents, and so their databases, their roles and their Secrets (<name>-db)
two=beta
server=shared-pg           # the PostgreSQL server: the Deployment, the Service and the pod's label (shared-postgres.values.yaml)
client=pg-client           # the pod the logins come from
admin_role=shared_admin    # the operator's administrator on the server
admin_secret=shared-pg-admin # shared-postgres.values.yaml names it
agent_secret=agent-secrets # the A2A bearer and the model's key of both agents
# The one third-party image of this script, read from postgres.yaml so the pin is written once.
pg_image=$(sed -nE 's/^ *image: *(mirror\.gcr\.io\/library\/postgres:[^ ]+@sha256:[0-9a-f]{64})$/\1/p' "$here/postgres.yaml")
[ "$(printf '%s\n' "$pg_image" | grep -c .)" = 1 ] || die "postgres.yaml does not pin exactly one PostgreSQL image"
super_password=$(openssl rand -hex 24)
admin_password=$(openssl rand -hex 24)
model_sentinel="e2e-model-key-$(openssl rand -hex 16)"
a2a_token=$(openssl rand -hex 24)
made_by_key=aap-e2e/made-by
made_by=shared-postgres-e2e
esc=$(printf '\033')
work=$(mktemp -d)
# What the cleanup undoes, recorded when it happens.
ns_made=0       # the namespace is this run's, or a leftover of an earlier run of its own
installed=0     # `helm upgrade --install` was started
objects_made=0  # an agent of this script may exist
# The passwords the operator generates join this list when the script reads them (step 6).
printf '%s\n%s\n%s\n%s\n' "$super_password" "$admin_password" "$model_sentinel" "$a2a_token" > "$work/secrets"

# redact: stdin to stdout without any line that holds a secret value of this run. The passwords the operator generated may not be in the list
# yet, so a line that holds a connection string is dropped too.
redact() { grep -vF -f "$work/secrets" | grep -vE 'postgres(ql)?://[^ ]*:[^ ]*@' || true; }
diagnostics() {
  echo "::group::what the cluster says"
  kubectl -n "$ns" get agentservice,agentconfig,deployments,services,pods,networkpolicies,roles,rolebindings 2>&1 | redact || true
  kubectl -n "$ns" get agentservice -o yaml 2>&1 | redact | tail -n 120 || true
  kubectl -n "$ns" get events --sort-by=.lastTimestamp 2>&1 | redact | tail -n 40 || true
  echo "::endgroup::"
  echo "::group::the operator's log"
  kubectl -n "$ns" logs "deployment/$release" --tail=250 2>&1 | redact || true
  echo "::endgroup::"
  # The server's own log may quote a statement that failed, `CREATE ROLE ... PASSWORD '...'` included: those lines are left out.
  echo "::group::the PostgreSQL server's log"
  kubectl -n "$ns" logs "deployment/$server" --tail=80 2>&1 | redact | grep -viE 'password +(e?'"'"'|\$)' || true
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
    kubectl -n "$ns" delete agentservice,agentconfig -l "$made_by_key=$made_by" --ignore-not-found --wait=true --timeout=120s >/dev/null 2>&1 || true
    for r in $(kubectl -n "$ns" get agentservice,agentconfig -l "$made_by_key=$made_by" -o name 2>/dev/null || true); do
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
# secret <name> <kubectl create secret generic args...>: a Secret of this script, in this script's namespace. The values come from files or
# literals of this run; an earlier run's are replaced.
secret() {
  s_name=$1; shift
  kubectl -n "$ns" create secret generic "$s_name" "$@" --dry-run=client -o json | kubectl apply -f - >/dev/null
}
# await_ready <name>: the AgentService is Ready with its four conditions True and its pod is Ready, or in a state that waiting does not
# improve.
await_ready() {
  start=$(date +%s)
  deadline=$((start + ready_timeout))
  blocked=0
  while [ "$(jp "agentservice/$1" '{.status.state}')" != Ready ]; do
    state=$(jp "agentservice/$1" '{.status.state}')
    [ "$(date +%s)" -lt "$deadline" ] || die "$1 is not Ready after ${ready_timeout}s (state: ${state:-none}): $(jp "agentservice/$1" '{.status.conditions}' | redact)"
    # Blocked is the operator refusing the spec or a missing object: waiting does not help. Three looks in a row, so that the first pass
    # that runs before an object is visible is not taken for a refusal.
    if [ "$state" = Blocked ]; then blocked=$((blocked + 1)); else blocked=0; fi
    [ "$blocked" -lt 3 ] || die "$1 is Blocked: $(jp "agentservice/$1" '{.status.conditions}' | redact)"
    sleep 3
  done
  kubectl -n "$ns" wait pod -l "app.kubernetes.io/instance=$1" --for=condition=Ready --timeout=180s >/dev/null
  for c in ConfigResolved StoreReady RuntimeReady Ready; do
    [ "$(jp "agentservice/$1" "{.status.conditions[?(@.type==\"$c\")].status}")" = True ] || die "condition $c of $1 is not True"
  done
}
# super <sql>: the server's superuser, on the server's own socket. Only the set-up, the look at the catalogue and the control of step 9.
super() { printf '%s\n' "$1" | kubectl -n "$ns" exec -i "deployment/$server" -- psql -X -v ON_ERROR_STOP=1 -U postgres -d postgres -Atq; }
# as <file with a connection string> <sql>: psql in the client pod with that string. The string and the SQL go in on stdin, so no password
# is an argument of a process. psql's exit code is the function's.
as() {
  { cat "$1"; printf '\n%s\n' "$2"; } \
    | kubectl -n "$ns" exec -i "$client" -- sh -c 'IFS= read -r uri; export PGCONNECT_TIMEOUT=10; exec psql -X -v ON_ERROR_STOP=1 -Atq "$uri"'
}
# refused <file with a connection string> <sql> <the server's words> <what was tried>: that login or statement fails, FOR THAT REASON. Any other failure (no
# route, a wrong name, a typo) is not a refusal and fails the run.
refused() {
  if as "$1" "$2" > "$work/refused.out" 2> "$work/refused.err"; then die "$4: it was NOT refused"; fi
  grep -qF -- "$3" "$work/refused.err" || die "$4 failed, but not with '$3': $(redact < "$work/refused.err" | head -c 400)"
}
# expect <what psql printed> <what it should be> <what was read>
expect() { [ "$1" = "$2" ] || die "$3 is '$(printf '%s' "$1" | redact | head -c 300)', want '$2'"; }

# ---- 2. the namespace ----------------------------------------------------------------------------------------------------------------
step "2. the namespace $ns, labelled $made_by_key=$made_by"
ensure_namespace
ok "$ns exists and is this script's; a namespace of that name without the label is refused"

# ---- 3. the CRDs ---------------------------------------------------------------------------------------------------------------------
step "3. the CRDs of the platform, server-side"
kubectl apply --server-side -f "$repo/deploy/crds/agents.vymalo.com.yaml" >/dev/null
kubectl wait --for=condition=Established --timeout=60s crd/agentservices.agents.vymalo.com crd/agentconfigs.agents.vymalo.com >/dev/null
ok "the CRDs are installed and Established"

# ---- 4. the server, its administrator and the client -----------------------------------------------------------------------------------
step "4. a PostgreSQL server, an administrator that is not a superuser, and a client pod"
secret shared-pg-superuser "--from-literal=password=$super_password"
cat > "$work/server.yaml" <<YAML
apiVersion: apps/v1
kind: Deployment
metadata:
  name: $server
spec:
  replicas: 1
  strategy:
    type: Recreate
  selector:
    matchLabels:
      app.kubernetes.io/name: $server
  template:
    metadata:
      labels:
        app.kubernetes.io/name: $server
    spec:
      containers:
        - name: postgres
          image: $pg_image
          # What lets an administrator that is not a superuser make a database owned by a role it made (PostgreSQL 16 or later).
          args: [-c, "createrole_self_grant=set, inherit"]
          env:
            - name: POSTGRES_PASSWORD
              valueFrom:
                secretKeyRef:
                  name: shared-pg-superuser
                  key: password
          ports:
            - containerPort: 5432
          readinessProbe:
            # Over TCP: the image's first start runs a server on the socket only, and that one is not the server.
            exec:
              command: [pg_isready, -h, 127.0.0.1, -U, postgres]
            periodSeconds: 2
            failureThreshold: 30
---
apiVersion: v1
kind: Service
metadata:
  name: $server
spec:
  selector:
    app.kubernetes.io/name: $server
  ports:
    - port: 5432
---
apiVersion: v1
kind: Pod
metadata:
  name: $client
spec:
  terminationGracePeriodSeconds: 1
  containers:
    - name: psql
      image: $pg_image
      command: [sleep, "7200"]
YAML
kubectl -n "$ns" apply -f "$work/server.yaml" >/dev/null
kubectl -n "$ns" rollout status "deployment/$server" --timeout=240s >/dev/null
kubectl -n "$ns" wait "pod/$client" --for=condition=Ready --timeout=180s >/dev/null
super "CREATE ROLE $admin_role LOGIN CREATEDB CREATEROLE PASSWORD '$admin_password';" >/dev/null
host="$server.$ns.svc"
printf 'postgresql://%s:%s@%s:5432/postgres' "$admin_role" "$admin_password" "$host" > "$work/admin.uri"
secret "$admin_secret" "--from-file=uri=$work/admin.uri"
expect "$(as "$work/admin.uri" "SELECT rolsuper, rolcreatedb, rolcreaterole, current_setting('createrole_self_grant') FROM pg_roles WHERE rolname = current_user;")" \
  'f|t|t|set, inherit' "the administrator (superuser, CREATEDB, CREATEROLE, createrole_self_grant)"
# The control of every refusal below: the server asks the client pod for a password.
sed "s/:$admin_password@/:not-the-password@/" "$work/admin.uri" > "$work/wrong.uri"
refused "$work/wrong.uri" 'SELECT 1;' 'password authentication failed' "a login with a wrong password from the client pod"
ok "$admin_role logs in from the client pod, is no superuser and has CREATEDB and CREATEROLE; a wrong password is refused"

# ---- 5. the chart --------------------------------------------------------------------------------------------------------------------
step "5. the chart with sharedPostgres on, and the operator's rights on Secrets"
secret "$agent_secret" "--from-literal=A2A_BEARER_TOKENS=$a2a_token" "--from-literal=MODEL_API_KEY=$model_sentinel"
cat > "$work/e2e.values.yaml" <<YAML
image:
  repository: $operator_image_repository
  tag: $operator_image_tag
  pullPolicy: $operator_pull_policy
sharedPostgres:
  host: $host
YAML
installed=1
helm upgrade --install "$release" "$repo/deploy/operator" --namespace "$ns" \
  -f "$here/shared-postgres.values.yaml" -f "$work/e2e.values.yaml" --wait --timeout 300s >/dev/null
op_pod=$(kubectl -n "$ns" get pod -l "app.kubernetes.io/name=$release" -o jsonpath='{.items[0].metadata.name}' 2>/dev/null) || op_pod=''
[ -n "$op_pod" ] || die "the operator has no pod"
for v in create delete; do
  expect "$(kubectl -n "$ns" auth can-i "$v" secrets --as="$sa" 2>/dev/null || true)" yes "'$v secrets' for the operator"
done
for v in get list watch; do
  expect "$(kubectl -n "$ns" auth can-i "$v" secrets --as="$sa" 2>/dev/null || true)" no "'$v secrets' for the operator"
done
ok "the operator ($op_pod) is Ready; it may create and delete Secrets, and not get, list or watch them"

# ---- 6. two agents -------------------------------------------------------------------------------------------------------------------
step "6. two agents with store.postgres.shared are Ready, each with a Secret of its own"
objects_made=1
for n in "$one" "$two"; do
  cat > "$work/$n.yaml" <<YAML
apiVersion: agents.vymalo.com/v1alpha1
kind: AgentService
metadata:
  name: $n
  labels:
    $made_by_key: $made_by
spec:
  description: An agent of the shared-PostgreSQL end-to-end.
  deletionPolicy: Delete
  configRef:
    name: $n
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
      shared: {}
---
apiVersion: agents.vymalo.com/v1alpha1
kind: AgentConfig
metadata:
  name: $n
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
              name: $n
              description: An agent of the shared-PostgreSQL end-to-end.
              card:
                name: $n
              ---
              You are $n.
  model:
    model: e2e-model
    baseUrl:
      value: https://model.invalid/v1
    apiKeySecretRef:
      name: $agent_secret
      key: MODEL_API_KEY
  environment:
    image:
      ref: $agent_image
    resources:
      requests:
        cpu: 10m
        memory: 32Mi
      limits:
        memory: 64Mi
YAML
  kubectl -n "$ns" apply -f "$work/$n.yaml" >/dev/null
done
for n in "$one" "$two"; do
  await_ready "$n"
  kubectl -n "$ns" get secret "$n-db" -o json > "$work/$n-secret.json" 2>/dev/null || die "$ns has no Secret $n-db"
  jq -r '.data.uri | @base64d' "$work/$n-secret.json" > "$work/$n.uri"
  # The password joins the values that must be found nowhere, before anything that could print it. It is letters and digits, so the
  # string holds it as it is.
  sed -nE 's|^postgresql://[^:]+:([A-Za-z0-9]+)@.*$|\1|p' "$work/$n.uri" >> "$work/secrets"
done
expect "$(grep -c . "$work/secrets")" 6 "the number of secret values this run knows (four of its own, two passwords the operator made)"
expect "$(sort -u "$work/secrets" | grep -c .)" 6 "the number of distinct ones"
for n in "$one" "$two"; do
  if [ "$n" = "$one" ]; then other=$two; else other=$one; fi
  jq -e --arg n "$n" --arg u "$(jp "agentservice/$n" '{.metadata.uid}')" \
    '(.data | keys) == ["uri"] and ([.metadata.ownerReferences[] | select(.kind == "AgentService" and .name == $n and .uid == $u)] | length) == 1' \
    "$work/$n-secret.json" >/dev/null || die "the Secret $n-db does not hold one key, uri, or is not owned by the AgentService $n"
  grep -qE "^postgresql://$n:[A-Za-z0-9]{40}@$host:5432/$n\?sslmode=disable$" "$work/$n.uri" || die "the string in $n-db does not name the role and the database $n on $host"
  kubectl -n "$ns" get deployment "$n" -o json > "$work/deployment.json"
  jqok "$work/deployment.json" "the Deployment of $n does not read its own Secret only" --arg own "$n-db" --arg other "$other-db" --arg admin "$admin_secret" \
    '[.. | strings] as $s | ($s | index($own)) != null and ($s | index($other)) == null and ($s | index($admin)) == null'
done
ok "$one and $two are Ready; $one-db and $two-db each hold one string, are owned by their AgentService, and are named by their own Deployment only"

# ---- 7. what is on the server ----------------------------------------------------------------------------------------------------------
step "7. the server: a database for each agent, owned by a role that has no other right"
expect "$(super "SELECT d.datname || ' owned by ' || r.rolname FROM pg_database d JOIN pg_roles r ON r.oid = d.datdba WHERE d.datname IN ('$one', '$two') ORDER BY 1;")" \
  "$(printf '%s owned by %s\n%s owned by %s' "$one" "$one" "$two" "$two")" "the agents' databases"
expect "$(super "SELECT rolname FROM pg_roles WHERE rolname IN ('$one', '$two') AND rolcanlogin AND NOT (rolsuper OR rolcreatedb OR rolcreaterole OR rolreplication OR rolbypassrls) ORDER BY 1;")" \
  "$(printf '%s\n%s' "$one" "$two")" "the roles that can log in and nothing more"
expect "$(super "SELECT count(*) FROM pg_auth_members m JOIN pg_roles r ON r.oid = m.member WHERE r.rolname IN ('$one', '$two');")" 0 "the number of roles the agents are members of"
ok "$one and $two each own the database of their name, can only log in, and are members of no role"

# ---- 8. each in its own ----------------------------------------------------------------------------------------------------------------
step "8. each agent writes and reads its own database"
for n in "$one" "$two"; do
  as "$work/$n.uri" "CREATE TABLE ledger (v text); INSERT INTO ledger VALUES ('the row of $n');" >/dev/null
  expect "$(as "$work/$n.uri" 'SELECT v FROM ledger;')" "the row of $n" "the ledger of $n"
done
ok "with the string of its own Secret, each agent makes a table and reads its row back"

# ---- 9. neither in the other's -----------------------------------------------------------------------------------------------------------
step "9. neither agent can read the other's database"
for n in "$one" "$two"; do
  if [ "$n" = "$one" ]; then other=$two; else other=$one; fi
  sed "s|/$n?sslmode=|/$other?sslmode=|" "$work/$n.uri" > "$work/$n-in-$other.uri"
  sed "s|^postgresql://$n:|postgresql://$other:|" "$work/$n-in-$other.uri" > "$work/$n-as-$other.uri"
  refused "$work/$n-in-$other.uri" 'SELECT v FROM ledger;' "permission denied for database \"$other\"" "$n reading the database of $other"
  refused "$work/$n-as-$other.uri" 'SELECT v FROM ledger;' "password authentication failed for user \"$other\"" "$n logging in as $other with its own password"
  refused "$work/$n.uri" "SET ROLE \"$other\";" "permission denied to set role \"$other\"" "$n becoming $other"
done
ok "each is refused the other's database, the other's login and the other's role, by the server and in those words"
# The control: with the REVOKE undone, the same string logs in. The table is still its owner's, so what the login reads is what it may see.
super "GRANT CONNECT ON DATABASE \"$one\" TO PUBLIC;" >/dev/null
expect "$(as "$work/$two-in-$one.uri" 'SELECT current_database();')" "$one" "the control: the database $two is in once PUBLIC may connect"
super "REVOKE CONNECT ON DATABASE \"$one\" FROM PUBLIC;" >/dev/null
refused "$work/$two-in-$one.uri" 'SELECT 1;' "permission denied for database \"$one\"" "$two reading the database of $one after the control"
ok "the control: once PUBLIC may connect the same string logs in, so the refusal is the operator's REVOKE"

# ---- 10. one agent deleted ---------------------------------------------------------------------------------------------------------------
step "10. $two deleted with deletionPolicy Delete: its database, role and Secret go, and $one keeps its data"
kubectl -n "$ns" delete agentservice "$two" --wait=true --timeout="${gone_timeout}s" >/dev/null
until_ok "$gone_timeout" "the Secret $two-db to go" absent -n "$ns" get secret "$two-db"
expect "$(super "SELECT (SELECT count(*) FROM pg_database WHERE datname = '$two') + (SELECT count(*) FROM pg_roles WHERE rolname = '$two');")" 0 "the databases and roles left of $two"
expect "$(as "$work/$one.uri" 'SELECT v FROM ledger;')" "the row of $one" "the ledger of $one after $two went"
ok "nothing of $two is left on the server or in the namespace, and $one still reads its row"

step "11. no secret value in the operator's log, and no panic"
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
  die "a secret value (a password of the server, the model's key or the A2A bearer) is in the operator's log"
fi
# The Rust panic message, and not the words: a third party's log may say "panic" or "backtrace" in a harmless sentence.
if grep -q 'panicked at' "$work/operator.log"; then die "the operator's log holds a panic ('panicked at')"; fi
ok "none of the six secret values is in the operator's log ($(wc -c < "$work/operator.log") bytes, read by a kubectl logs that succeeded); the operator did not restart; and its log holds no panic"

step "12. the cleanup, which undoes only what this run made"
ok "the agents of $ns, the release and the labelled namespace go; the CRDs stay"
printf "\nShared-PostgreSQL end-to-end passed\n"
