#!/bin/sh
# Assertions on the rendered chart: the properties the design depends on, so a careless edit to the templates or values
# fails CI instead of widening the operator. Needs `helm`, `cargo`, `grep`, `awk`, `sed`, `cmp` and `diff`.
#
#   sh deploy/operator/tests/render-check.sh                    (from the repository root)
#
# The chart itself is checked by `cargo xtask chart render-checks` (tools/xtask/src/chart/render). What is left here is the values of the
# end-to-end tests in kind, which move there too.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
chart="$here/.."
# shellcheck source=deploy/operator/tests/coder-pin.sh
. "$here/coder-pin.sh"
crds_chart="$chart/../operator-crds"
crds_file="$chart/../crds/agents.vymalo.com.yaml"
ns=another-agentic-system
out=$(mktemp)
err=$(mktemp)
fail=0
trap 'rm -f "$out" "$err"' EXIT

# Helm 4 only (AD-067): the goldens are what Helm 4 renders (each document ends with an empty line, which Helm 3 does not write) and
# the chart's `kubeVersion` floor is checked below with Helm 4's messages. A Helm 3 is refused here, before any check can pass by accident.
helm_version=$(helm version --template '{{.Version}}' 2>/dev/null || true)
case "$helm_version" in
  v4.*) ;;
  *) echo "FAIL this script needs Helm 4 (AD-067: Helm 4 only, no Helm 3 path); \`helm version\` says '${helm_version:-nothing}'" >&2; exit 1 ;;
esac

check() { # check <description> <command...>
  desc=$1; shift
  if "$@" >/dev/null 2>&1; then
    echo "ok   $desc"
  else
    echo "FAIL $desc"
    fail=1
  fi
}
has() { grep -Eq -- "$1" "$out"; }
has_all() { for p in "$@"; do has "$p" || return 1; done; }
lacks() { ! grep -Eq -- "$1" "$out"; }
fails() { ! "$@"; }
# The repository's own jobs. Every path given to it is absolute.
xtask() { (cd "$chart/../.." && cargo xtask "$@"); }
# render [helm args]: the chart into $out. The defaults render with no values at all.
render() { helm template aap-operator "$chart" --namespace "$ns" "$@" > "$out"; }
# refused <message fragment> [helm args]: the render fails, and says why.
refused() {
  frag=$1; shift
  if helm template aap-operator "$chart" --namespace "$ns" "$@" > /dev/null 2> "$err"; then return 1; fi
  grep -qF -- "$frag" "$err"
}
# doc <Kind> [name]: the YAML document(s) of one kind (and name) from the render.
doc() {
  awk -v k="$1" -v n="${2:-}" '
    function flush() {
      if (buf ~ ("(^|\n)kind: " k "\n") && (n == "" || buf ~ ("(^|\n)  name: " n "\n"))) printf "%s", buf
      buf = ""
    }
    /^---$/ { flush(); next }
    { buf = buf $0 "\n" }
    END { flush() }' "$out"
}
# dhas <Kind> <name> <pattern>...: the document exists and every pattern matches in it. dlacks: none does.
dhas() {
  k=$1; n=$2; shift 2
  d=$(doc "$k" "$n")
  [ -n "$d" ] || return 1
  for p in "$@"; do printf '%s\n' "$d" | grep -Eq -- "$p" || return 1; done
}
dlacks() {
  k=$1; n=$2; shift 2
  d=$(doc "$k" "$n")
  [ -n "$d" ] || return 1
  for p in "$@"; do ! printf '%s\n' "$d" | grep -Eq -- "$p" || return 1; done
}
dcount() { [ "$(doc "$1" "$2" | grep -Ec -- "$3")" -eq "$4" ]; }
# The rules of a Role (on the standard input), one line each: `<groups> <resources> <verbs>`, as the READMEs of the crates list them.
rules_from() {
  awk '
    /^[ ]*#/ { next }
    /apiGroups:/ { g = $0; sub(/.*apiGroups: */, "", g) }
    /resources:/ { r = $0; sub(/.*resources: */, "", r) }
    /verbs:/ { v = $0; sub(/.*verbs: */, "", v); print g " " r " " v }'
}
# The same for the Platform API's Role.
api_role_rules() { doc Role aap-operator-api | rules_from; }
# The n-th egress rule (from 1) of the API's NetworkPolicy.
api_egress_rule() { doc NetworkPolicy aap-operator-api | awk -v n="$1" '/^  egress:$/ { e = 1; next } e && /^    - / { i++ } e && i == n { print }'; }
# The same for the operator's policy (K5: one rule off, three with tracing on).
op_egress_rules() { doc NetworkPolicy aap-operator | awk '/^  egress:$/ { e = 1; next } e && /^    - / { n++ } END { print n + 0 }'; }
op_egress_rule() { doc NetworkPolicy aap-operator | awk -v n="$1" '/^  egress:$/ { e = 1; next } e && /^    - / { i++ } e && i == n { print }'; }
all_of() { b=$1; shift; for p in "$@"; do printf '%s\n' "$b" | grep -Eq -- "$p" || return 1; done; }
none_of() { b=$1; shift; for p in "$@"; do ! printf '%s\n' "$b" | grep -Eq -- "$p" || return 1; done; }
# The end-to-end scripts pull one curl image, by digest: a copy that drifts is a pin moved in one file only.
one_curl_pin() {
  [ "$(grep -h '^curl_image=' "$here"/e2e/*.sh | sort -u | wc -l)" -eq 1 ]
}
check "the end-to-end scripts pull one curl image, by digest" one_curl_pin

# What a render with run pods off must not contain, anywhere. The same list is in tools/xtask/src/chart/render/run_pods.rs.
run_pods_traces='run-pods|runPods|PriorityClass|ValidatingAdmissionPolicy|runPodSizeClasses|serviceaccounts|resourcequotas|rolebindings|egressProxy|adam-egress|gitSandbox|adam-git-sandbox|GIT_SANDBOX'

# refused_api <message fragment> [helm args]: refused, on a render that is otherwise valid (tests/api.values.yaml).
refused_api() { frag=$1; shift; refused "$frag" -f "$here/api.values.yaml" "$@"; }
renders_ok() { helm template aap-operator "$chart" --namespace "$ns" "$@" > /dev/null 2>&1; }

