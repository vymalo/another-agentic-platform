//! Run pods (`runPods.enabled`, slice D15a): off by default, and then not a trace; on, exactly these rights and this guard.

use anyhow::Result;

use crate::util::Cmd;

use super::cases;
use super::helm::{Doc, Helm, NAMESPACE, Render};
use super::operator::{BASE_RULES, CNPG_RULES, rules_are};
use super::run_pods_values::{ALONE, CASES};
use super::{API, Report};

const VALUES: &str = "tests/runpods.values.yaml";
const POLICY: &str = "aap-operator-agents-run-pods";
const ROLE: &str = "aap-operator-run-pods";
const HOST_ACCESS: &str = "(hostNetwork|hostPID|hostIPC|hostPath|privileged: true)";

/// What the operator's Role gains, and nothing else. It holds the right to BIND the Role of run pods, by name, and no right of its own to
/// make a pod or exec (Kubernetes would require them of it to make a Role that carries them: the escalation check).
const RULES: [&str; 4] = [
    "[\"\"] [serviceaccounts, resourcequotas] [get, list, patch, create, delete]",
    "[rbac.authorization.k8s.io] [rolebindings] [get, list, patch, create, delete]",
    "[rbac.authorization.k8s.io] [roles] [bind]",
    "[\"\"] [pods] [delete]",
];

/// The rules of the admission policy, one document each, in their order.
/// What a render with run pods off does not have, anywhere.
pub const GONE: &str = "run-pods|runPods|PriorityClass|ValidatingAdmissionPolicy|runPodSizeClasses|serviceaccounts|resourcequotas|rolebindings|egressProxy|adam-egress|gitSandbox|adam-git-sandbox|GIT_SANDBOX";

fn rules(render: &Render) -> Vec<Doc> {
    render
        .doc("ValidatingAdmissionPolicy", POLICY)
        .items("  validations:")
}

/// The operator's own file, where the settings of run pods are.
fn settings(render: &Render) -> Doc {
    render.doc("ConfigMap", "aap-operator")
}

pub fn run(helm: &Helm, report: &mut Report) -> Result<()> {
    off(helm, report)?;
    let on = helm.render(&[VALUES])?;
    objects(&on, report);
    rights(&on, report);
    file(&on, report);
    policy(&on, report)?;
    binding(&on, report);
    node_types(helm, &on, report)?;
    node_type_lengths(helm, report)?;
    repository_images(helm, &on, report)?;
    runtime_class(helm, report)?;
    other_values(helm, report)?;
    cases::run(
        helm,
        report,
        "aap-operator",
        &["runPods.enabled=true"],
        CASES,
    )?;
    cases::run(helm, report, "aap-operator", &[], ALONE)
}

fn off(helm: &Helm, t: &mut Report) -> Result<()> {
    // An object, a variable, a right, a mount, a key of the API's file.
    for (what, values) in [
        ("the default", &[][..]),
        ("netcup", &["examples/netcup.values.yaml"]),
        ("secret.values.yaml", &["tests/secret.values.yaml"]),
        ("the API on, which is told no size class", &[API]),
        (
            "their values are not checked, whatever they say",
            &[
                "runPods.enabled=false",
                "runPods.image.digest=not-a-digest",
                "runPods.bogus=1",
                "runPodClasses.standard.limits=null",
            ],
        ),
    ] {
        t.check(
            &format!("run pods off ({what}): nothing of them is rendered, in any object"),
            helm.render(values)?.lacks(GONE),
        );
    }
    let r = helm.render(&[])?;
    t.check(
        "a RuntimeClass named nowhere: no agentRuntimeClass and no runtimeClassName in any object",
        r.lacks("agentRuntimeClass|runtimeClassName|RuntimeClass"),
    );
    Ok(())
}

