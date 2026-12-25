//! The operator's own objects: its Deployment, its rights, its registry, its replicas and the namespaces it watches.

use anyhow::Result;

use super::Report;
use super::helm::{Helm, NAMESPACE, Render};

const RUN_PODS: &str = "aap-operator-run-pods";
const TWO_TEAMS: &str = r#"json:watchNamespaces=["team-a","team-b"]"#;

/// What the READMEs of the controller's, the runtime's and the stores' crates list, and nothing else.
pub const BASE_RULES: [&str; 13] = [
    "[agents.vymalo.com] [agentservices, agentconfigs] [get, list, watch, patch]",
    "[agents.vymalo.com] [modelendpoints, toolproviders, agentenvironments, securityprofiles, tooluniverses, accesspolicies, agentroutes] [get, list, watch]",
    "[agents.vymalo.com] [agentrevisions] [get, list, watch, create, delete]",
    "[agents.vymalo.com] [agentservices/status, agentconfigs/status] [patch]",
    SHARED_STATUS,
    "[events.k8s.io] [events] [create, patch]",
    "[apps] [statefulsets, deployments] [get, list, watch, patch, create, delete]",
    "[apps] [replicasets] [get]",
    "[batch] [jobs] [get]",
    "[\"\"] [services, configmaps, persistentvolumeclaims] [get, list, patch, create, delete]",
    "[networking.k8s.io] [networkpolicies] [get, list, patch, create, delete]",
    "[policy] [poddisruptionbudgets] [get, list, patch, create, delete]",
    "[\"\"] [pods] [list, watch]",
];
const SHARED_STATUS: &str = "[agents.vymalo.com] [modelendpoints/status, toolproviders/status, agentenvironments/status, securityprofiles/status, tooluniverses/status, accesspolicies/status, agentroutes/status, agentrevisions/status] [patch]";
pub const CNPG_RULES: [&str; 2] = [
    "[postgresql.cnpg.io] [clusters] [get, list, patch, create, delete]",
    "[postgresql.cnpg.io] [databases] [get]",
];

/// The operator's Role has exactly these rules, in this order.
pub fn rules_are(render: &Render, sets: &[&[&str]]) -> bool {
    render.doc("Role", "aap-operator").rules() == sets.concat()
}

/// The namespaces in the file's `watch.namespaces`, as they are written.
fn watched(render: &Render) -> Vec<String> {
    let config = render.doc("ConfigMap", "aap-operator");
    let names = config.block("      namespaces:");
    names
        .iter()
        .filter_map(|l| l.strip_prefix("        - ").map(String::from))
        .collect()
}

/// The example of a deployment that takes the registry's token from an ExternalSecret.
fn external_secret(helm: &Helm, t: &mut Report) -> Result<()> {
    let r = helm.render(&["examples/netcup.values.yaml"])?;
    let secret = r.doc("ExternalSecret", "aap-operator-registry");
    t.check(
        "netcup: an ExternalSecret on the ssegning-aws ClusterSecretStore, from prod/another-agentic/env, one property",
        secret.has(&[
            "name: ssegning-aws",
            "kind: ClusterSecretStore",
            "key: prod/another-agentic/env",
            "property: agent_registry_token",
        ]),
    );
    t.check(
        "netcup: the Secret it makes is the one the pod mounts, key token",
        secret.has(&["name: aap-operator-registry$", "secretKey: token"]),
    );
    t.check(
        "netcup: the pod mounts it",
        r.doc("Deployment", "aap-operator")
            .has(&["secretName: aap-operator-registry", "key: token"]),
    );
    t.check(
        "netcup: only the orchestrator's pods may read the registry",
        r.doc("NetworkPolicy", "aap-operator")
            .has(&["app.kubernetes.io/component: orchestrator"]),
    );
    t.check("netcup: no Secret object, still", r.lacks("^kind: Secret$"));
    Ok(())
}

pub fn run(helm: &Helm, report: &mut Report) -> Result<()> {
    defaults(helm, report)?;
    default_agent_image(helm, report)?;
    deployment(helm, report)?;
    rights(helm, report)?;
    replicas(helm, report)?;
    registry(helm, report)?;
    external_secret(helm, report)?;
    namespaces(helm, report)?;
    namespaces_refused(helm, report)
}