# ---- The values of the kind end-to-end of the Platform API (D7b2) ------------------------------------------------------------
# tests/e2e/api.values.yaml with what api-e2e.sh adds when it runs: the images it loads into kind, the issuer on the runner and the one
# egress rule that reaches it, the namespace of the agents (its own: aap-e2e-api) and the Secret of the A2A bearer (its own). That the chart
# renders them, and renders them as the script depends on, is checked here, so that a change that breaks them fails in the chart job and
# not in a kind cluster.
e2e_ns=aap-e2e-api
e2e_render() {
  helm template aap-operator "$chart" --namespace "$e2e_ns" -f "$here/e2e/api.values.yaml" \
    --set image.repository=operator --set image.tag=smoke --set image.pullPolicy=Never \
    --set api.image.repository=api --set api.image.tag=smoke --set api.image.pullPolicy=Never \
    --set api.config.oidc.issuer=http://172.18.0.1:40000 --set 'api.config.oidc.audiences[0]=aap-e2e-api' --set api.config.oidc.rolesClaim=agentic_roles \
    --set api.config.defaults.a2aBearer.name=e2e-a2a-bearer --set api.config.defaults.a2aBearer.key=AGENT_REGISTRY_AGENT_TOKEN \
    --set-json "api.config.defaults.allowFrom=[{\"namespaceSelector\":{\"matchLabels\":{\"kubernetes.io/metadata.name\":\"$e2e_ns\"}}}]" \
    --set-json 'api.networkPolicy.issuer.to=[{"ipBlock":{"cidr":"172.18.0.1/32"}}]' --set-json 'api.networkPolicy.issuer.ports=[40000]' \
    --set-json 'toolProbe.to=[{"ipBlock":{"cidr":"172.18.0.1/32"}}]' --set-json 'toolProbe.ports=[40123]' > "$out"
}
e2e_render
check "e2e: the values of the API end-to-end render" has 'kind: Deployment'
e2e_images() {
  all_of "$(doc Deployment aap-operator-api)" 'image: "api:smoke"' 'imagePullPolicy: Never' \
    && dhas Deployment aap-operator 'image: "operator:smoke"' 'imagePullPolicy: Never'
}
check "e2e: both images are the ones loaded into kind, never pulled" e2e_images
e2e_ledger() {
  dhas ConfigMap aap-operator-api 'secretRef:' '\{name\}-db-app' 'key: uri' && dlacks ConfigMap aap-operator-api 'cnpg'
}
check "e2e: the ledger of an agent is a Secret named from it, and there is no CloudNativePG store" e2e_ledger
check "e2e: the registries an agent may pin its image from are docker.io, the stand-in's" dhas ConfigMap aap-operator-api 'allowedImageRegistries:' '^      - docker.io$'
e2e_issuer() {
  dhas ConfigMap aap-operator-api 'issuer: http://172.18.0.1:40000' \
    && all_of "$(api_egress_rule 3)" 'cidr: 172.18.0.1/32' 'port: 40000$'
}
check "e2e: the issuer is the runner's address, and the policy's third egress rule reaches exactly it" e2e_issuer
e2e_probe() {
  dhas ConfigMap aap-operator '^    toolProbe:$' '^      enabled: true$' '^      timeoutSecs: 5$' \
    && all_of "$(op_egress_rule 3)" 'cidr: 172.18.0.1/32' 'port: 40123$' '^      to:'
}
check "e2e: the operator probes the stub MCP server on the runner (K3b): the chart turns it on and its policy reaches exactly that address and port" e2e_probe
# Retention of a finished agent's store: a setting only a deployment sets, so the default render names no variable.
# The later checks read the render in $out that precedes these, so each puts it back.
retention_default_off() { keep=$(mktemp); cp "$out" "$keep"; render && lacks 'afterDeleteDays'; r=$?; cp "$keep" "$out"; rm -f "$keep"; return $r; }
check "retention: by default the file names no afterDeleteDays (the setting is off unless a deployment sets it)" retention_default_off
retention_set() {
  keep=$(mktemp); cp "$out" "$keep"
  retention_set_asserts; r=$?; cp "$keep" "$out"; rm -f "$keep"; return $r
}
retention_set_asserts() {
  render --set retention.afterDeleteDays=30 && dhas ConfigMap aap-operator '^    retention:$' '^      afterDeleteDays: 30$' \
    && render --set retention.afterDeleteDays=0 && dhas ConfigMap aap-operator '^      afterDeleteDays: 0$'
}
check "retention: retention.afterDeleteDays is the file's afterDeleteDays (30, and 0 which keeps for ever)" retention_set
e2e_probe_values_in_script() {
  awk '/^toolProbe:$/ { t = 1 } t && /cidr: \$host_addr\/32/ { c = 1 } t && /ports: \[\$mcp_port\]/ { p = 1 } t && /^EOF$/ { exit } END { exit !(c && p) }' "$here/e2e/api-e2e.sh" || return 1
  grep -q 'aap-tool-probe --example test-mcp' "$here/e2e/api-e2e.sh" \
    && grep -q 'tool-servers/e2e-mcp' "$here/e2e/api-e2e.sh" \
    && grep -q 'tool-servers/e2e-mcp-header' "$here/e2e/api-e2e.sh"
}
check "e2e: step 6a builds and starts the stub MCP server, gives toolProbe the host's /32 and the stub's port, and makes the two providers" e2e_probe_values_in_script
check "e2e: the policy admits the pods labelled aap-e2e/client and no other" \
  dhas NetworkPolicy aap-operator-api 'aap-e2e/client: "true"'
check "e2e: no registry, no ExternalSecret and no Ingress are rendered" lacks 'aap-operator-registry|^kind: (ExternalSecret|Ingress)$'
# The script runs in a namespace of its own and makes Secrets of its own (it refuses a cluster that is not a kind cluster's, a namespace and a
# Secret it did not make): nothing the chart renders for it may name the namespace or the A2A bearer's Secret of a real deployment.
e2e_own_names() {
  dhas ConfigMap aap-operator-api '^      namespace: aap-e2e-api$' 'kubernetes.io/metadata.name: aap-e2e-api$' \
    '^      a2aBearer:$' '^        name: e2e-a2a-bearer$' '^        key: AGENT_REGISTRY_AGENT_TOKEN$' \
    && dhas Role aap-operator-api '^  namespace: aap-e2e-api$' && lacks 'another-agentic-system|agent-a2a-bearer'
}
check "e2e: the agents live in the namespace aap-e2e-api and read the bearer from e2e-a2a-bearer; neither the real namespace nor agent-a2a-bearer is named" e2e_own_names

# ---- The values of the kind end-to-end of the tool catalogue (K10) --------------------------------------------------------------
# tests/e2e/k10.values.yaml as k10-e2e.sh installs it: the tool probe ON, its egress to the pods the catalogue's example labels on the server's port,
# and the chart's DNS rule. That the chart renders them as the script depends on is checked here, so that a change that breaks them fails in the
# chart job and not in a kind cluster.
k10_ns=aap-e2e-k10
k10_render() {
  helm template aap-operator "$chart" --namespace "$k10_ns" -f "$here/e2e/k10.values.yaml" \
    --set image.repository=operator --set image.tag=smoke --set image.pullPolicy=Never > "$out"
}
if ! k10_render 2> "$err"; then echo "FAIL k10: the values of the tool catalogue end-to-end do not render: $(head -c 400 "$err")"; fail=1; fi
check "k10: the values of the tool catalogue end-to-end render" has 'kind: Deployment'
k10_probe() {
  dhas ConfigMap aap-operator '^    toolProbe:$' '^      enabled: true$' '^      timeoutSecs: 5$' \
    && all_of "$(op_egress_rule 3)" 'agents.vymalo.com/tool-catalogue: "true"' 'port: 8080$' '^      to:' \
    && all_of "$(op_egress_rule 2)" 'port: 53$' 'k8s-app: kube-dns'
}
check "k10: the operator probes the catalogue's pods (K3b): the chart turns it on, and its policy reaches those pods on 8080 and DNS" k10_probe
k10_script() {
  script="$here/e2e/k10-e2e.sh"
  # shellcheck disable=SC2016 # the pattern is the script's own text, ${...} and $crb and all
  grep -q 'ns=${AAP_E2E_NAMESPACE:-aap-e2e-k10}$' "$script" && grep -q '^made_by=k10-e2e$' "$script" \
    && grep -q 'examples/toolproviders/kubernetes.yaml' "$script" \
    && grep -q 's#name: kubernetes-mcp-view#name: $crb#' "$script"
}
check "k10: the script's namespace and label are the ones the values name, and it renders the catalogue's example (its namespace and the binding's name)" k10_script