fn objects(r: &Render, t: &mut Report) {
    t.check(
        "run pods on: the settings, the Role, the PriorityClass, the admission policy and its binding",
        settings(r).has(&["namespace: another-agentic-system", "^    runPods:$"])
            && r.doc("Role", ROLE).namespaces() == ["agents"]
            && r.doc("PriorityClass", "aap-operator-agents-run").exists()
            && r.doc("ValidatingAdmissionPolicy", POLICY).exists()
            && r.doc("ValidatingAdmissionPolicyBinding", POLICY).exists(),
    );
    let mut cluster: Vec<_> =
        r.0.lines()
            .filter_map(|l| l.strip_prefix("kind: "))
            .filter(|kind| {
                [
                    "PriorityClass",
                    "ValidatingAdmissionPolicy",
                    "ValidatingAdmissionPolicyBinding",
                    "ClusterRole",
                    "ClusterRoleBinding",
                    "CustomResourceDefinition",
                    "Namespace",
                    "Node",
                ]
                .contains(kind)
            })
            .collect();
    cluster.sort_unstable();
    t.check(
        "run pods on: the cluster-scoped objects are the PriorityClass and the policy with its binding, no ClusterRole, no Namespace",
        cluster == ["PriorityClass", "ValidatingAdmissionPolicy", "ValidatingAdmissionPolicyBinding"],
    );
    // The host access is checked on the workloads: the admission policy names hostNetwork, hostPID and hostIPC to forbid them.
    t.check(
        "run pods on: no Secret object, no token-looking value, no ClusterRole, no host access in a workload",
        r.lacks("^kind: Secret$")
            && r.lacks("(ghp_|github_pat_|gho_|sk-[A-Za-z0-9]{8}|-----BEGIN|AKIA[0-9A-Z]{16}|xox[bp]-|eyJ[A-Za-z0-9_-]{20})")
            && r.lacks("^kind: Cluster(Role|RoleBinding)$")
            && r.doc("Deployment", "aap-operator").lacks(&[HOST_ACCESS])
            && r.doc("Deployment", "aap-operator-api").lacks(&[HOST_ACCESS]),
    );
    t.check(
        "run pods on: the PriorityClass has value 0, never preempts and is not the cluster's default",
        r.doc("PriorityClass", "aap-operator-agents-run").has(&[
            "^value: 0$",
            "^preemptionPolicy: Never$",
            "^globalDefault: false$",
        ]),
    );
    t.check(
        "run pods on: the chart renders no object of the egress proxy (the operator makes one per agent)",
        r.lacks("adam-egress|[a-z]-egress"),
    );
    t.check(
        "run pods on: the chart renders no object of the git sandbox (the operator puts it in the coder's pod)",
        r.lacks("adam-git|git-sandbox|kube-api-access"),
    );
}

fn rights(r: &Render, t: &mut Report) {
    let role = r.doc("Role", "aap-operator");
    t.check(
        "run pods on: the operator's Role is the base rules, then exactly the run pods rules, then CloudNativePG's",
        rules_are(r, &[&BASE_RULES, &RULES, &CNPG_RULES]),
    );
    t.check(
        "run pods on: the right on roles is bind, on the one Role of run pods by name (and on no other)",
        role.has(&[
            r"resources: \[roles\]",
            r"verbs: \[bind\]",
            r"resourceNames: \[aap-operator-run-pods\]",
        ]) && role.count("resourceNames:") == 1,
    );
    // The rules only: a comment may say what the Role cannot do.
    let rules = role.rules();
    let grants = |on: &str, words: &[&str]| {
        rules
            .iter()
            .any(|r| r.contains(on) && words.iter().any(|w| r.contains(w)))
    };
    t.check(
        "run pods on: the operator holds no right to make a pod, exec, read a Secret or write a Role",
        !rules.is_empty()
            && !grants(
                "",
                &["escalate", "impersonate", "pods/", "secrets", "*", "clusterroles", "nodes", "namespaces"],
            )
            && !grants("[\"\"] [pods] ", &["create", "patch", "update", "exec"])
            && !grants("roles]", &["create", "patch", "update", "delete", "escalate"]),
    );
    t.check(
        "run pods on: the Role of run pods is the coder chart's: pods create delete get list watch, pods/exec create get, and nothing else",
        r.doc("Role", ROLE).rules()
            == [
                r#"[""] ["pods"] ["create", "delete", "get", "list", "watch"]"#,
                r#"[""] ["pods/exec"] ["create", "get"]"#,
            ],
    );
    let bindings = r.kind("RoleBinding");
    t.check(
        "run pods on: no RoleBinding of the Role of run pods is rendered: the operator makes one per agent",
        !bindings.is_empty() && bindings.iter().all(|b| b.lacks(&["name: aap-operator-run-pods$"])),
    );
}