/// The default render: no registry, nothing a secret could be in.
fn defaults(helm: &Helm, t: &mut Report) -> Result<()> {
    let r = helm.render(&[])?;
    let pod = r.doc("Deployment", "aap-operator");
    let policy = r.doc("NetworkPolicy", "aap-operator");
    t.check(
        "no Secret object is rendered (the token is an existing Secret or an ExternalSecret)",
        r.lacks("^kind: Secret$"),
    );
    t.check(
        "no token-looking value in the render",
        r.lacks("(ghp_|github_pat_|gho_|sk-[A-Za-z0-9]{8}|-----BEGIN|AKIA[0-9A-Z]{16}|xox[bp]-|eyJ[A-Za-z0-9_-]{20})"),
    );
    t.check(
        "no ClusterRole and no ClusterRoleBinding: the operator is namespaced",
        r.lacks("^kind: Cluster(Role|RoleBinding)$"),
    );
    t.check(
        "no Ingress, ServiceMonitor or CRD: nothing is routed from outside by default",
        r.lacks("^kind: (Ingress|ServiceMonitor|CustomResourceDefinition)$"),
    );
    t.check(
        "no token, no registry: no registry block in the file, no registry port, no registry Service",
        r.lacks("^    registry:$|name: registry|aap-operator-registry"),
    );
    t.check(
        "no token: the pod mounts the file alone (no Secret volume)",
        pod.has(&["^      volumes:$", "name: aap-operator$"])
            && pod.lacks(&["secret:|configMap:.*run-pods"]),
    );
    t.check(
        "no token: ingress is closed, not open (ingress: [])",
        policy.has(&[r"^  ingress: \[\]$"]),
    );
    t.check(
        "the metrics Service is there",
        r.doc("Service", "aap-operator-metrics")
            .has(&["port: 9090"]),
    );
    Ok(())
}

/// The default agent image (AD-029).
fn default_agent_image(helm: &Helm, t: &mut Report) -> Result<()> {
    let r = helm.render(&[])?;
    t.check(
        "the default agent image is defaults.agentImage in the file, pinned by tag and digest",
        r.doc("ConfigMap", "aap-operator").has(&[
            r#"^      agentImage: "ghcr.io/vymalo/another-adam-rs/coder:[A-Za-z0-9._-]+@sha256:[0-9a-f]{64}"$"#,
        ]),
    );
    // Moving the one means moving, and proving, the other.
    let values = helm.read("values.yaml")?;
    let pin = values
        .lines()
        .find_map(|l| l.strip_prefix("defaultAgentImage:"))
        .and_then(|v| v.split_whitespace().next());
    let coder = helm.read("tests/e2e/coder.yaml")?;
    t.check(
        "the chart's default agent image is the coder image of tests/e2e/coder.yaml, tag and digest",
        pin.is_some_and(|pin| coder.contains(&format!("ref: {pin}"))),
    );
    t.check(
        "an empty defaultAgentImage renders no agentImage: the operator has no default",
        helm.render(&["defaultAgentImage="])?.lacks("agentImage"),
    );
    let other = format!(
        "ghcr.io/vymalo/another-adam-rs/coder:sha-aaaaaaa@sha256:{}",
        "a".repeat(64)
    );
    let r = helm.render(&[&format!("defaultAgentImage={other}")])?;
    t.check(
        "defaultAgentImage is defaults.agentImage",
        r.doc("ConfigMap", "aap-operator")
            .has(&[&format!("agentImage: \"{other}\"")]),
    );
    Ok(())
}