# ---- The values of the kind end-to-end of the whole chain (D13) ----------------------------------------------------------------
# tests/e2e/api.values.yaml and tests/e2e/chain.values.yaml (the operator's registry on, and the coder's defaults) with what chain-e2e.sh adds when it
# runs, in the namespace of its own, aap-e2e-chain; and the three files it applies (the orchestrator's manifest, the offer) read as text. That the
# chart renders them as the script depends on is checked here, so that a change that breaks them fails the chart job and not a kind cluster.
chain_ns=aap-e2e-chain
chain_render() {
  helm template aap-operator "$chart" --namespace "$chain_ns" -f "$here/e2e/api.values.yaml" -f "$here/e2e/chain.values.yaml" \
    --set image.repository=operator --set image.tag=smoke --set image.pullPolicy=Never \
    --set api.image.repository=api --set api.image.tag=smoke --set api.image.pullPolicy=Never \
    --set api.config.oidc.issuer=http://172.18.0.1:40000 --set 'api.config.oidc.audiences[0]=aap-e2e-chain' --set api.config.oidc.rolesClaim=agentic_roles \
    --set api.config.defaults.a2aBearer.name=e2e-a2a-bearer --set api.config.defaults.a2aBearer.key=AGENT_REGISTRY_AGENT_TOKEN \
    --set-json "api.config.defaults.allowFrom=[{\"namespaceSelector\":{\"matchLabels\":{\"kubernetes.io/metadata.name\":\"$chain_ns\"}}}]" \
    --set-json 'api.networkPolicy.issuer.to=[{"ipBlock":{"cidr":"172.18.0.1/32"}}]' --set-json 'api.networkPolicy.issuer.ports=[40000]' \
    --set otel.enabled=true --set "otel.endpoint=http://e2e-otel-collector.$chain_ns.svc:4318/v1/traces" --set 'otel.resourceAttributes.deployment\.environment\.name=e2e' \
    --set-json 'otel.to=[{"podSelector":{"matchLabels":{"app.kubernetes.io/name":"e2e-otel-collector"}}}]' \
    --set api.otel.enabled=true --set "api.otel.endpoint=http://e2e-otel-collector.$chain_ns.svc:4318/v1/traces" --set 'api.otel.resourceAttributes.deployment\.environment\.name=e2e' \
    --set-json 'api.otel.to=[{"podSelector":{"matchLabels":{"app.kubernetes.io/name":"e2e-otel-collector"}}}]' > "$out"
}
if ! chain_render 2> "$err"; then echo "FAIL chain: the values of the whole-chain end-to-end do not render: $(head -c 400 "$err")"; fail=1; fi
check "chain: the values of the whole-chain end-to-end render, with the API on" has_all 'kind: Deployment' 'name: aap-operator-api'
# The operator serves its registry with the token of the script's own Secret (the orchestrator reads the same Secret as a file).
chain_registry() {
  dhas Service aap-operator-registry 'port: 8080' \
    && dhas ConfigMap aap-operator '^        file: /var/run/secrets/aap/registry/token$' \
    && dhas Deployment aap-operator 'secretName: e2e-registry-token' '- key: token'
}
check "chain: the operator serves the registry (Service on 8080) with the token of the Secret e2e-registry-token, key token" chain_registry
# Only the pods the script labels may read it: the orchestrator's pod (the label is in its manifest too: below) and the script's curl pod.
chain_policy() {
  dhas NetworkPolicy aap-operator 'aap-e2e/registry-reader: "true"' 'port: 8080' && dlacks NetworkPolicy aap-operator 'aap-e2e/client'
}
check "chain: the operator's policy admits the pods labelled aap-e2e/registry-reader on 8080 and not the API end-to-end's clients" chain_policy
# A new coder gets the deployment's coder defaults: an author, the hosts, the API URL; no GitHub MCP sidecar and no work volume, so the pod is
# the stand-in running `adam-agent` and a Deployment (a work volume per replica would make it a StatefulSet with a claim to wait for).
chain_coder() {
  dhas ConfigMap aap-operator-api '^      coder:$' '^        allowedRepoHosts:$' '^        - github.com$' 'email: e2e-coder@example.invalid' \
    'githubApiUrl: https://api.github.com' '^          sidecar: false$' && dlacks ConfigMap aap-operator-api 'workVolume'
}
check "chain: a new coder gets an author, the hosts and the API URL of chain.values.yaml, no GitHub MCP sidecar and no work volume" chain_coder
chain_own_names() {
  dhas ConfigMap aap-operator-api '^      namespace: aap-e2e-chain$' 'kubernetes.io/metadata.name: aap-e2e-chain$' '^      - aap-e2e-chain$' \
    '^        name: e2e-a2a-bearer$' '^        key: AGENT_REGISTRY_AGENT_TOKEN$' 'issuer: http://172.18.0.1:40000$' \
    && dhas Role aap-operator-api '^  namespace: aap-e2e-chain$' && lacks 'another-agentic-system|agent-a2a-bearer|aap-e2e-api'
}
check "chain: the agents live in the namespace aap-e2e-chain, read the bearer from e2e-a2a-bearer, and the tokens' audience is aap-e2e-chain; neither the real namespace nor the other end-to-end's is named" chain_own_names
check "chain: the ledger of a coder is a Secret named from it, there is no CloudNativePG store, and the stand-in's registry (docker.io) is the one an image may come from" \
  has_all '\{name\}-db-app' 'key: uri' '^      - docker.io$'