/// The settings are the file's `runPods` block, read once at start: a change to it is a new pod (the file's checksum).
fn file(r: &Render, t: &mut Report) {
    let file = settings(r);
    let pod = r.doc("Deployment", "aap-operator");
    t.check(
        "run pods on: the settings are the file's runPods block, and the pod rolls with the file (a checksum)",
        file.has(&["^    runPods:$"])
            && pod.has(&[
                r"^          args: \[run, --config, /etc/aap-operator/config.yaml\]$",
                "checksum/config: [0-9a-f]{64}",
            ])
            && pod.lacks(&["RUN_PODS_FILE|run-pods/settings"]),
    );
    t.check(
        "run pods on: the operator's pod is as locked down as before (non-root, read-only root, no capability)",
        pod.has(&[
            "runAsUser: 65532",
            "readOnlyRootFilesystem: true",
            r"drop: \[ALL\]",
            "allowPrivilegeEscalation: false",
        ]),
    );
    t.check(
        "run pods on: the settings hold the names of the PriorityClass and the Role, the classes (large and standard), the quota, the CIDR and the variable",
        file.has(&[
            "^      priorityClass: aap-operator-agents-run$",
            "^      role: aap-operator-run-pods$",
            "^        large:$",
            "^        standard:$",
            "^        limitsMemory: 16Gi$",
            "^        pods: 6$",
            "^        - 10.42.0.0/16$",
            "RUSTFLAGS: -C debuginfo=0",
        ]),
    );
    let image = file.part("      image:");
    t.check(
        "run pods on: the run image is pinned by tag and digest, and the tag is not latest",
        image.has(&[
            "repository: ghcr.io/vymalo/another-agentic-images/workspace$",
            "tag: [0-9A-Za-z._-]+$",
            "digest: sha256:[0-9a-f]{64}$",
        ]) && image.lacks(&["tag: latest$"]),
    );
    t.check(
        "run pods on: the default class carries the CPU limit (2) and both ephemeral-storage values, and the render shows them in the settings",
        file.has(&["ephemeral-storage: 1Gi", "ephemeral-storage: 4Gi", r#"cpu: "?2"?$"#]),
    );
    proxy_and_sandbox(&file, t);
    // The data only: the comment above the object says there is none.
    let data = file
        .0
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect::<String>()
        .to_lowercase();
    t.check(
        "run pods on: the settings are a ConfigMap and hold no secret, no token and not the model key",
        !data.is_empty()
            && !["secret", "token", "password", "model_api_key", "apikey"]
                .iter()
                .any(|word| data.contains(word)),
    );
    let api = r.doc("ConfigMap", "aap-operator-api");
    let classes = "\n      runPodSizeClasses:\n      - large\n      - standard\n";
    t.check(
        "run pods on, the API on: the API's file lists the size classes, large then standard, and no other",
        api.says(&[classes]) && !api.says(&[&format!("{classes}      - ")]),
    );
}

/// The settings of the egress proxy (D15c) and of the git sandbox (D15d): the coder chart's defaults with what the values of this render
/// add. The objects themselves are the operator's, one per agent.
fn proxy_and_sandbox(file: &Doc, t: &mut Report) {
    t.check(
        "run pods on: the settings hold the egress proxy: the coder chart's allow-list, the extra host, the names that bypass it, three replicas, two ports and the resources",
        file.has(&[
            "^      egressProxy:$",
            "^        - registry.npmjs.org$",
            "^        - pypi.org$",
            "^        - files.pythonhosted.org$",
            "^        - crates.io$",
            "^        - index.crates.io$",
            "^        - static.crates.io$",
            "^        - proxy.golang.org$",
            "^        - sum.golang.org$",
            "^        - github.com$",
            "^        - codeload.github.com$",
            "^        - objects.githubusercontent.com$",
            "^        - release-assets.githubusercontent.com$",
            "^        - pub.dev$",
            "^        extraAllow:$",
            "^        - artifacts.example.com$",
            "^        extraNoProxy:$",
            "^        - models.internal$",
            "^        replicas: 3$",
            "^        - 443$",
            "^        - 8443$",
            "cpu: 25m",
            "memory: 32Mi",
            "memory: 256Mi",
        ]) && file.lacks(&["storage.googleapis.com"]),
    );
    let sandbox: Vec<_> = file
        .block("      gitSandbox:")
        .into_iter()
        .map(str::trim)
        .collect();
    t.check_or(
        "run pods on: the settings hold the git sandbox: its resources (the memory limit of this render, the coder chart's requests), the size of its /tmp and the number of commands, and no switch",
        if sandbox
            == [
                "maxCommands: 32",
                "resources:",
                "limits:",
                "memory: 2Gi",
                "requests:",
                "cpu: 100m",
                "memory: 128Mi",
                "tmpSize: 128Mi",
            ]
        {
            Ok(())
        } else {
            Err(format!("{sandbox:?}"))
        },
    );
}

/// The parameters of an agent select the pods the policy judges; a deleted parameter is not a denial, and the cost is in the README.
fn policy(r: &Render, t: &mut Report) -> Result<()> {
    let policy = r.doc("ValidatingAdmissionPolicy", POLICY);
    let rules = rules(r);
    t.check(
        "run pods on: the policy fails closed, takes a ConfigMap of parameters, and judges the pods CREATED by the account its parameters name",
        policy.has(&[
            "failurePolicy: Fail",
            "paramKind:",
            "kind: ConfigMap",
            r#"operations: \["CREATE"\]"#,
            r#"resources: \["pods"\]"#,
            "request.userInfo.username == params.data.serviceAccount",
        ]),
    );
    t.check(
        "run pods on: the policy has twelve rules (the coder chart's eleven, ADR 0038's pull-secret rule and adam-rs#967's subPath rule among them, and AD-061's limits rule)",
        rules.len() == 12,
    );
    t.check(
        "run pods on (AD-061): the limits rule asks of every container, the init containers included, a memory, a CPU and an ephemeral-storage limit",
        policy.says(&[r#"expression: "object.spec.containers + (has(object.spec.initContainers) ? object.spec.initContainers : [])""#])
            && rules.iter().any(|rule| {
                rule.says(&[
                    "variables.containers.all(c, has(c.resources) && has(c.resources.limits)",
                    "'memory' in c.resources.limits",
                    "'cpu' in c.resources.limits",
                    "'ephemeral-storage' in c.resources.limits)",
                ])
            }),
    );
    // Every rule the admission test (run-pods-admission.sh) expects a message of.
    for message in [
        "a run pod carries the labels",
        "a run pod has the priority class",
        "a run pod uses only the images",
        "a run pod mounts only emptyDir volumes and the ",
        "a run pod references no Secret a container can read",
        "a run pod names no pull secret",
        "a run pod is not privileged",
        "allowPrivilegeEscalation: false on every container",
        "a run pod does not run as root",
        "a run pod uses its own network, PID and IPC namespaces",
        "a run pod sets automountServiceAccountToken: false",
        "a run pod sets limits.memory, limits.cpu and limits.ephemeral-storage on every container",
    ] {
        t.check(
            &format!("run pods on: a rule of the policy says: {message}"),
            rules.iter().any(|rule| rule.says(&[message])),
        );
    }
    t.check(
        "run pods on: the claims rule admits the claims of the parameter 'claims' (the work volume's and the package cache's) and no other, and for parameters written before K1 (no 'claims') the work claim alone",
        rules.iter().any(|rule| {
            rule.says(&[
                "claimName in (has(params.data.claims) ? params.data.claims.split(",
                ": [params.data.claim])",
                "'claims ' : 'claim '",
            ])
        }) && !policy.says(&["claimName == params.data.claim"]),
    );
    let (code, _, err) = Cmd::new("sh")
        .args(["-n", "deploy/operator/tests/run-pods-admission.sh"])
        .capture()?;
    t.check_or(
        "the admission test is a shell script sh can read",
        if code == 0 { Ok(()) } else { Err(err) },
    );
    Ok(())
}

fn binding(r: &Render, t: &mut Report) {
    let binding = r.doc("ValidatingAdmissionPolicyBinding", POLICY);
    t.check(
        "run pods on: the binding denies, selects the parameters by their label and lets a namespace without parameters alone",
        binding.has(&[
            "policyName: aap-operator-agents-run-pods",
            r#"validationActions: \["Deny"\]"#,
            r#"agents.vymalo.com/run-pods-policy: "true""#,
            "parameterNotFoundAction: Allow",
        ]) && binding.lacks(&["Audit|Warn", "parameterNotFoundAction: Deny"]),
    );
    // The selector alone: the parameter's own selector is a matchLabels block too.
    let namespaces: Vec<_> = binding
        .block("    namespaceSelector:")
        .into_iter()
        .map(str::trim)
        .collect();
    t.check_or(
        "run pods on: the binding covers the watched namespace only: a matchExpressions list on the name label, with no matchLabels beside it (the two would be ANDed)",
        if namespaces
            == [
                "matchExpressions:",
                "- key: kubernetes.io/metadata.name",
                "operator: In",
                "values:",
                "- agents",
            ]
            && binding.count("kubernetes.io/metadata.name") == 1
        {
            Ok(())
        } else {
            Err(format!("{namespaces:?}"))
        },
    );
}

/// ANR-660 (AD-066): node types for run pods, empty by default and then not a trace.
fn node_types(helm: &Helm, off: &Render, t: &mut Report) -> Result<()> {
    t.check(
        "no node type named: not a trace of nodeType in the settings or the policy",
        off.lacks("nodeType|nodeTypeKey|nodeTypeAdmitted|admittedNodeTypes"),
    );
    let r = helm.render(&[
        VALUES,
        "runPods.nodeType.labelKey=example.com/node-type",
        "runPods.nodeType.admitted={a,b}",
    ])?;
    let policy = r.doc("ValidatingAdmissionPolicy", POLICY);
    let rules = rules(&r);
    let last = rules.last();
    t.check(
        "nodeType named: the settings carry the key and the values",
        settings(&r).has(&[
            "^      nodeType:$",
            "^        labelKey: example.com/node-type$",
            "^        - a$",
            "^        - b$",
        ]),
    );
    t.check(
        "nodeType named: the policy has thirteen rules, and the node-type rule is the last, after the limits rule (AD-061), so the others keep their places",
        rules.len() == 13
            && last.is_some_and(|rule| {
                rule.says(&[
                    r#"- expression: "!has(object.spec.nodeName) && "#,
                    "variables.nodeTypeKey",
                    "e.operator == 'In'",
                    "a run pod is pinned to the node types",
                ]) && !rule.says(&["c.resources.limits"])
            }),
    );
    let message = last
        .and_then(|rule| rule.0.lines().find(|l| l.contains("messageExpression")))
        .unwrap_or_default();
    t.check(
        "nodeType named: the refusal says the key and the admitted values and quotes nothing of the pod",
        message.contains("variables.admittedNodeTypes.join")
            && message.contains("variables.nodeTypeKey")
            && !message.contains("object.")
            && !message.contains("request."),
    );
    // S2: parameters with no nodeTypeKey (an operator older than the rule) are judged by the chart's own key and values, not waved
    // through: the rule has no `!has(params.data.nodeTypeKey) ||` way out, and both variables fall back to the values.
    t.check(
        "nodeType named: the policy falls back to the chart's key and values when an agent's parameters have none, and the rule has no way out for them",
        policy.says(&[
            "name: admittedNodeTypes",
            "has(params.data.nodeTypeKey) ? params.data.nodeTypeKey : 'example.com/node-type'",
            r"params.data.nodeTypeAdmitted.split('\\n') : ['a', 'b']",
        ]) && !policy.says(&["!has(params.data.nodeTypeKey)"]),
    );
    Ok(())
}

/// The lengths of is_label_key (crates/domain/src/run_pods.rs): a prefix of at most 253, a name of at most 63. Each refusal is paired
/// with the accepted edge, so a bound that is too tight fails too.
fn node_type_lengths(helm: &Helm, t: &mut Report) -> Result<()> {
    let key = |prefix: usize, name: usize| {
        let slash = if prefix > 0 { "/" } else { "" };
        format!("{}{slash}{}", "a".repeat(prefix), "b".repeat(name))
    };
    for (what, limit, build, says) in [
        (
            "a nodeType key whose prefix",
            253,
            (&|n| (key(n, 9), "a".to_string())) as &dyn Fn(usize) -> (String, String),
            "is too long",
        ),
        (
            "a nodeType key whose name",
            63,
            &|n| (key(11, n), "a".to_string()),
            "is too long",
        ),
        (
            "a nodeType key with no prefix whose name",
            63,
            &|n| (key(0, n), "a".to_string()),
            "is too long",
        ),
        (
            "a nodeType value that",
            63,
            &|n| (key(11, 9), key(0, n)),
            "is not a label value",
        ),
    ] {
        let values = |n| {
            let (key, value) = build(n);
            [
                "runPods.enabled=true".to_string(),
                format!("runPods.nodeType.labelKey={key}"),
                format!("runPods.nodeType.admitted={{{value}}}"),
            ]
        };
        let longest = values(limit);
        let longest = longest.each_ref().map(String::as_str);
        t.check_or(
            &format!("{what} is {limit} characters renders"),
            helm.template(helm.chart(), NAMESPACE, &longest, &[])?
                .map(|_| ()),
        );
        let longer = values(limit + 1);
        t.check_or(
            &format!("refused: {what} is {} characters", limit + 1),
            helm.refused(says, &longer.each_ref().map(String::as_str))?,
        );
    }
    Ok(())
}

/// ADR 0052 (adam-rs): the image prefixes a repository may name for its run pod, empty by default and then not a trace.
fn repository_images(helm: &Helm, off: &Render, t: &mut Report) -> Result<()> {
    t.check(
        "no repository image prefix named: not a trace of repositoryImages in the settings or the policy",
        off.lacks("repositoryImages|allowedPrefixes|startsWith|repository prefixes|RUN_POD_REPOSITORY_IMAGES"),
    );
    let r = helm.render(&[
        VALUES,
        "runPods.repositoryImages.allowedPrefixes={ghcr.io/acme/, registry.example:5000/team/tool:,ghcr.io/acme/}",
    ])?;
    let file = settings(&r);
    // The operator sets RUN_POD_REPOSITORY_IMAGES from them.
    t.check(
        "repository image prefixes named: the settings carry them trimmed and once each",
        file.has(&[
            "^      repositoryImages:$",
            "^        allowedPrefixes:$",
            r"^        - '?registry\.example:5000/team/tool:'?$",
        ]) && file.count("^        - ghcr.io/acme/$") == 1,
    );
    let rules = rules(&r);
    t.check(
        "repository image prefixes named: the images rule admits by the exact list first, and the run container alone under the prefixes; its message names them",
        rules.get(2).is_some_and(|rule| {
            rule.says(&[
                "variables.containers.all(c, c.image in params.data.images.split(",
                ") || (c.name == 'run' && (c.image.startsWith('ghcr.io/acme/') || c.image.startsWith('registry.example:5000/team/tool:'))))",
                "a run pod uses only the images the chart allows, or (the run container alone) an image under one of the repository prefixes ghcr.io/acme/,registry.example:5000/team/tool:",
            ])
        }),
    );
    // The parity test compares the rules one by one.
    t.check(
        "repository image prefixes named: the images rule keeps its place, after the priority class and before the claims, and the number of rules is unmoved",
        rules.len() == 12
            && rules[1].says(&["priorityClassName"])
            && rules[3].says(&["claimName"]),
    );
    let policy = r.doc("ValidatingAdmissionPolicy", POLICY);
    t.check(
        "repository image prefixes named: no other rule admits by a prefix, and nothing else of the policy names one",
        policy.count("startsWith") == 1 && policy.count("ghcr.io/acme/") == 2,
    );
    Ok(())
}

/// K14a and ANR-402 (AD-052): a RuntimeClass for run pods and for the agents' own pods. The class is never an object of the chart: the
/// administrator makes it.
fn runtime_class(helm: &Helm, t: &mut Report) -> Result<()> {
    let agents = "agent.runtimeClassName=gvisor";
    let runs = "runPods.runtimeClassName=gvisor";
    let large = "runPodClasses.large.runtimeClassName=gvisor-large";
    let r = helm.render(&[agents])?;
    t.check(
        "agent.runtimeClassName: the file gets agentRuntimeClass, and no run pods object appears",
        settings(&r).has(&[r#"^      agentRuntimeClass: "gvisor"$"#])
            && r.lacks("^    runPods:$|^kind: (PriorityClass|ValidatingAdmissionPolicy)$"),
    );

    let r = helm.render(&[VALUES, runs, agents])?;
    let policy = r.doc("ValidatingAdmissionPolicy", POLICY);
    t.check(
        "runPods.runtimeClassName: the settings name the class, the policy has thirteen rules and requires it",
        settings(&r).has(&[
            "^      runtimeClassName: gvisor$",
            r#"^      agentRuntimeClass: "gvisor"$"#,
        ]) && rules(&r).len() == 13
            && policy.says(&[
                "variables.runtimeClass",
                "object.spec.runtimeClassName == variables.runtimeClass",
                "a run pod runs under the RuntimeClass",
            ]),
    );
    t.check(
        "the class is never an object: the chart renders no RuntimeClass, as the administrator makes it",
        r.lacks("^kind: RuntimeClass$"),
    );

    let r = helm.render(&[VALUES, large])?;
    let policy = r.doc("ValidatingAdmissionPolicy", POLICY);
    let file = settings(&r);
    t.check(
        "runPodClasses.<name>.runtimeClassName alone: the settings carry it under the class, the deployment's key is absent, and the policy judges only a pod whose parameters name a class",
        file.has(&["^          runtimeClassName: gvisor-large$"])
            && file.lacks(&["^      runtimeClassName:"])
            && rules(&r).len() == 13
            && policy.says(&[
                "has(params.data.runtimeClassName) ? params.data.runtimeClassName : ''",
                "variables.runtimeClass == '' || (has(object.spec.runtimeClassName)",
                "its size class sandboxes run pods",
            ]),
    );

    let r = helm.render(&[VALUES, runs, large])?;
    let policy = r.doc("ValidatingAdmissionPolicy", POLICY);
    t.check(
        "a class's runtimeClassName beside the deployment's: both are in the settings, the policy's fallback is the deployment's and the rule stays strict",
        settings(&r).has(&[
            "^      runtimeClassName: gvisor$",
            "^          runtimeClassName: gvisor-large$",
        ]) && policy.says(&[
            ": 'gvisor'",
            "object.spec.runtimeClassName == variables.runtimeClass",
        ]) && !policy.says(&["variables.runtimeClass == ''"]),
    );
    Ok(())
}

fn other_values(helm: &Helm, t: &mut Report) -> Result<()> {
    let r = helm.render(&[VALUES, "runPods.priorityClassName=managed-elsewhere"])?;
    t.check(
        "runPods.priorityClassName: the chart renders no PriorityClass, and the settings name the one given",
        r.lacks("^kind: PriorityClass$")
            && settings(&r).has(&["^      priorityClass: managed-elsewhere$"]),
    );
    t.check(
        "run pods on, storeCnpg=false: the base rules and the run pods rules, no CloudNativePG",
        rules_are(
            &helm.render(&[VALUES, "storeCnpg=false"])?,
            &[&BASE_RULES, &RULES],
        ),
    );
    // The network of a run pod is deny by default and has no switch (adam-rs ADR 0042, slice D15c): `false` is refused.
    let file = settings(&helm.render(&[VALUES, "runPods.networkPolicy.enabled=true"])?);
    t.check(
        "runPods.networkPolicy.enabled=true: tolerated, and not written to the operator's settings (it refuses an unknown key)",
        file.has(&["^      networkPolicy:$"]) && file.lacks(&["^        enabled:"]),
    );
    // The chart makes no NetworkPolicy of a run pod: the operator makes one per agent, from these settings.
    let file = settings(&helm.render(&[
        VALUES,
        r#"json:runPods.networkPolicy.extraEgress=[{"to":[{"ipBlock":{"cidr":"10.0.0.0/8","except":["10.1.0.0/16"]}}],"ports":[{"port":443,"protocol":"TCP"}]}]"#,
    ])?);
    t.check(
        "a valid extraEgress with an ipBlock renders, and the rule reaches the operator's settings (the operator renders a run pod's NetworkPolicy from them)",
        file.has(&[
            "^        extraEgress:$",
            "ipBlock",
            "cidr: 10.0.0.0/8",
            "except",
            "10.1.0.0/16",
            "- port: 443",
            "protocol: TCP",
        ]) && file.lacks(&["namespaceSelector"]),
    );
    Ok(())
}
