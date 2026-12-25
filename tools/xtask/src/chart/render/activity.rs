//! The activity source (AD-058): who the operator may ask what work an agent holds. The activator (AD-087) is on exactly while the
//! source is on, and the drain (AD-059) needs it. Off by default, and then not a trace of them.

use anyhow::Result;

use super::activity_values::{ACTIVATOR, ALONE, CALLERS, ON, PEER};
use super::helm::{Doc, Helm, NAMESPACE, Render};
use super::{Report, cases};

const OPERATOR: &str = "aap-operator";
const NAME: &str = "aap-operator-activator";
/// What the activator is made of, in each watched namespace.
const KINDS: [&str; 7] = [
    "Deployment",
    "Service",
    "ServiceAccount",
    "Role",
    "RoleBinding",
    "NetworkPolicy",
    "ConfigMap",
];
const TWO_NAMESPACES: &str = r#"json:watchNamespaces=["team-a","team-b"]"#;

fn on(helm: &Helm, values: &[&str]) -> Result<Render> {
    helm.render(&[&ON[..], values].concat())
}

fn file(render: &Render) -> Doc {
    render.doc("ConfigMap", OPERATOR)
}

pub fn run(helm: &Helm, report: &mut Report) -> Result<()> {
    off(helm, report)?;
    let r = on(helm, &[])?;
    source(helm, &r, report)?;
    activator(&r, report);
    labels(&r, report);
    rights(&r, report);
    policy(helm, &r, report)?;
    settings(helm, report)?;
    drain(helm, &r, report)?;
    cases::run(helm, report, OPERATOR, &[], ALONE)?;
    cases::run(helm, report, OPERATOR, &ON, ACTIVATOR)
}

fn off(helm: &Helm, t: &mut Report) -> Result<()> {
    let r = helm.render(&[])?;
    t.check(
        "activity off (the default): no variable, volume, Secret or egress rule of it",
        r.lacks("ACTIVITY|activity-token|agent-bearer|^    activity:")
            && r.egress(OPERATOR).len() == 1,
    );
    t.check(
        "activator off with the activity source (the default): not a trace of it in any render",
        r.lacks("aap-operator-activator|^    activator:|aap-activator"),
    );
    t.check(
        "activity off: an agentTokensSecret alone renders nothing",
        helm.render(&["activity.agentTokensSecret.name=x"])?
            .lacks("agentTokensSecret|operatorPod"),
    );
    t.check(
        "activator settings alone, with the activity source off, render nothing",
        helm.render(&[
            "activity.activator.replicas=3",
            "activity.activator.listenPort=8090",
        ])?
        .lacks("aap-operator-activator|^    activator:"),
    );
    Ok(())
}