# The files the script applies, read as text. The orchestrator's pin is a tag AND a digest, one line of one file (not repeated in a comment of that file
# either: a second copy is a second place to move), and the digest is nowhere else of the chart or the workflows (the script reads the pin from the manifest).
chain_pin() {
  manifest="$here/e2e/chain-orchestrator.yaml"
  [ "$(grep -Ec '^ +image: ghcr\.io/vymalo/another-agentic-system/orchestrator:' "$manifest")" -eq 1 ] || return 1
  grep -Eq '^ +image: ghcr\.io/vymalo/another-agentic-system/orchestrator:sha-[0-9a-f]{7}@sha256:[0-9a-f]{64}$' "$manifest" || return 1
  grep -Eq '^ +image: mirror\.gcr\.io/library/postgres:[0-9][^@ ]*@sha256:[0-9a-f]{64}$' "$manifest" || return 1
  pin_digest=$(sed -n 's/^ *image: ghcr\.io\/vymalo\/another-agentic-system\/orchestrator:[^@]*@\(sha256:[0-9a-f]*\)$/\1/p' "$manifest")
  [ -n "$pin_digest" ] && [ "$(grep -cF "$pin_digest" "$manifest")" -eq 1 ] || return 1
  [ "$(grep -rlF "$pin_digest" "$chart/.." "$chart/../../.github" | wc -l)" -eq 1 ]
}
check "chain: the orchestrator is pinned by tag and digest in chain-orchestrator.yaml, on one line and nowhere else of that file, and Postgres by digest; the orchestrator's digest is in no other file of deploy/ or .github/" chain_pin
chain_manifest() {
  manifest="$here/e2e/chain-orchestrator.yaml"
  # The pod carries the label the operator's policy admits, mounts the Secrets and the ConfigMap the script makes, and the manifests name no namespace.
  grep -q '^        aap-e2e/registry-reader: "true"$' "$manifest" \
    && grep -q 'secretName: e2e-registry-token$' "$manifest" && grep -q 'secretName: e2e-a2a-bearer$' "$manifest" \
    && grep -q 'name: e2e-orchestrator-config$' "$manifest" && grep -q 'name: e2e-orch-db$' "$manifest" \
    && grep -q '^    aap-e2e/part: postgres$' "$manifest" && grep -q '^    aap-e2e/part: orchestrator$' "$manifest" \
    && ! grep -q '^  namespace:' "$manifest" "$here/e2e/chain-offer.yaml"
}
check "chain: the orchestrator's pod has the label the registry's policy admits and mounts the Secrets and ConfigMap the script makes; no manifest names a namespace" chain_manifest
chain_offer() {
  offer="$here/e2e/chain-offer.yaml"
  grep -q '^    agents.vymalo.com/offer: "true"$' "$offer" && grep -q '^    aap-e2e/made-by: chain-e2e$' "$offer" \
    && grep -q '^    name: e2e-agent-models$' "$offer" && grep -q 'secretKey: GATEWAY_API_KEY$' "$offer" && grep -q 'secretKey: GITHUB_APP_PRIVATE_KEY$' "$offer"
}
check "chain: the offer is labelled for the forms and for the script and offers the two keys of e2e-agent-models" chain_offer
chain_script() {
  script="$here/e2e/chain-e2e.sh"
  # shellcheck disable=SC2016 # the pattern is the script's own text, `${...}` and all
  grep -q 'ns=${AAP_E2E_NAMESPACE:-aap-e2e-chain}$' "$script" && grep -q '^made_by=chain-e2e$' "$script" && grep -q '^audience=aap-e2e-chain$' "$script" \
    && grep -q '^models_secret=e2e-agent-models$' "$script" && grep -q '^registry_secret=e2e-registry-token$' "$script" && grep -q '^bearer_secret=e2e-a2a-bearer$' "$script"
}
check "chain: the script's namespace, label, audience and Secrets are the ones the values and the manifests name" chain_script
# K5: the traces step of the whole-chain end-to-end. The values it installs (both otel blocks, the collector's pods as the peers) render what the script reads
# back; the collector's manifest is pinned by tag and digest on one line, in one file, and is the collector the script's steps 6b and 7 read; and the
# collector's log is in the scan for the secrets and the tokens in step 7.
chain_otel_values() {
  dhas ConfigMap aap-operator '^        endpoint: "http://e2e-otel-collector\.aap-e2e-chain\.svc:4318/v1/traces"$' 'deployment.environment.name: e2e' \
    && dhas ConfigMap aap-operator-api '^      otlp:$' '^        endpoint: http://e2e-otel-collector\.aap-e2e-chain\.svc:4318/v1/traces$' 'deployment.environment.name: e2e' \
    && all_of "$(op_egress_rule 3)" 'port: 4318' 'app.kubernetes.io/name: e2e-otel-collector' \
    && all_of "$(api_egress_rule 4)" 'port: 4318' 'app.kubernetes.io/name: e2e-otel-collector'
}
check "chain: both services are told to send their traces to e2e-otel-collector (otel.* and api.otel.*), and each policy has an egress rule to its pods on 4318" chain_otel_values
chain_collector() {
  manifest="$here/e2e/otel-collector.yaml"
  [ "$(grep -Ec '^ +image: ghcr\.io/open-telemetry/opentelemetry-collector-releases/opentelemetry-collector:' "$manifest")" -eq 1 ] || return 1
  grep -Eq '^ +image: ghcr\.io/open-telemetry/opentelemetry-collector-releases/opentelemetry-collector:[0-9]+\.[0-9]+\.[0-9]+@sha256:[0-9a-f]{64}$' "$manifest" || return 1
  pin_digest=$(sed -n 's/^ *image: ghcr\.io\/open-telemetry\/opentelemetry-collector-releases\/opentelemetry-collector:[^@]*@\(sha256:[0-9a-f]*\)$/\1/p' "$manifest")
  [ -n "$pin_digest" ] && [ "$(grep -cF "$pin_digest" "$manifest")" -eq 1 ] || return 1
  [ "$(grep -rlF "$pin_digest" "$chart/.." "$chart/../../.github" | wc -l)" -eq 1 ] || return 1
  # An OTLP/HTTP receiver on 4318 and the debug exporter in detail: what the script reads. No namespace; the script's label on every object.
  grep -q '^            endpoint: 0.0.0.0:4318$' "$manifest" && grep -q '^        verbosity: detailed$' "$manifest" \
    && [ "$(grep -c '^    aap-e2e/made-by: chain-e2e$' "$manifest")" -eq 3 ] && ! grep -q '^  namespace:' "$manifest" \
    && grep -q '^  name: e2e-otel-collector-config$' "$manifest" || return 1
  script="$here/e2e/chain-e2e.sh"
  # shellcheck disable=SC2016 # the patterns are the script's own text, `$work` and `$collector` and all
  grep -q '^collector=e2e-otel-collector$' "$script" \
    && [ "$(grep -c '"$work/otel.log" "$work/seen"' "$script")" -eq 2 ] && grep -q '^read_log "\$collector" otel.log ' "$script"
}
check "chain: the collector is pinned by tag and digest in otel-collector.yaml, on one line and in no other file of deploy/ or .github/; it receives OTLP/HTTP on 4318 and writes what it gets to its log, which step 7 scans for the secrets and the tokens" chain_collector
# Step 6b requires the span of the delete (a request for one agent: named by the template, not skipped when absent) and step 7 requires that the
# collector's log holds no subject of the people the run minted tokens for. The script's own text, as a check can read it without a cluster.
chain_trace_checks() {
  script="$here/e2e/chain-e2e.sh"
  # shellcheck disable=SC2016 # the patterns are the script's own text, `$work` and all
  grep -qF "'Name +: DELETE /v1/agents/\\{name\\}' 'http\\.route: Str\\(/v1/agents/\\{name\\}\\)'" "$script" \
    && grep -qF 'die "no span of the delete of one agent is named by its route template' "$script" \
    && ! grep -qF "grep -Eq 'Name +: GET /v1/agents/' \"\$work/otel.log\" &&" "$script" \
    && grep -qF "printf '%s\\n' \"\$1\" >> \"\$work/subjects\"" "$script" \
    && grep -qF 'if grep -qF -f "$work/subjects" "$work/otel.log"; then' "$script" \
    && grep -qF '[ -s "$work/subjects" ] || die' "$script"
}
check "chain: step 6b requires a span named DELETE /v1/agents/{name} (it is no longer skipped when there is none) and step 7 fails if the collector's log holds the subject of a person the run minted a token for" chain_trace_checks
# The aapctl step of the API's end-to-end (K9b-1, 6b): before the step that reads every answer and log for the tokens and the secret, the token
# only in the environment of the command (never an argument: `ps` shows it), every byte it says read in that step, the binary built when
# AAPCTL_BIN is not set, and the workflow's job builds it. The step itself passed in CI (run 43706119020 at 970afa0, verified 2026-11-15).
api_aapctl_step() {
  script="$here/e2e/api-e2e.sh"
  repo=$(cd "$here/../../.." && pwd)
  six_b=$(grep -n '^step "6b\. ' "$script" | head -n 1 | cut -d: -f1)
  seven=$(grep -n '^step "7\. ' "$script" | head -n 1 | cut -d: -f1)
  # shellcheck disable=SC2016 # the patterns are the script's own text, `$art` and `$work` and all
  [ -n "$six_b" ] && [ -n "$seven" ] && [ "$six_b" -lt "$seven" ] \
    && grep -q 'AAPCTL_TOKEN="\$art"' "$script" \
    && ! grep -Eq -- '--token( |=)' "$script" \
    && grep -q 'cat "\$work/ctl.out" "\$work/ctl.err" >> "\$work/seen"' "$script" \
    && grep -q 'cargo build --locked -p aap-cli' "$script" \
    && grep -q 'cargo build --locked -p aap-cli' "$repo/.github/workflows/operator-image.yml" \
    && grep -q 'AAPCTL_BIN: ' "$repo/.github/workflows/operator-image.yml"
}
check "api-e2e: step 6b (aapctl) is before step 7, passes its token in the environment and never as an argument, and its output is read in step 7" api_aapctl_step
# Q207: the CPU guard's end-to-end gates the push, and its metrics-server image is pinned by digest (the manifest names a tag only).
cpuguard_gates_the_push() {
  wf="$here/../../../.github/workflows/operator-image.yml"
  # the `needs:` of the job `push`: the first one after its key
  needs=$(awk '/^  push:$/ { in_push = 1; next } in_push && /^    needs: / { print; exit } /^  [a-z0-9-]+:$/ { in_push = 0 }' "$wf")
  [ -n "$needs" ] && printf '%s\n' "$needs" | grep -Eq '[[ ,]cpuguard-e2e[],]'
}
check "the job cpuguard-e2e is in the needs of the job push (it gates the image push)" cpuguard_gates_the_push
cpuguard_pins_metrics_server() {
  script="$here/e2e/cpuguard-e2e.sh"
  # shellcheck disable=SC2016 # the pattern is the script's own text, `$ms_image` and all
  [ "$(grep -c '^ms_digest=sha256:[0-9a-f]\{64\}$' "$script")" -eq 1 ] \
    && grep -q '^ms_image=registry\.k8s\.io/metrics-server/metrics-server:v0\.9\.1$' "$script" \
    && grep -q 'image: \$ms_image@\$ms_digest' "$script"
}
check "cpuguard-e2e pins the image of metrics-server by digest" cpuguard_pins_metrics_server
# Q213: the canary with the real coder runs in its own job, which is in the `gate` of the workflow and, like run-pods-e2e, is not in the needs of `push` (it pulls
# the 3 GB coder); it installs metrics-server from the same manifest and digest as cpuguard-e2e.sh, and installs the chart with the guard's own numbers.
cpuguard_coder_job() {
  wf="$here/../../../.github/workflows/operator-image.yml"
  script="$here/e2e/cpuguard-coder-e2e.sh"
  push_needs=$(awk '/^  push:$/ { in_push = 1; next } in_push && /^    needs: / { print; exit } /^  [a-z0-9-]+:$/ { in_push = 0 }' "$wf")
  gate_needs=$(awk '/^  gate:$/ { in_gate = 1; next } in_gate && /^    needs: / { print; exit } /^  [a-z0-9-]+:$/ { in_gate = 0 }' "$wf")
  # shellcheck disable=SC2016 # the pattern is the script's own text, `$here` and all
  [ -n "$push_needs" ] && [ -n "$gate_needs" ] \
    && ! printf '%s\n' "$push_needs" | grep -Eq '[[ ,]cpuguard-coder-e2e[],]' \
    && printf '%s\n' "$gate_needs" | grep -Eq '[[ ,]cpuguard-coder-e2e[],]' \
    && grep -q '^  cpuguard-coder-e2e:$' "$wf" \
    && grep -q 'run: sh deploy/operator/tests/e2e/cpuguard-coder-e2e.sh' "$wf" \
    && [ "$(cat "$here/e2e/cpuguard-e2e.sh" "$script" | grep -E '^(ms_url|ms_sha256|ms_image|ms_digest)=' | sort -u | wc -l)" -eq 4 ] \
    && grep -q -- '-f "\$here/run-pods.values.yaml" -f "\$here/cpuguard.values.yaml"' "$script" \
    && grep -q -- '--set runPods.idleSecs=0' "$script" \
    && grep -q '^quiet_secs=60 ' "$script" && grep -q '^sustained_secs=120 ' "$script" \
    && grep -q '^    quietSecs: 60$' "$here/e2e/cpuguard.values.yaml" && grep -q '^    sustainedSecs: 120$' "$here/e2e/cpuguard.values.yaml"
}
check "cpuguard-coder-e2e: its own job in the gate and not in the push, the same metrics-server pin, the chart's guard values and the numbers it asserts" cpuguard_coder_job