fn deployment(helm: &Helm, t: &mut Report) -> Result<()> {
    let r = helm.render(&[])?;
    let pod = r.doc("Deployment", "aap-operator");
    let config = r.doc("ConfigMap", "aap-operator");
    t.check("one replica", pod.has(&["^  replicas: 1$"]));
    t.check(
        "strategy Recreate (never two reconcilers at once)",
        pod.has(&["^    type: Recreate$"]),
    );
    t.check(
        "the image is a sha-<7 hex> tag of the operator package",
        pod.has(&[r#"image: "ghcr.io/vymalo/another-agentic-platform/operator:sha-[0-9a-f]{7}""#]),
    );
    t.check(
        "the container runs `run` on the configuration file, and the file is mounted read-only",
        pod.has(&[
            r"^          args: \[run, --config, /etc/aap-operator/config.yaml\]$",
            "name: config",
            "mountPath: /etc/aap-operator",
            "readOnly: true",
        ]),
    );
    t.check(
        "watch.namespaces is the one namespace the chart watches by default (the primary)",
        config.has(&[&format!("^        - \"{NAMESPACE}\"$")]),
    );
    t.check(
        "the file is the operator's ConfigMap, and the pod rolls with it (a checksum)",
        pod.has(&["checksum/config: [0-9a-f]{64}", "name: aap-operator$"]),
    );
    t.check(
        "no setting of the old environment is in the pod: POD_NAME (the downward API) and nothing else",
        pod.has(&["name: POD_NAME"])
            && r.lacks("(WATCH_NAMESPACE|AAP_|DEFAULT_AGENT_IMAGE|RUN_PODS_FILE|REGISTRY_|TOOL_PROBE|LEADER_ELECTION_|RETENTION_|CACHE_ALLOWED_CLAIMS|AGENT_MAX_ACCESS_TIER|AGENT_RUNTIME_CLASS|RUST_LOG)"),
    );
    t.check(
        "probes: /healthz twice (startup, liveness)",
        pod.count("path: /healthz") == 2,
    );
    t.check(
        "three probes on the named port health",
        pod.count("port: health") == 3,
    );
    for (what, pattern) in [
        (
            "POD_NAME is the pod's name (the reporting instance of Events)",
            "fieldPath: metadata.name",
        ),
        ("the readiness probe is /readyz", "path: /readyz"),
        ("health is 8081", "containerPort: 8081"),
        ("the pod is non-root, uid 65532", "runAsUser: 65532"),
        (
            "the pod has the RuntimeDefault seccomp profile",
            "type: RuntimeDefault",
        ),
        (
            "the container has no privilege escalation",
            "allowPrivilegeEscalation: false",
        ),
        (
            "the container's root filesystem is read-only",
            "readOnlyRootFilesystem: true",
        ),
        ("the container drops ALL capabilities", r"drop: \[ALL\]"),
        ("resources have defaults: a CPU request", "cpu: 50m"),
        (
            "the pod gets a service account token (its way in)",
            "automountServiceAccountToken: true",
        ),
    ] {
        t.check(what, pod.has(&[pattern]));
    }
    t.check(
        "no hostNetwork, hostPID, hostIPC, hostPath or privileged",
        r.lacks("(hostNetwork|hostPID|hostIPC|hostPath|privileged: true)"),
    );
    Ok(())
}

/// RBAC: what the READMEs of the crates list, and nothing else.
fn rights(helm: &Helm, t: &mut Report) -> Result<()> {
    let r = helm.render(&[])?;
    let role = r.doc("Role", "aap-operator");
    let binding = r.doc("RoleBinding", "aap-operator");
    let in_release = format!("namespace: {NAMESPACE}");
    t.check(
        "the Role has exactly the rules of the controller's, the runtime's and the store's READMEs (storeCnpg on by default)",
        rules_are(&r, &[&BASE_RULES, &CNPG_RULES]),
    );
    t.check(
        "the Role is in the release's namespace",
        role.has(&[&in_release]),
    );
    t.check("and so is its binding", binding.has(&[&in_release]));

    // The kinds themselves, not their status subresources.
    let rules = role.rules();
    let shared: Vec<_> = rules
        .iter()
        .filter(|r| {
            [
                "[modelendpoints,",
                "[modelendpoints]",
                "[toolproviders,",
                "[toolproviders]",
            ]
            .iter()
            .any(|k| r.contains(k))
        })
        .collect();
    t.check(
        "the shared kinds are read and never written: a rule for modelendpoints and toolproviders, with no patch, create, update or delete",
        !shared.is_empty()
            && !shared.iter().any(|r| ["patch", "create", "update", "delete", "*"].iter().any(|v| r.contains(v))),
    );
    let status: Vec<_> = rules
        .iter()
        .filter(|r| r.contains("modelendpoints/status") || r.contains("toolproviders/status"))
        .collect();
    t.check(
        "K2: the status of the shared kinds is patched and nothing more: one rule, the status of the two kinds and of those granted ahead, the verb patch alone",
        status == [SHARED_STATUS],
    );
    t.check(
        "no right on Secrets, none on a wildcard, none on a CustomResourceDefinition, a node or a namespace",
        role.lacks(&["secrets", r"\*", "customresourcedefinitions", "nodes", "namespaces"]),
    );
    t.check(
        "the binding is to the operator's own service account",
        binding.has(&["kind: ServiceAccount", "name: aap-operator$"]),
    );

    let r = helm.render(&["storeCnpgDatabases=true"])?;
    t.check(
        "storeCnpgDatabases on: the Role gains list, create, patch and delete on databases, and create and delete on Secrets, and no get, list or watch of a Secret",
        rules_are(
            &r,
            &[
                &BASE_RULES,
                &CNPG_RULES,
                &[
                    "[postgresql.cnpg.io] [databases] [list, create, patch, delete]",
                    "[\"\"] [secrets] [create, delete]",
                ],
            ],
        ),
    );
    t.check_or(
        "storeCnpgDatabases must be a boolean",
        helm.refused(
            "storeCnpgDatabases must be true or false",
            &["storeCnpgDatabases=yes"],
        )?,
    );
    t.check_or(
        "storeCnpgDatabases needs storeCnpg",
        helm.refused(
            "storeCnpgDatabases needs storeCnpg",
            &["storeCnpgDatabases=true", "storeCnpg=false"],
        )?,
    );
    let r = helm.render(&["storeCnpg=false"])?;
    t.check(
        "storeCnpg=false: no right on CloudNativePG",
        rules_are(&r, &[&BASE_RULES]),
    );
    t.check(
        "storeCnpg=false: no mention of CloudNativePG",
        r.lacks("cnpg"),
    );

    let r = helm.render(&[
        "serviceAccount.create=false",
        "serviceAccount.name=elsewhere",
    ])?;
    t.check(
        "serviceAccount.create=false: no ServiceAccount is made",
        r.lacks("^kind: ServiceAccount$"),
    );
    t.check(
        "serviceAccount.create=false: the binding names the given one",
        r.doc("RoleBinding", "aap-operator")
            .has(&["name: elsewhere$"]),
    );
    t.check(
        "serviceAccount.create=false: the pod runs as it",
        r.doc("Deployment", "aap-operator")
            .has(&["serviceAccountName: elsewhere"]),
    );
    Ok(())
}

/// K7: two replicas, a Lease, and a PodDisruptionBudget.
fn replicas(helm: &Helm, t: &mut Report) -> Result<()> {
    let r = helm.render(&["replicas=2"])?;
    t.check(
        "two replicas: a rolling update, one at a time",
        r.doc("Deployment", "aap-operator").has(&[
            "^  replicas: 2$",
            "type: RollingUpdate",
            "maxSurge: 1",
            "maxUnavailable: 0",
        ]),
    );
    t.check(
        "two replicas: a PodDisruptionBudget of one, on the operator's pods",
        r.doc("PodDisruptionBudget", "aap-operator")
            .has(&["maxUnavailable: 1"]),
    );
    t.check(
        "two replicas: the election's block, the lease in the primary namespace, the client-go timers",
        r.doc("ConfigMap", "aap-operator").has(&[
            "^    leaderElection:$",
            "^      enabled: true$",
            "^      name: \"aap-operator\"$",
            "^      namespace: \"another-agentic-system\"$",
            "^      leaseSecs: 15$",
            "^      renewSecs: 10$",
            "^      retrySecs: 2$",
        ]),
    );
    t.check(
        "two replicas: the Role holds the lease's verbs, get update narrowed to the lease and create, and no delete",
        rules_are(
            &r,
            &[
                &BASE_RULES,
                &CNPG_RULES,
                &[
                    "[coordination.k8s.io] [leases] [get, update]",
                    "[coordination.k8s.io] [leases] [create]",
                ],
            ],
        ),
    );
    let r = helm.render(&["replicas=2", TWO_TEAMS])?;
    let role = r.doc("Role", "aap-operator");
    let lease = r"resourceNames: \[aap-operator\]";
    // The part of the joined documents that starts at team-a and ends at team-b is the primary's Role.
    let primary: Vec<_> = role
        .0
        .lines()
        .skip_while(|l| *l != "  namespace: team-a")
        .take_while(|l| *l != "  namespace: team-b")
        .filter(|l| l.contains("resourceNames: [aap-operator]"))
        .collect();
    t.check(
        "two replicas and two namespaces: the lease rule is in the primary namespace only",
        role.count(lease) == 1 && role.namespaces() == ["team-a", "team-b"] && primary.len() == 1,
    );
    t.check(
        "one replica (the default): no PodDisruptionBudget and no lease rule",
        helm.render(&[])?
            .lacks("^kind: PodDisruptionBudget$|coordination.k8s.io"),
    );
    let r = helm.render(&["tests/leader.values.yaml"])?;
    t.check(
        "the leader election's values render two replicas and the PDB",
        r.doc("Deployment", "aap-operator")
            .has(&["^  replicas: 2$"])
            && r.doc("PodDisruptionBudget", "aap-operator")
                .has(&["maxUnavailable: 1"]),
    );
    t.check(
        "the leader election's values cap a pass at 4 s, below leaseSecs - renewSecs",
        r.doc("ConfigMap", "aap-operator")
            .has(&["^      timeoutSecs: 4$"]),
    );
    let r = helm.render(&["tests/e2e/leader.values.yaml"])?;
    t.check(
        "the leader election's end-to-end values render two replicas, the PDB and the lease in its namespace",
        r.doc("Deployment", "aap-operator").has(&["^  replicas: 2$"])
            && r.doc("ConfigMap", "aap-operator").has(&["^      namespace: \"aap-e2e-leader\"$"])
            && r.doc("PodDisruptionBudget", "aap-operator").has(&["maxUnavailable: 1"]),
    );
    Ok(())
}

/// The registry: only with a token.
fn registry(helm: &Helm, t: &mut Report) -> Result<()> {
    let r = helm.render(&["tests/secret.values.yaml"])?;
    let pod = r.doc("Deployment", "aap-operator");
    let config = r.doc("ConfigMap", "aap-operator");
    let binding = r.doc("RoleBinding", "aap-operator");
    let policy = r.doc("NetworkPolicy", "aap-operator");
    t.check(
        "a token Secret: the registry Service is ClusterIP on 8080",
        r.doc("Service", "aap-operator-registry")
            .has(&["type: ClusterIP", "port: 8080"]),
    );
    t.check(
        "a token Secret: the file names it, and it is mounted read-only from the Secret and the key named",
        config.has(&["^      token:$", "^        file: /var/run/secrets/aap/registry/token$"])
            && pod.has(&[
                "secretName: aap-registry-token",
                "key: bearer",
                "readOnly: true",
                "path: token",
                "mountPath: /var/run/secrets/aap/registry",
            ]),
    );
    t.check(
        "a token Secret: the file is readable by the group only (0440), and the pod has that group",
        pod.has(&["defaultMode: 288", "fsGroup: 65532"]),
    );
    t.check(
        "the token is never an environment variable",
        r.lacks("REGISTRY_TOKEN"),
    );
    t.check(
        "registry.publicUrl is the file's publicUrl",
        config.has(&["^      publicUrl: \"https://registry.example.com/registry/v1/agents\"$"]),
    );
    t.check(
        "watch.namespaces follows watchNamespace, quoted",
        config.has(&["^        - \"agents\"$"]),
    );
    t.check(
        "the Role and the binding are in the watched namespace",
        r.doc("Role", "aap-operator").has(&["namespace: agents"])
            && binding.has(&["namespace: agents"]),
    );
    let subject = format!("namespace: {NAMESPACE}");
    t.check(
        "the subject stays the release's service account",
        binding
            .0
            .lines()
            .skip_while(|l| !l.contains("kind: ServiceAccount"))
            .take(4)
            .any(|l| l.contains(&subject)),
    );
    t.check(
        "tuning keys are the reconcile block of the file",
        config.has(&[
            "^      concurrency: 8$",
            "^      resyncSecs: 600$",
            "^      resyncPendingSecs: 10$",
        ]),
    );
    t.check(
        "imagePullSecrets are passed on",
        pod.has(&["name: ghcr-pull"]),
    );
    t.check(
        "the NetworkPolicy has Ingress and Egress, and ingress is the registry's peers and the scrapers, on their ports",
        policy.has(&["^    - Ingress$", "^    - Egress$", "port: 8080", "port: 9090"]),
    );
    t.check("ingress has two rules", policy.count("^    - from:$") == 2);
    t.check(
        "egress is the API server's port only, to the address given",
        policy.has(&["port: 6443", "cidr: 10.0.0.10/32"]) && policy.lacks(&["port: 443$"]),
    );

    let r = helm.render(&[
        "registry.tokenSecret.name=t",
        "networkPolicy.registry.allowFrom[0].podSelector.matchLabels.a=b",
    ])?;
    let policy = r.doc("NetworkPolicy", "aap-operator");
    t.check(
        "egress, by default, is 443 and 6443, to any address",
        policy.has(&["port: 443$", "port: 6443$"]) && policy.lacks(&["ipBlock"]),
    );
    let r = helm.render(&["registry.tokenSecret.name=t", "networkPolicy.enabled=false"])?;
    t.check(
        "networkPolicy.enabled=false: no NetworkPolicy, and then a registry needs no allowFrom",
        r.lacks("^kind: NetworkPolicy$"),
    );
    Ok(())
}

/// K6a and K6b: several namespaces, one Role and one RoleBinding in each, never a ClusterRole.
fn namespaces(helm: &Helm, t: &mut Report) -> Result<()> {
    let teams = ["team-a", "team-b"];
    let r = helm.render(&[TWO_TEAMS])?;
    let role = r.doc("Role", "aap-operator");
    let binding = r.doc("RoleBinding", "aap-operator");
    t.check(
        "watchNamespaces: one Role and one RoleBinding per namespace, the same rules, the binding to the release's service account, and no ClusterRole",
        role.count("^kind: Role$") == 2
            && binding.count("^kind: RoleBinding$") == 2
            && role.rules() == [&BASE_RULES[..], &CNPG_RULES, &BASE_RULES, &CNPG_RULES].concat()
            && role.namespaces() == teams
            && binding.namespaces() == teams
            && binding.has(&["namespace: another-agentic-system"])
            && watched(&r) == ["\"team-a\"", "\"team-b\""]
            && r.lacks("^kind: ClusterRole(Binding)?$"),
    );

    let r = helm.render(&["tests/api.values.yaml", "watchNamespace=null", TWO_TEAMS])?;
    t.check(
        "watchNamespaces with the API on: the API keeps its one namespace (the first) for its Role, its binding and defaults.namespace",
        r.doc("Role", "aap-operator-api").namespaces() == ["team-a"]
            && r.doc("RoleBinding", "aap-operator-api").namespaces() == ["team-a"]
            && r.doc("ConfigMap", "aap-operator-api").has(&["^      namespace: team-a$"]),
    );

    let r = helm.render(&["runPods.enabled=true", TWO_TEAMS])?;
    let guard = r.doc(
        "ValidatingAdmissionPolicyBinding",
        "aap-operator-team-a-run-pods",
    );
    let selector = guard.block("    namespaceSelector:");
    let mut guarded: Vec<_> = selector
        .iter()
        .filter_map(|l| l.strip_prefix("            - "))
        .collect();
    guarded.sort_unstable();
    let role = r.doc("Role", "aap-operator");
    let config = r.doc("ConfigMap", "aap-operator");
    t.check(
        "watchNamespaces with run pods on: the Role of run pods in each namespace, the operator's bind in each, the binding over both, and the settings once in the release",
        r.doc("Role", RUN_PODS).namespaces() == teams
            && role.count(r"resourceNames: \[aap-operator-run-pods\]") == 2
            && role.namespaces() == teams
            && guarded == teams
            && !selector.iter().any(|l| l.contains("matchLabels"))
            && config.count("^    runPods:$") == 1
            && config.namespaces() == [NAMESPACE]
            && r.doc("PriorityClass", "aap-operator-team-a-run").has(&["kind: PriorityClass"]),
    );

    t.check(
        "watchNamespaces: null is no list, the release's namespace",
        helm.render(&["watchNamespaces=null"])?
            .doc("Role", "aap-operator")
            .namespaces()
            == [NAMESPACE],
    );

    // YAML 1.1 reads `on` as a boolean and `2024` as a number, and the API server refuses both as a name.
    let r = helm.render_in("on", &[r#"json:watchNamespaces=["on","2024","agents"]"#])?;
    let alone = helm.render_in("on", &[r#"json:watchNamespaces=["on"]"#])?;
    t.check(
        "namespaces that YAML would read as a boolean or a number are quoted (on, 2024), and a plain one is not",
        r.doc("Role", "aap-operator").namespaces() == ["\"2024\"", "\"on\"", "agents"]
            && r.doc("RoleBinding", "aap-operator").has(&["^    namespace: \"on\"$"])
            && watched(&r) == ["\"on\"", "\"2024\"", "\"agents\""]
            && watched(&alone) == ["\"on\""],
    );

    let r = helm.render_in(
        "aap-e2e-ns-ops",
        &[
            "tests/e2e/namespaces.values.yaml",
            r#"json:watchNamespaces=["aap-e2e-ns-a","aap-e2e-ns-b"]"#,
        ],
    )?;
    t.check(
        "K6b: the end-to-end's values watch both namespaces, make the Role and RoleBinding in each and none in the release's, and mount the token Secret",
        watched(&r) == ["\"aap-e2e-ns-a\"", "\"aap-e2e-ns-b\""]
            && r.doc("Role", "aap-operator").namespaces() == ["aap-e2e-ns-a", "aap-e2e-ns-b"]
            && r.doc("RoleBinding", "aap-operator").has(&["namespace: aap-e2e-ns-ops"])
            && r.doc("NetworkPolicy", "aap-operator").has(&["aap-e2e/registry-reader: \"true\""])
            && r.doc("Deployment", "aap-operator").has(&["secretName: e2e-registry-token", "key: token"]),
    );
    Ok(())
}

fn namespaces_refused(helm: &Helm, t: &mut Report) -> Result<()> {
    let long = format!("json:watchNamespaces=[\"{}\"]", "a".repeat(64));
    let not_a_list = "watchNamespaces must be a list of namespace names";
    let cases: [(&str, &str, &[&str]); 9] = [
        (
            "watchNamespaces and watchNamespace together",
            "watchNamespace and watchNamespaces are both set",
            &["watchNamespace=one", r#"json:watchNamespaces=["two"]"#],
        ),
        (
            "watchNamespaces that is one name",
            not_a_list,
            &["watchNamespaces=one"],
        ),
        (
            "watchNamespaces that is a map, by name even with run pods on (not a raw index error)",
            not_a_list,
            &["runPods.enabled=true", "watchNamespaces.foo=bar"],
        ),
        (
            "watchNamespaces: 0, which is a value and not an absent one",
            not_a_list,
            &["watchNamespaces=0"],
        ),
        (
            "watchNamespace: 0, which is a value and not an absent one",
            "watchNamespace must be one namespace name",
            &["watchNamespace=0"],
        ),
        (
            "watchNamespaces: a bad name",
            "watchNamespaces: \"Bad_Name\" is not a namespace name",
            &[r#"json:watchNamespaces=["Bad_Name"]"#],
        ),
        (
            "watchNamespaces: a number, which is not a namespace",
            "watchNamespaces: \"1\" is not a namespace name",
            &["json:watchNamespaces=[1]"],
        ),
        (
            "watchNamespaces: a namespace twice",
            "watchNamespaces names a namespace twice",
            &[r#"json:watchNamespaces=["one","one"]"#],
        ),
        (
            "watchNamespaces: a name longer than 63 characters",
            "is not a namespace name",
            &[&long],
        ),
    ];
    for (what, message, values) in cases {
        t.check_or(&format!("refused: {what}"), helm.refused(message, values)?);
    }
    Ok(())
}