fn source(helm: &Helm, r: &Render, t: &mut Report) -> Result<()> {
    let set = on(helm, &["activity.port=8090", "activity.timeoutSecs=7"])?;
    t.check(
        "activity on: the file's activity section, the bearer file from the named Secret, DNS and the listed peers on the agents' port, nothing else",
        file(&set).has(&[
            "^    activity:$",
            "^      enabled: true$",
            "^      port: 8090$",
            "^      timeoutSecs: 7$",
            "^        file: /var/run/secrets/aap/activity/token$",
        ]) && set.doc("Deployment", OPERATOR).lacks(&["ACTIVITY"])
            && set.doc("Deployment", OPERATOR).has(&[
                "name: activity-token",
                "secretName: agent-bearer",
                "mountPath: /var/run/secrets/aap/activity",
            ])
            && matches!(&set.egress(OPERATOR)[..], [_, dns, agents]
                if dns.has(&["port: 53", "k8s-app: kube-dns"])
                    && agents.has(&[
                        "port: 8090$",
                        "^      to:",
                        "kubernetes.io/metadata.name: agents",
                        "app: agent",
                    ])
                    && agents.lacks(&[r"port: 53|ipBlock|0\.0\.0\.0/0"])),
    );
    // The agents' pods get the same bearer from a Secret of their own, and an agent's policy is told where the operator is: its
    // namespace and its own selector labels, which the API's pod does not carry (its `name` label differs).
    t.check(
        "activity on: the agents' Secret defaults to the operator's own, and operatorPod is the release namespace and the operator's selector labels alone",
        file(r).has(&[
            "^      agentTokensSecret:$",
            r#"^        name: "agent-bearer"$"#,
            r#"^        key: "token"$"#,
            "^      operatorPod:$",
            &format!(r#"^        namespace: "{NAMESPACE}"$"#),
            "^          app.kubernetes.io/name: aap-operator$",
            "^          app.kubernetes.io/instance: aap-operator$",
        ]) && file(r).lacks(&["aap-operator-api"]),
    );
    let own = on(
        helm,
        &[
            "activity.agentTokensSecret.name=copy-of-bearer",
            "activity.agentTokensSecret.key=other",
        ],
    )?;
    t.check(
        "activity on: agentTokensSecret overrides the agents' Secret and not the operator's own mount",
        file(&own).has(&[r#"^        name: "copy-of-bearer"$"#, r#"^        key: "other"$"#])
            && own
                .doc("Deployment", OPERATOR)
                .has(&["secretName: agent-bearer"]),
    );
    let several = on(
        helm,
        &[
            TWO_NAMESPACES,
            "activity.agentTokensSecret.name=copy-in-each",
        ],
    )?;
    t.check(
        "activity on with several watched namespaces and agentTokensSecret.name set renders",
        file(&several).has(&[r#"^        name: "copy-in-each"$"#]),
    );
    t.check(
        "activator on with two watched namespaces: one of each of the seven kinds in each, and each file names its own namespace",
        KINDS
            .iter()
            .all(|kind| several.doc(kind, NAME).namespaces() == ["team-a", "team-b"])
            && several
                .doc("ConfigMap", NAME)
                .has(&[r#"^    namespace: "team-a"$"#, r#"^    namespace: "team-b"$"#]),
    );
    t.check(
        "activity on: the Secret's key is the one named",
        on(helm, &["activity.tokenSecret.key=bearer-key"])?
            .doc("Deployment", OPERATOR)
            .has(&["key: bearer-key"]),
    );
    Ok(())
}

/// The operator's image, `activator --config`, limits on its one container.
fn activator(r: &Render, t: &mut Report) {
    let service = r.doc("Service", NAME);
    let config = r.doc("ConfigMap", NAME);
    t.check(
        "activator on: Deployment (operator image, command, limits, hardening), Service on the named ports, ConfigMap and the other four kinds, all named <fullname>-activator",
        KINDS
            .iter()
            .all(|kind| r.doc(kind, NAME).has(&["component: activator"]))
            && r.doc("Deployment", NAME).has(&[
                "^  replicas: 1$",
                r#"image: "ghcr.io/vymalo/another-agentic-platform/operator:sha-"#,
                r"^          args: \[activator, --config, /etc/aap-activator/config.yaml\]$",
                "path: /healthz",
                "path: /readyz",
                "^            - name: http$",
                "^              containerPort: 8080$",
                "^            - name: metrics$",
                "^              containerPort: 9090$",
                "^      serviceAccountName: aap-operator-activator$",
                "^ {14}(  )?cpu: 500m$",
                "^              memory: 256Mi$",
                "readOnlyRootFilesystem: true",
                "allowPrivilegeEscalation: false",
                "runAsNonRoot: true",
                r"drop: \[ALL\]",
                "type: RuntimeDefault",
                "checksum/config:",
            ])
            && service.has(&[
                "^      targetPort: http$",
                "^      targetPort: metrics$",
                r#"app.kubernetes.io/name: "aap-operator-activator""#,
            ])
            && config.has(&[
                &format!(r#"^    namespace: "{NAMESPACE}"$"#),
                "^      port: 8080$",
                "^      metricsPort: 9090$",
                r#"^      hostSuffix: ".svc"$"#,
                "^      a2aPort: 8080$",
                "^    router:$",
                "^      maxInFlight: 64$",
                "^      maxStreamDurationSecs: 3600$",
            ])
            && config.lacks(&["token|secret|password"]),
    );
}

/// The places that name the pods hold the same three labels: the Deployment's selector and template, the Service's selector, the
/// NetworkPolicy's podSelector and the operator's file.
fn labels(r: &Render, t: &mut Report) {
    let set = |doc: Doc, start: &str| -> Vec<String> {
        let mut labels: Vec<_> = doc
            .block(start)
            .iter()
            .map(|l| l.trim().to_string())
            .filter(|l| l.starts_with("app.kubernetes.io/"))
            .filter(|l| {
                ["name:", "instance:", "component:"]
                    .iter()
                    .any(|k| l["app.kubernetes.io/".len()..].starts_with(k))
            })
            .collect();
        labels.sort_unstable();
        labels
    };
    let wanted = [
        "app.kubernetes.io/component: activator",
        r#"app.kubernetes.io/instance: "aap-operator""#,
        r#"app.kubernetes.io/name: "aap-operator-activator""#,
    ];
    let policy = r.doc("NetworkPolicy", NAME);
    t.check(
        "activator on: the Deployment's pod labels and selector, the Service, the policy and the operator's activator.labels are one set, and the operator's own selector does not match them",
        set(r.doc("Deployment", NAME), "    matchLabels:") == wanted
            && set(r.doc("Deployment", NAME), "      labels:") == wanted
            && set(r.doc("Service", NAME), "  selector:") == wanted
            && set(policy, "  podSelector:") == wanted
            && set(file(r).part("    activator:"), "      labels:") == wanted,
    );
}

fn rights(r: &Render, t: &mut Report) {
    t.check(
        "activator on: its Role may get, list, watch and patch agentservices and get agentservices/status, and nothing else (no Secret, no wildcard, no ClusterRole)",
        r.doc("Role", NAME).rules()
            == [
                "[agents.vymalo.com] [agentservices] [get, list, watch, patch]",
                "[agents.vymalo.com] [agentservices/status] [get]",
            ]
            && r.doc("RoleBinding", NAME).has(&[
                "kind: Role$",
                "name: aap-operator-activator$",
                &format!("namespace: {NAMESPACE}$"),
            ])
            && r.lacks("kind: Cluster(Role|RoleBinding)"),
    );
}

fn policy(helm: &Helm, r: &Render, t: &mut Report) -> Result<()> {
    let ingress = |r: &Render| r.doc("NetworkPolicy", NAME).items("  ingress:");
    t.check(
        "activator on: ingress only from the callers on its port, egress only to the API server, DNS and the agents' port",
        matches!(&ingress(r)[..], [callers]
            if callers.has(&["kubernetes.io/metadata.name: orchestrator$", "^          port: 8080$"])
                && callers.count(" port: ") == 1)
            && matches!(&r.egress(NAME)[..], [server, dns, agents]
                if server.has(&["port: 443$"])
                    && dns.has(&["k8s-app: kube-dns$", "port: 53$"])
                    && agents.has(&["app: agent$", "port: 8080$"])),
    );
    let from_api = helm.render(&[
        PEER,
        "activity.tokenSecret.name=agent-bearer",
        &CALLERS.replace(
            "activity.activator.allowFrom",
            "api.config.defaults.allowFrom",
        ),
    ])?;
    t.check(
        "activator on: with no activity.activator.allowFrom the callers are api.config.defaults.allowFrom",
        from_api
            .doc("NetworkPolicy", NAME)
            .has(&["kubernetes.io/metadata.name: orchestrator$"]),
    );
    let no_policy = helm.render(&[
        PEER,
        "activity.tokenSecret.name=agent-bearer",
        "networkPolicy.enabled=false",
    ])?;
    t.check(
        "activator on with networkPolicy.enabled=false: no callers needed and no activator policy",
        no_policy
            .doc("Deployment", NAME)
            .has(&[r"args: \[activator"])
            && !no_policy.doc("NetworkPolicy", NAME).exists(),
    );
    let scraped = on(
        helm,
        &[
            r#"json:networkPolicy.metrics.allowFrom=[{"namespaceSelector":{"matchLabels":{"kubernetes.io/metadata.name":"monitoring"}}}]"#,
        ],
    )?;
    t.check(
        "activator on: networkPolicy.metrics.allowFrom may scrape the activator's metrics port",
        matches!(&ingress(&scraped)[..], [_, scrape]
            if scrape.has(&["kubernetes.io/metadata.name: monitoring$", "^          port: 9090$"])),
    );
    Ok(())
}

fn settings(helm: &Helm, t: &mut Report) -> Result<()> {
    let r = on(
        helm,
        &[
            "activity.activator.replicas=2",
            "activity.activator.listenPort=8090",
            "activity.activator.metricsPort=9099",
            "activity.activator.agentPort=9000",
            "activity.activator.hostSuffix=cluster.local",
            "activity.activator.router.maxInFlight=8",
            "activity.activator.router.maxStreamDurationSecs=0",
        ],
    )?;
    let config = r.doc("ConfigMap", NAME);
    t.check(
        "activator on: replicas, ports, host suffix and router settings reach the Deployment, the file and the policy",
        r.doc("Deployment", NAME).has(&[
            "^  replicas: 2$",
            "^              containerPort: 8090$",
            "^              containerPort: 9099$",
        ]) && config.has(&[
            "^      port: 8090$",
            "^      metricsPort: 9099$",
            r#"^      hostSuffix: "cluster.local"$"#,
            "^      a2aPort: 9000$",
            "^      maxInFlight: 8$",
        ]) && config.lacks(&["maxStreamDurationSecs"])
            && r.doc("NetworkPolicy", NAME)
                .has(&["^          port: 9000$", "^          port: 8090$"]),
    );
    Ok(())
}

/// The drain has its own switch.
fn drain(helm: &Helm, r: &Render, t: &mut Report) -> Result<()> {
    t.check(
        "drain off (the default): the file has no drain key, even with the activity source on",
        file(r).lacks(&["^    drain:"]),
    );
    t.check(
        "drain on: the file says drain.enabled",
        file(&on(helm, &["drain.enabled=true"])?)
            .part("    drain:")
            .has(&["^      enabled: true$"]),
    );
    Ok(())
}