# ---- The values of the kind end-to-end of run pods (D15b) ---------------------------------------------------------------------
# tests/e2e/run-pods.values.yaml with what run-pods-e2e.sh adds when it runs (the image of the job, loaded into kind and never pulled), in the
# namespace of its own, aap-e2e-runpods; and the files it applies, read as text. That the script does what it says is the job's; that what it
# depends on is in the chart, in the fixtures and in the script's own constants is what is held here.
rp_ns=aap-e2e-runpods
rp_render() {
  helm template aap-operator "$chart" --namespace "$rp_ns" -f "$here/e2e/run-pods.values.yaml" \
    --set image.repository=operator --set image.tag=smoke --set image.pullPolicy=Never "$@" > "$out"
}
if ! rp_render 2> "$err"; then echo "FAIL run pods e2e: the values of the run pods end-to-end do not render: $(head -c 400 "$err")"; fail=1; fi
rp_objects() {
  dhas PriorityClass aap-operator-aap-e2e-runpods-run 'value: 0' 'preemptionPolicy: Never' \
    && dhas ValidatingAdmissionPolicy aap-operator-aap-e2e-runpods-run-pods 'kind: ValidatingAdmissionPolicy' \
    && dhas ValidatingAdmissionPolicyBinding aap-operator-aap-e2e-runpods-run-pods 'validationActions:' 'parameterNotFoundAction: Allow' 'key: kubernetes.io/metadata.name' 'operator: In' '- aap-e2e-runpods' \
    && dhas Role aap-operator-run-pods 'namespace: aap-e2e-runpods' 'resources: \["pods/exec"\]' \
    && dhas ConfigMap aap-operator 'namespace: aap-e2e-runpods' 'priorityClass: aap-operator-aap-e2e-runpods-run' 'role: aap-operator-run-pods'
}
check "run pods e2e: the values render the PriorityClass, the policy and its binding for the namespace aap-e2e-runpods, the Role of run pods, and the settings that name them" rp_objects
rp_settings() {
  dhas ConfigMap aap-operator '^        pods: 2$' 'idleSecs: 120' 'standard:' 'memory: 2Gi' 'digest: sha256:[0-9a-f]{64}' 'tag: [0-9]' \
    '^        replicas: 2$' '^        - 443$' '^        - registry.npmjs.org$' '^        extraAllow: \[\]$'
}
check "run pods e2e: the quota is two pods (the script fills it, is refused a third pod and makes a third run wait), a pod idle for 120 s goes, the class is standard, and the run image is pinned by digest" rp_settings
# shellcheck disable=SC2016  # the patterns are the script's own text, `$name` in them is literal
rp_node_type() {
  # ANR-660: the values pin run pods to a node type, the script labels the nodes with the same key and value before the upgrade (and not before the
  # first install, which has no run pods) and takes the label off in its cleanup, and the policy and the settings of the render carry it.
  script="$here/e2e/run-pods-e2e.sh"
  dhas ConfigMap aap-operator '^      nodeType:$' '^        labelKey: aap-e2e/node-type$' '^        - e2e$' \
    && dhas ValidatingAdmissionPolicy aap-operator-aap-e2e-runpods-run-pods 'params.data.nodeTypeKey' \
    && grep -q '^node_type_key=aap-e2e/node-type$' "$script" && grep -q '^node_type_value=e2e$' "$script" \
    && grep -q 'kubectl label node --all "$node_type_key=$node_type_value"' "$script" \
    && grep -q 'kubectl label node --all "$node_type_key-"' "$script" \
    && [ "$(grep -n 'kubectl label node --all "$node_type_key=' "$script" | cut -d: -f1)" -gt "$(grep -n '^helm_install --set runPods.enabled=false' "$script" | cut -d: -f1)" ] \
    && grep -q 'ran fewer than 40 cases' "$script" \
    && grep -q 'restore_node_type_params()' "$script" && grep -q '^params_patched=0' "$script" && grep -q 'if \[ "$params_patched" = 1 \]; then restore_node_type_params' "$script" \
    && grep -q '"op":"remove","path":"/data/nodeTypeKey"' "$script" && grep -q 'ran fewer than 40 cases without the node-type keys' "$script"
}
check "run pods e2e: the values pin run pods to aap-e2e/node-type=e2e, the script labels the nodes after the first install and unlabels them in its cleanup, and expects the node-type cases of the admission test" rp_node_type
check "run pods e2e: no registry, no Platform API, no Ingress and no ExternalSecret are rendered: this end-to-end is about the operator and the coder" \
  lacks 'aap-operator-registry|aap-operator-api|^kind: (Ingress|ExternalSecret)$|^    registry:$|^    telemetry:$'
check "run pods e2e: the operator watches the namespace of the release, runs the image of the job and never pulls it" \
  dhas Deployment aap-operator '^          args: \[run, --config, /etc/aap-operator/config.yaml\]$' 'image: "operator:smoke"' 'imagePullPolicy: Never' \
  && dhas ConfigMap aap-operator '^        - "aap-e2e-runpods"$' '^    runPods:$'
rp_one_flag_apart() {
  # The script installs twice with one values file: with run pods off, nothing of them is rendered, and the keys they leave behind (the quota, the idle time)
  # are not checked; with the flag removed, they are all there.
  rp_render --set runPods.enabled=false && lacks "$run_pods_traces" && dhas ConfigMap aap-operator '^        - "aap-e2e-runpods"$' \
    && rp_render && has_all 'kind: PriorityClass' 'kind: ValidatingAdmissionPolicy$' '^    runPods:$'
}
check "run pods e2e: the same values file renders no trace of run pods with runPods.enabled=false (the first install) and all of them without the flag (the upgrade)" rp_one_flag_apart
rp_render
rp_pin() {
  fixtures="$here/e2e/run-pods.yaml"
  [ "$(grep -Ec '^ +ref: ghcr\.io/vymalo/another-adam-rs/coder:' "$fixtures")" -eq 2 ] || return 1
  [ "$(grep -E '^ +ref: ghcr\.io/vymalo/another-adam-rs/coder:' "$fixtures" | sed 's/^ *//' | sort -u | wc -l)" -eq 1 ] || return 1
  grep -Eq "^ +ref: $coder_pin_re\$" "$fixtures" || return 1
  pin_digest=$(sed -n 's/^ *ref: ghcr\.io\/vymalo\/another-adam-rs\/coder:[^@]*@\(sha256:[0-9a-f]*\)$/\1/p' "$fixtures" | sort -u)
  [ -n "$pin_digest" ] && [ "$(grep -cF "$pin_digest" "$fixtures")" -eq 2 ] || return 1
  # The digest is in this file of deploy/ and .github/ (the script reads the pin from it, the model's manifest gets it from the script) and in four
  # others, and no more: the chart's `defaultAgentImage`, which is the same image since ANR-1200 (the default coder is the one this end-to-end
  # proves), the coder of S9's end-to-end (a test holds it equal to that default), the README's Values section that documents both (docs/values.md
  # since the README's long sections moved there), and the sleep/wake end-to-end's
  # coder (ANR-763, which must run the same image). The chart's golden renders carry it because they render that default, so they are left out of the count.
  found=$(grep -rlF "$pin_digest" "$chart/.." "$chart/../../.github" | grep -v '/tests/golden/')
  [ "$(printf '%s\n' "$found" | wc -l)" -eq 5 ] || return 1
  for f in '/values\.yaml$' '/tests/e2e/run-pods\.yaml$' '/tests/e2e/sleep\.yaml$' '/tests/e2e/coder\.yaml$' '/docs/values\.md$'; do
    printf '%s\n' "$found" | grep -Eq "$f" || return 1
  done
  grep -Eq "^defaultAgentImage: ghcr\.io/vymalo/another-adam-rs/coder:($coder_tag_re)@$pin_digest\$" "$chart/values.yaml"
}
check "run pods e2e: the coder is pinned by tag and digest, on two lines of run-pods.yaml that are one pin, and its digest is in no file of deploy/ or .github/ but run-pods.yaml, the chart's defaultAgentImage, S9's coder, the sleep end-to-end's coder and the README's Values (docs/values.md)" rp_pin
rp_pin_forms() {
  d=$(printf 'a%.0s' $(seq 64))
  r=ghcr.io/vymalo/another-adam-rs/coder
  for good in "$r:sha-b6ff2ba@sha256:$d" "$r:0.41.0@sha256:$d" "$r:1.0.10@sha256:$d" "$r:10.200.3000@sha256:$d"; do
    coder_pin_ok "$good" || return 1
  done
  for bad in "$r:latest@sha256:$d" "$r@sha256:$d" "$r:0.41.0" "$r:sha-b6ff2ba" "$r:0.41@sha256:$d" "$r:v0.41.0@sha256:$d" \
    "$r:0.41.0-rc.1@sha256:$d" "$r:0.41.0.1@sha256:$d" "$r:00.41.0@sha256:$d" "$r:0.041.0@sha256:$d" "$r:sha-b6ff2b@sha256:$d" "$r:sha-b6ff2bab@sha256:$d" \
    "$r:sha-B6FF2BA@sha256:$d" "$r:0.41.0@sha256:${d%a}" "$r:0.41.0@sha256:${d}a" "x$r:0.41.0@sha256:$d" "ghcr.io/other/coder:0.41.0@sha256:$d"; do
    ! coder_pin_ok "$bad" || return 1
  done
  # The three end-to-ends refuse with this same function.
  # shellcheck disable=SC2016 # the pattern is the script's own text
  for script in run-pods sleep k10; do
    grep -qF 'coder_pin_ok "$coder_image"' "$here/e2e/$script-e2e.sh" || return 1
  done
}
check "a coder pin is a sha-<7 hex> or an X.Y.Z tag and a sha256 digest, nothing else, and the end-to-ends hold it so" rp_pin_forms
rp_support() {
  support="$here/e2e/run-pods-support.yaml"
  [ "$(grep -c '^          image: __CODER_IMAGE__$' "$support")" -eq 1 ] || return 1
  support_postgres=$(sed -n 's/^ *image: \(mirror\.gcr\.io\/library\/postgres:[^ ]*@sha256:[0-9a-f]\{64\}\)$/\1/p' "$support")
  [ -n "$support_postgres" ] && grep -qF "image: $support_postgres" "$here/e2e/postgres.yaml" || return 1
  ! grep -q '^  namespace:' "$support" "$here/e2e/run-pods.yaml" || return 1
  # Every object carries the label the script applies over and deletes by, and the part it is applied in.
  [ "$(grep -c '^    aap-e2e/made-by: run-pods-e2e$' "$support")" -eq "$(grep -c '^kind: ' "$support")" ] || return 1
  [ "$(grep -c '^    aap-e2e/made-by: run-pods-e2e$' "$here/e2e/run-pods.yaml")" -eq "$(grep -c '^kind: ' "$here/e2e/run-pods.yaml")" ] || return 1
  grep -q '^    aap-e2e/part: postgres$' "$support" && grep -q '^    aap-e2e/part: model$' "$support" \
    && grep -q '^    aap-e2e/part: plain$' "$here/e2e/run-pods.yaml" && grep -q '^    aap-e2e/part: coder$' "$here/e2e/run-pods.yaml"
}
check "run pods e2e: the support manifest runs the coder's pin for the model and Postgres by digest (the pin of postgres.yaml); every object of it and of the fixtures carries the script's label; none names a namespace" rp_support
rp_script() {
  script="$here/e2e/run-pods-e2e.sh"
  # shellcheck disable=SC2016 # the patterns are the script's own text, `${...}` and `$ns` and all
  grep -q 'ns=${AAP_E2E_NAMESPACE:-aap-e2e-runpods}$' "$script" && grep -q '^made_by=run-pods-e2e$' "$script" && grep -q '^op=aap-operator ' "$script" \
    && grep -q '^class=$op-$ns-run ' "$script" && grep -q '^policy=$op-$ns-run-pods ' "$script" && grep -q '^run_role=$op-run-pods ' "$script" \
    && grep -q '^plain=e2e-plain$' "$script" && grep -q '^coder=e2e-coder$' "$script" && grep -q '^proxy=$coder-egress ' "$script" \
    && grep -q '^  name: e2e-plain$' "$here/e2e/run-pods.yaml" && grep -q '^  name: e2e-coder$' "$here/e2e/run-pods.yaml" \
    && grep -q 'kind-\*) ;;' "$script" && grep -q 'export HELM_KUBECONTEXT=' "$script" && grep -q "grep -F 'panicked at'" "$script"
}
check "run pods e2e: the script's namespace, label, names (the class, the policy, the Role, the two agents) and guards are the ones the values and the fixtures name" rp_script
rp_model() {
  model="$here/e2e/run-pods-model.js"
  script="$here/e2e/run-pods-e2e.sh"
  # The script and the model agree on the file names, the answer's first line and the keys the probe prints.
  # shellcheck disable=SC2016 # the patterns are the files' own text, `$(...)` and `$2` and all
  grep -qF "'RUNPODS-PROBE '" "$model" && grep -qF 'RUNPODS-PROBE a' "$script" \
    && grep -qF "/tmp/probe-' + name + '.out'" "$model" && grep -qF '/tmp/probe-$2.out' "$script" \
    && grep -qF "/tmp/release-" "$script" && grep -qF 'until [ -f' "$model" \
    && grep -qF -- '-ls=$(ls -a' "$model" && grep -qF 'peer0-ls' "$script" && grep -qF 'mirror-write' "$model" && grep -qF 'mirror-write' "$script" \
    && grep -qF 'run-pods-model: listening' "$model" && grep -qF 'run-pods-model: listening' "$script"
}
check "run pods e2e: the model's script and the end-to-end script agree on the first line of the answer, the probe file and the release file, and the keys the probe prints" rp_model
rp_vector() {
  vector="$here/e2e/git-sandbox-vector.sh"
  # Vendored, not written here: line 2 says from where and at which revision, line 4 the sha256 of everything from line 5 on, which is the upstream file
  # from its second line on. An edit of the file is a hash that no longer fits; a revision that is not the parity goldens' is a vector nobody re-read.
  rev=$(sed -n '2s/^# VENDORED from vymalo\/another-adam-rs, deploy\/coder\/tests\/git-sandbox-vector\.sh at \([0-9a-f]\{40\}\) .*/\1/p' "$vector")
  want=$(sed -n '4s/^# Everything below this block is the upstream file from its second line on, byte for byte; its sha256 is \([0-9a-f]\{64\}\) .*/\1/p' "$vector")
  [ -n "$rev" ] && [ -n "$want" ] || return 1
  [ "$(tail -n +5 "$vector" | sha256sum | cut -d' ' -f1)" = "$want" ] || return 1
  grep -q "^const ADAM_RS_REV: &str = \"$rev\";\$" "$chart/../../tools/xtask/src/golden/adam_parity.rs" && sh -n "$vector" && head -n 1 "$vector" | grep -qx '#!/bin/sh'
}
check "run pods e2e: the vector script is the one of adam-rs at the revision of the parity goldens, vendored byte for byte (its header says where from and the hash of the rest)" rp_vector
rp_sandbox_step() {
  script="$here/e2e/run-pods-e2e.sh"
  # The step asks of the pod the operator made what adam-rs's kind-run-pods.sh asks of the pod of its chart: each of these is a line of the script.
  # shellcheck disable=SC2016 # the patterns are the script's own text
  grep -q '^step "4b\. the git sandbox of ' "$script" && grep -qF '"$here/git-sandbox-vector.sh"' "$script" \
    && grep -qF 'secrets5="token appkey modelkey bearer databaseurl"' "$script" && grep -qF 'finds_all "$work/marker.coder"' "$script" && grep -qF 'finds_none "$work/marker.sandbox"' "$script" \
    && grep -qF "tini -- adam-git-sandbox" "$script" && grep -qF 'readOnlyRootFilesystem == true' "$script" && grep -qF 'automountServiceAccountToken == false' "$script" \
    && grep -qF 'kube-api-access' "$script" && grep -qF 'GIT_SANDBOX_SOCKET' "$script" && grep -qF '"subcommand":"worktree"' "$script" \
    && grep -qF 'no_sandbox "$work/plain-statefulset.json"' "$script" && grep -qF 'no_sandbox "$work/plain-statefulset.after.json"' "$script" \
    && grep -qF 'for f in operator.log plain.log model.log coder-start.log sandbox.log' "$script"
}
check "run pods e2e: the script has the sandbox step (4b): the pod's shape, the controls, the sandbox's emptiness, a commit through the socket, the vector with its control, the coder's own worktree in the sandbox's log, and the plain coder without any of it" rp_sandbox_step

# ---- The values of the kind end-to-end of the pod-minute meter (ANR-1447) ------------------------------------------------------
# tests/e2e/meter.values.yaml with what meter-e2e.sh adds when it runs (the image of the job, loaded into kind and never pulled; the
# stubs' address and ports on the runner), in the namespace of its own, aap-e2e-meter; and the script and the run pod, read as text.
# That the chart renders them, and renders them as the script depends on, is checked here, so that a change that breaks them fails in
# the chart job and not in a kind cluster.
meter_ns=aap-e2e-meter
meter_render() {
  helm template aap-operator "$chart" --namespace "$meter_ns" -f "$here/e2e/meter.values.yaml" \
    --set image.repository=operator --set image.tag=smoke --set image.pullPolicy=Never > "$out"
}
if ! meter_render 2> "$err"; then echo "FAIL meter e2e: the values of the pod-minute meter end-to-end do not render: $(head -c 400 "$err")"; fail=1; fi
meter_settings() {
  dhas ConfigMap aap-operator '^    metering:$' '^      enabled: true$' '^      source: "aap-operator"$' '^      periodSecs: 5$' \
    '^      broker:$' '^        url: "http://172.18.0.1:18080"$' '^        token:$' \
    '^          file: /var/run/secrets/aap/metering/broker-token$' \
    '^      collector:$' '^        endpoint: "http://172.18.0.1:14318"$' \
    '^    runPods:$' '^      nodeType:$' '^        admitted:$' '^        - standard$' '^        labelKey: aap-e2e/node-type$'
}
check "meter e2e: the values turn the meter on (period 5, the broker's file, the collector's endpoint) and run pods on with the one admitted node type" meter_settings
meter_one_admitted() {
  [ "$(doc ConfigMap aap-operator | awk '/^      nodeType:$/ { f = 1; next } f && /^        - / { n++ } f && /^      [a-z]/ { exit } END { print n + 0 }')" -eq 1 ]
}
check "meter e2e: runPods.nodeType admits exactly one value (the meter reads a run pod's node type from its node affinity, and with none or several it knows no line)" meter_one_admitted
meter_mounts() {
  dhas Deployment aap-operator 'name: metering-token' 'mountPath: /var/run/secrets/aap/metering' \
    'secretName: meter-broker-token' '- key: token' 'path: broker-token'
}
check "meter e2e: the operator mounts the broker's bearer from meter-broker-token/token at /var/run/secrets/aap/metering" meter_mounts
meter_peers() {
  all_of "$(op_egress_rule 2)" 'port: 53$' 'k8s-app: kube-dns' \
    && all_of "$(op_egress_rule 3)" 'cidr: 172.18.0.1/32' 'port: 18080$' \
    && all_of "$(op_egress_rule 4)" 'cidr: 172.18.0.1/32' 'port: 14318$' \
    && [ "$(op_egress_rules)" -eq 4 ]
}
check "meter e2e: the operator's policy is DNS and exactly the runner's address on the broker's and the collector's ports (four egress rules)" meter_peers
meter_script() {
  script="$here/e2e/meter-e2e.sh"
  # shellcheck disable=SC2016 # the patterns are the script's own text, `${...}` and `$broker_url` and all
  grep -q 'ns=${AAP_E2E_NAMESPACE:-aap-e2e-meter}$' "$script" && grep -q '^made_by=meter-e2e$' "$script" \
    && grep -q 'kind-\*) ;;' "$script" && grep -q 'export HELM_KUBECONTEXT=' "$script" \
    && grep -q '^node_type_key=aap-e2e/node-type ' "$script" && grep -q '^node_type_value=standard ' "$script" \
    && grep -q '^pod=e2e-meter-run ' "$script" && grep -q '^run_id=e2e-meter-run-1 ' "$script" \
    && grep -q 'meter-stubs.mjs' "$script" && grep -q 'meter-stubs: ready' "$script" \
    && grep -q 'metering.broker.url=$broker_url' "$script" && grep -q 'metering.broker.port=$broker_port' "$script" \
    && grep -q 'metering.collector.endpoint=$collector_url' "$script" && grep -q 'metering.collector.port=$collector_port' "$script" \
    && grep -qF 'metering.broker.to=[{\"ipBlock\"' "$script" && grep -qF 'metering.collector.to=[{\"ipBlock\"' "$script"
}
check "meter e2e: the script's namespace, label, node type, run pod and run id are the values' and the fixtures', and it overrides the placeholders with the stubs' address and ports" meter_script
meter_stub() {
  stub="$here/e2e/meter-stubs.mjs"
  script="$here/e2e/meter-e2e.sh"
  # The script waits for the stubs' readiness line and parses the two ports they print: the stub prints the same words,
  # with the `meter-stubs: ` prefix its `log` adds.
  grep -q 'log("ready")' "$stub" && grep -q 'meter-stubs: ready' "$script" \
    && grep -q 'broker listening on 0.0.0.0:' "$stub" && grep -q 'meter-stubs: broker listening on 0' "$script" \
    && grep -q 'collector listening on 0.0.0.0:' "$stub" && grep -q 'meter-stubs: collector listening on 0' "$script" \
    && grep -q 'internal/runs' "$stub" && grep -q 'v1/logs' "$stub" \
    && grep -q 'internal/runs' "$script" && grep -q 'v1/logs' "$script"
}
check "meter e2e: the stubs' readiness and port lines are the ones the script waits for and parses, and both name the broker's route and the collector's" meter_stub
meter_run_pod() {
  pod="$here/e2e/meter-run.yaml"
  grep -q '^    aap-e2e/made-by: meter-e2e$' "$pod" \
    && grep -q '^    app.kubernetes.io/managed-by: adam-agent$' "$pod" && grep -q '^    app.kubernetes.io/component: run$' "$pod" \
    && grep -q '^    app.kubernetes.io/instance: e2e-meter$' "$pod" && grep -q '^    app.kubernetes.io/name: e2e-meter-run$' "$pod" \
    && grep -q '^    adam.vymalo.com/run: "0123456789ab"$' "$pod" && grep -q '^    adam.vymalo.com/run-id: e2e-meter-run-1$' "$pod" \
    && grep -q '^    agents.vymalo.com/size-weight: "1"$' "$pod" && grep -q '^              - key: aap-e2e/node-type$' "$pod" \
    && grep -q '^      command: \["sleep", "90"\]$' "$pod" && grep -q '^      image: aap-stub:ci$' "$pod"
}
check "meter e2e: the run pod carries the facts the meter reads (the coder's labels, the 12-hex label and the run-id annotation, the size weight 1, the admitted node type) and runs sleep 90 on the stand-in" meter_run_pod
check "meter e2e: the script is a shell script sh can read" sh -n "$here/e2e/meter-e2e.sh"

if [ "$fail" -eq 0 ]; then echo "operator chart checks passed"; else echo "operator chart checks FAILED"; exit 1; fi
