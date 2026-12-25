//! The Platform API component: off by default, and with `api.enabled` its own objects, its own rights and its own way out.

use anyhow::{Context, Result};

use crate::chart::api_config;
use crate::util::{TempDir, root};

use super::helm::{Doc, Helm, NAMESPACE, Render};
use super::operator::{BASE_RULES, CNPG_RULES, rules_are};
use super::{API, Report};

const NAME: &str = "aap-operator-api";
const FULL: &str = "tests/api-full.values.yaml";
const SECRETREF: &str = "tests/api-secretref.values.yaml";

pub fn run(helm: &Helm, report: &mut Report) -> Result<()> {
    off(helm, report)?;
    let on = helm.render(&[API])?;
    objects(&on, report);
    deployment(&on, report);
    security(&on, report);
    service_and_file(&on, report);
    rights(&on, report)?;
    network_policy(&on, report);
    ingress(helm, &on, report)?;
    secretref(helm, report)?;
    nothing_extra(&on, report);
    full(helm, report)?;
    shapes(report)
}

fn off(helm: &Helm, t: &mut Report) -> Result<()> {
    let objects = "aap-operator-api|component: api|/etc/aap-api";
    let r = helm.render(&[])?;
    t.check(
        "api off (the default): nothing of the Platform API is rendered",
        r.lacks(objects),
    );
    t.check(
        "api off: the operator's Role has no right on ExternalSecrets (those are the API's alone)",
        r.doc("Role", "aap-operator").lacks(&["externalsecrets"]),
    );
    for values in ["examples/netcup.values.yaml", "tests/secret.values.yaml"] {
        t.check(
            &format!("api off ({values}): nothing of the Platform API is rendered"),
            helm.render(&[values])?.lacks(objects),
        );
    }
    t.check(
        "api off: its values are not checked and not rendered, whatever they say",
        helm.render(&[
            "api.enabled=false",
            "api.config.oidc.issuer=not-a-url",
            "api.config.defaults.allowedImageRegistries=null",
        ])?
        .lacks(objects),
    );
    Ok(())
}

/// The pods of the two components never select each other.
fn objects(r: &Render, t: &mut Report) {
    let missing: Vec<_> = [
        "Deployment",
        "Service",
        "ServiceAccount",
        "Role",
        "RoleBinding",
        "ConfigMap",
        "NetworkPolicy",
        "Ingress",
    ]
    .into_iter()
    .filter(|kind| !r.doc(kind, NAME).exists())
    .collect();
    t.check_or(
        "api on: a Deployment, Service, ServiceAccount, Role, RoleBinding, ConfigMap, NetworkPolicy and Ingress of the API",
        if missing.is_empty() { Ok(()) } else { Err(format!("no {missing:?}")) },
    );
    let operator = r.doc("Deployment", "aap-operator");
    t.check(
        "api on: the operator's Deployment is the operator's (one replica, Recreate, the namespace of tests/api.values.yaml)",
        operator.has(&["^  replicas: 1$", "^    type: Recreate$"])
            && r.doc("ConfigMap", "aap-operator").has(&[r#"^        - "agents"$"#]),
    );
    let labels = [
        "app.kubernetes.io/name: aap-operator-api",
        "app.kubernetes.io/component: api",
    ];
    let pod = r.doc("Deployment", NAME);
    t.check(
        "api: the API's pods have a name label of their own (aap-operator-api) and the component label",
        pod.has(&labels),
    );
    t.check(
        "api: the operator's name label (aap-operator) is not on the API's pods, so the operator's Deployment, Services and policy never select them",
        pod.lacks(&["app.kubernetes.io/name: aap-operator$"]),
    );
    t.check(
        "api: the operator's pods have no component label, so the API's Service and policy never select them",
        operator.lacks(&["app.kubernetes.io/component"]),
    );
    t.check(
        "api: the API's Service selects the API's pods only",
        r.doc("Service", NAME).has(&labels),
    );
    let policy = r.doc("NetworkPolicy", "aap-operator");
    t.check(
        "api: the operator's NetworkPolicy still selects the operator's pods only",
        policy.has(&["app.kubernetes.io/name: aap-operator$"]) && policy.lacks(&["component"]),
    );
}

fn deployment(r: &Render, t: &mut Report) {
    let pod = r.doc("Deployment", NAME);
    t.check(
        "api: the replicas are the value (2), the strategy a rolling update that surges and loses no pod",
        pod.has(&["^  replicas: 2$", "^    type: RollingUpdate$", "maxSurge: 1", "maxUnavailable: 0"]),
    );
    t.check(
        "api: the image is a sha-<7 hex> tag of the api package (the placeholder until CI bumps it, then the bumped tag)",
        pod.has(&[r#"image: "ghcr.io/vymalo/another-agentic-platform/api:sha-[0-9a-f]{7}""#]),
    );
    t.check(
        "api: the binary is given its file by --config (ANR-970), mounted read-only from the ConfigMap of the API, and no API_* or RUST_LOG variable",
        pod.has(&[
            r#"args: \["--config", "/etc/aap-api/config.yaml"\]"#,
            "mountPath: /etc/aap-api",
            "readOnly: true",
            "configMap:",
            "name: aap-operator-api",
        ]) && pod.lacks(&["API_CONFIG_FILE|RUST_LOG"]),
    );
    t.check(
        "api: the pods roll with the file (a checksum of the ConfigMap)",
        pod.has(&["checksum/config: [0-9a-f]{64}"]),
    );
    t.check(
        "api: probes are /healthz twice (startup, liveness) and /readyz once, on the named port health (8081)",
        pod.count("path: /healthz") == 2
            && pod.has(&["path: /readyz", "containerPort: 8081"])
            && pod.count("port: health") == 3,
    );
    t.check(
        "api: the API's port is named http (8080)",
        pod.has(&["name: http", "containerPort: 8080"]),
    );
    t.check(
        "api: the pod gets a service account token (its way to the cluster), of the API's own service account",
        pod.has(&["automountServiceAccountToken: true", "serviceAccountName: aap-operator-api"]),
    );
    t.check(
        "api: the pod is held in the Service for 5 s before the signal (the kubelet's sleep action: the image has no shell) and has 40 s to stop",
        pod.has(&["preStop:", "sleep:", "seconds: 5$", "terminationGracePeriodSeconds: 40"]),
    );
    t.check(
        "api: the Deployment reads no Secret: no secretKeyRef, no secret volume, no envFrom",
        pod.lacks(&["secretKeyRef|secretName|secret:|envFrom"]),
    );
    t.check(
        "api: resources have defaults: a CPU request and a memory limit",
        pod.has(&["cpu: 50m", "memory: 256Mi"]),
    );
}

/// The pod's security context and the container's, each by itself: a pattern that must hold for the one is not satisfied by the other.
fn security(r: &Render, t: &mut Report) {
    let deployment = r.doc("Deployment", NAME);
    let pod = deployment.part("      securityContext:");
    let container = deployment.part("          securityContext:");
    t.check(
        "api: the POD's securityContext (spec.template.spec) has runAsNonRoot, uid and gid 65532 and the RuntimeDefault seccomp profile",
        pod.has(&["runAsNonRoot: true$", "runAsUser: 65532$", "runAsGroup: 65532$", "type: RuntimeDefault$"]),
    );
    t.check(
        "api: the POD's securityContext holds nothing of the container's (no escalation, no read-only root file system, no capabilities)",
        pod.lacks(&["allowPrivilegeEscalation", "readOnlyRootFilesystem", "capabilities"]),
    );
    t.check(
        "api: the CONTAINER's securityContext has no privilege escalation, a read-only root file system, runAsNonRoot and no capability",
        container.has(&[
            "allowPrivilegeEscalation: false$",
            "readOnlyRootFilesystem: true$",
            "runAsNonRoot: true$",
            r"drop: \[ALL\]$",
        ]),
    );
    t.check(
        "api: no Secret object, no token-looking value, no ClusterRole, no host access anywhere in the render",
        r.lacks("^kind: Secret$")
            && r.lacks("(ghp_|github_pat_|gho_|sk-[A-Za-z0-9]{8}|-----BEGIN|AKIA[0-9A-Z]{16}|xox[bp]-|eyJ[A-Za-z0-9_-]{20})")
            && r.lacks("^kind: Cluster(Role|RoleBinding)$")
            && r.lacks("(hostNetwork|hostPID|hostIPC|hostPath|privileged: true)"),
    );
}

/// The file is rendered from the values, owned where the chart owns it, and holds no secret.
fn service_and_file(r: &Render, t: &mut Report) {
    let service = r.doc("Service", NAME);
    t.check(
        "api: the Service is ClusterIP on 8080, target port http, and does not expose the health port",
        service.has(&["type: ClusterIP", "port: 8080", "targetPort: http"])
            && service.lacks(&["8081|name: health|targetPort: health"]),
    );
    let file = r.doc("ConfigMap", NAME);
    t.check(
        "api: the file is the ConfigMap's config.yaml, with the chart's listen and healthListen and the watched namespace",
        file.has(&[
            r"^  config.yaml: \|$",
            "^    listen: 0.0.0.0:8080$",
            "^    healthListen: 0.0.0.0:8081$",
            "^      namespace: agents$",
        ]),
    );
    t.check(
        "api: the file holds the issuer, the audience, the roles claim, the origins and the registries the values say",
        file.has(&[
            "issuer: https://keycloak.example.com/realms/another-agentic",
            "^      - another-agentic$",
            "rolesClaim: agentic_roles",
            "^      - https://agents.example.com$",
            "^      - tauri://localhost$",
            "^      - ghcr.io$",
        ]),
    );
    t.check(
        "api: there is no secret in the file (the binary has no place for one)",
        file.lacks(&["(password|clientsecret|client_secret|privatekey|apikey|bearer ey|ghp_|github_pat_|-----BEGIN|AKIA[0-9A-Z]{16}|eyJ[A-Za-z0-9_-]{20})"]),
    );
}

/// RBAC: exactly the Role the objects crate is tested under, and nothing else.
fn rights(r: &Render, t: &mut Report) -> Result<()> {
    let role = r.doc("Role", NAME);
    let binding = r.doc("RoleBinding", NAME);
    let file = root().join("crates/objects-kubernetes/tests/rbac.yaml");
    let tested = std::fs::read_to_string(&file)
        .with_context(|| format!("read {}", file.display()))
        .map(Doc)?
        .rules();
    t.check(
        "api: the Role's rules are exactly those of crates/objects-kubernetes/tests/rbac.yaml (four rules, read from that file)",
        tested.len() == 4 && role.rules() == tested,
    );
    t.check(
        "api: ... the nine kinds with create delete get list patch, get and list on agentrevisions (AD-088), list on externalsecrets (§60a, D5) and list on the core events (K8)",
        role.rules()
            == [
                "[agents.vymalo.com] [agentservices, agentconfigs, modelendpoints, toolproviders, agentenvironments, securityprofiles, tooluniverses, accesspolicies, agentroutes] [create, delete, get, list, patch]",
                "[agents.vymalo.com] [agentrevisions] [get, list]",
                "[external-secrets.io] [externalsecrets] [list]",
                "[\"\"] [events] [list]",
            ],
    );
    t.check(
        "api: no right on Secrets, none on a wildcard, none on watch, none on a workload, a pod, a ConfigMap or a CRD",
        role.lacks(&[
            r"\*",
            "watch",
            r"[\[ ,](secrets|deployments|statefulsets|pods|configmaps|services|persistentvolumeclaims|networkpolicies|customresourcedefinitions|nodes|namespaces)[\],]",
        ]),
    );
    t.check(
        "api: the Role and its binding are in the watched namespace (agents)",
        role.namespaces() == ["agents"] && binding.has(&["^  namespace: agents$"]),
    );
    t.check(
        "api: the binding is to the API's own service account in the release's namespace, never the operator's",
        binding.has(&["name: aap-operator-api$", &format!("namespace: {NAMESPACE}"), "kind: Role$"])
            && binding.lacks(&["name: aap-operator$"]),
    );
    t.check(
        "api: the operator's Role is untouched by the API: still the operator's rules, with storeCnpg",
        rules_are(r, &[&BASE_RULES, &CNPG_RULES]),
    );
    Ok(())
}

/// The edge in; the API server, DNS and the issuer out.
fn network_policy(r: &Render, t: &mut Report) {
    let policy = r.doc("NetworkPolicy", NAME);
    t.check(
        "api: ingress is the peers of api.networkPolicy.from, on the API port 8080 only (no rule for the health port)",
        policy.has(&["^    - Ingress$", "^    - Egress$", "app.kubernetes.io/name: traefik", "port: 8080"])
            && policy.count("^    - from:$") == 1
            && policy.lacks(&["port: 8081"]),
    );
    let egress = policy.items("  egress:");
    t.check(
        "api: egress is three rules: the API server (443, 6443), DNS (53 over UDP and TCP, to kube-dns) and the issuer (443), and no other",
        matches!(&egress[..], [server, dns, issuer]
            if server.has(&["port: 443$", "port: 6443$"])
                && dns.has(&["port: 53$", "protocol: UDP", "protocol: TCP", "k8s-app: kube-dns"])
                && issuer.has(&["port: 443$"]))
            && egress.iter().all(|rule| rule.lacks(&["port: 80$", "port: 8080$", r"^    - \{\}"])),
    );
    t.check(
        "api: with no apiServer.cidrs and no issuer.to the two rules have no 'to': any address on those ports (as the README says)",
        matches!(&egress[..], [server, _, issuer]
            if [server, issuer].iter().all(|rule| rule.lacks(&["ipBlock", "namespaceSelector", "^      to:$"]))),
    );
}

/// The edge's route, with the annotations of the values (where the rate limit is attached).
fn ingress(helm: &Helm, on: &Render, t: &mut Report) -> Result<()> {
    t.check(
        "api: the Ingress routes the host and path to the API's Service port http, with the class, the TLS secret and the annotation",
        on.doc("Ingress", NAME).has(&[
            "ingressClassName: traefik",
            r#"host: "api.agents.example.com""#,
            "path: /v1",
            "pathType: Prefix",
            "name: aap-operator-api$",
            "name: http$",
            "secretName: api-agents-tls",
            "traefik.ingress.kubernetes.io/router.middlewares: another-agentic-system-api-ratelimit@kubernetescrd",
        ]),
    );
    t.check(
        "api: api.ingress.enabled=false: no Ingress",
        helm.render(&[API, "api.ingress.enabled=false"])?
            .lacks("^kind: Ingress$"),
    );
    t.check(
        "api: api.ingress.tls.enabled=false and no class: no tls block and no ingressClassName",
        helm.render(&[
            API,
            "api.ingress.tls.enabled=false",
            "api.ingress.className=",
        ])?
        .doc("Ingress", NAME)
        .lacks(&["^  tls:", "ingressClassName"]),
    );
    let route = helm
        .render(&[API, "api.ingress.tls.secretName="])?
        .doc("Ingress", NAME);
    t.check(
        "api: no TLS secret name: a tls block with the host and no secretName (the edge's default certificate)",
        route.has(&["^  tls:", "hosts:"]) && route.lacks(&["secretName"]),
    );
    let r = helm.render(&[API, "api.networkPolicy.enabled=false"])?;
    t.check(
        "api: api.networkPolicy.enabled=false: no policy for the API, and the operator's stays",
        !r.doc("NetworkPolicy", NAME).exists() && r.doc("NetworkPolicy", "aap-operator").exists(),
    );
    Ok(())
}

/// The other shape: a Secret per agent for the ledger, no policy, no Ingress, an existing service account, the image by digest, no hook.
fn secretref(helm: &Helm, t: &mut Report) -> Result<()> {
    let r = helm.render(&[SECRETREF])?;
    let file = r.doc("ConfigMap", NAME);
    let pod = r.doc("Deployment", NAME);
    t.check(
        "api (secretref shape): the file has the Secret pattern and no CloudNativePG store, and the plain-http issuer in the cluster",
        file.has(&[
            "secretRef:",
            r"name: '\{name\}-db-app'",
            "issuer: http://keycloak.identity.svc:8080/realms/another-agentic",
            "rolesClaim: resource_access.another-agentic.roles",
            "^      namespace: another-agentic-system$",
            "^      - another-agentic-desktop$",
        ]) && file.lacks(&["cnpg"]),
    );
    t.check(
        "api (secretref shape): no Ingress, no policy for the API, no ServiceAccount made, and the existing one is the pod's and the binding's",
        r.lacks("^kind: Ingress$")
            && !r.doc("NetworkPolicy", NAME).exists()
            && !r.doc("ServiceAccount", "dashboard-api").exists()
            && pod.has(&["serviceAccountName: dashboard-api"])
            && r.doc("RoleBinding", NAME).has(&["name: dashboard-api$"]),
    );
    t.check(
        "api (secretref shape): the image is tag and digest, the log level is the file's and the grace period is the value, and there is no preStop hook",
        pod.has(&[r#"api:sha-[0-9a-f]{7}@sha256:0{64}""#, "terminationGracePeriodSeconds: 32"])
            && file.has(&["^      filter: debug$"])
            && pod.lacks(&["^          lifecycle:", "sleep:"]),
    );
    Ok(())
}

/// The names of the container's variables, the pod's volumes and the container's mounts (each with its path), in the order of the
/// render: the chart's own come first.
struct Extras {
    env: Vec<String>,
    volumes: Vec<String>,
    mounts: Vec<(String, String)>,
}

impl Extras {
    fn of(deployment: &Doc) -> Self {
        // toYaml writes the keys of an entry in alphabetical order, so a name can come after the entry's first key.
        let field = |entry: &Doc, key: &str| {
            let first = entry.0.find("- ").map_or(0, |dash| dash + 2);
            entry
                .0
                .lines()
                .filter(|l| l.get(first..).is_some_and(|l| !l.starts_with(' ')))
                .find_map(|l| l[first..].strip_prefix(key)?.strip_prefix(": "))
                .unwrap_or_default()
                .to_string()
        };
        let names = |start| -> Vec<_> {
            deployment
                .items(start)
                .iter()
                .map(|e| field(e, "name"))
                .collect()
        };
        Self {
            env: names("          env:"),
            volumes: names("      volumes:"),
            mounts: deployment
                .items("          volumeMounts:")
                .iter()
                .map(|e| (field(e, "name"), field(e, "mountPath")))
                .collect(),
        }
    }

    fn mounts(&self) -> Vec<(&str, &str)> {
        self.mounts
            .iter()
            .map(|(name, path)| (name.as_str(), path.as_str()))
            .collect()
    }
}

fn nothing_extra(on: &Render, t: &mut Report) {
    let extras = Extras::of(&on.doc("Deployment", NAME));
    t.check(
        "api: with no extraEnv, extraVolumes or extraVolumeMounts the container has no environment, its config volume and its one mount, nothing more",
        extras.env.is_empty()
            && extras.volumes == ["config"]
            && extras.mounts() == [("config", "/etc/aap-api")],
    );
}

/// The shape that sets every value: what each one does to the render. Each of them differs from the default of values.yaml.
fn full(helm: &Helm, t: &mut Report) -> Result<()> {
    let r = helm.render(&[FULL])?;
    let pod = r.doc("Deployment", NAME);
    let file = r.doc("ConfigMap", NAME);
    let service = r.doc("Service", NAME);
    let policy = r.doc("NetworkPolicy", NAME);
    t.check(
        "api (full shape): api.port and api.healthPort (8443, 9091) are the file's listen and healthListen and the container's ports, the defaults nowhere",
        file.has(&["^    listen: 0.0.0.0:8443$", "^    healthListen: 0.0.0.0:9091$"])
            && file.lacks(&["listen: 0.0.0.0:(8080|8081)$"])
            && pod.has(&["containerPort: 8443", "containerPort: 9091"])
            && pod.lacks(&["containerPort: (8080|8081)"]),
    );
    t.check(
        "api (full shape): the Service and the policy's ingress are on api.port (8443) and the health port (9091) is in neither",
        service.has(&["port: 8443", "targetPort: http"])
            && service.lacks(&["port: (8080|8081|9091)"])
            && policy.part("  ingress:").has(&["port: 8443$"])
            && policy.lacks(&["port: (8080|8081|9091)$"]),
    );
    t.check(
        "api (full shape): the three probes go to the named port health, which is 9091",
        pod.count("port: health") == 3
            && pod
                .items("          ports:")
                .iter()
                .any(|port| port.has(&["name: health$", "containerPort: 9091$"])),
    );

    let extras = Extras::of(&pod);
    t.check(
        "api (full shape): the container's environment is api.extraEnv, and nothing the binary reads (ANR-970)",
        extras.env == ["SSL_CERT_FILE", "HTTPS_PROXY", "NO_PROXY"],
    );
    t.check(
        "api (full shape): api.extraEnv values are rendered as they are",
        pod.has(&[
            "value: /etc/aap-api-ca/ca-bundle.crt",
            "value: http://proxy.example.com:3128",
            "value: .svc,.cluster.local,10.0.0.0/8",
        ]),
    );
    t.check(
        "api (full shape): the volumes are the chart's config and then api.extraVolumes (a ConfigMap of the CA bundle)",
        extras.volumes == ["config", "ca"] && pod.has(&["name: aap-api-ca$"]),
    );
    let mounts = pod.items("          volumeMounts:");
    t.check(
        "api (full shape): the mounts are the configuration directory and then api.extraVolumeMounts, read-only",
        extras.mounts() == [("config", "/etc/aap-api"), ("ca", "/etc/aap-api-ca")]
            && mounts.iter().all(|m| m.has(&["readOnly: true$"])),
    );
    t.check(
        "api (full shape): podLabels are on the pod template, once",
        pod.count("team: platform") == 1,
    );
    t.check(
        "api (full shape): the pod annotation of the values is on the pod template once",
        pod.count(r#"example.com/scrape: "false""#) == 1,
    );
    full_policy(&policy, t);
    Ok(())
}

fn full_policy(policy: &Doc, t: &mut Report) {
    let egress = policy.items("  egress:");
    let rule = |n: usize, holds: fn(&Doc) -> bool| egress.get(n).is_some_and(holds);
    t.check(
        "api (full shape): egress rule 1 is the API server on its ports, to the addresses of apiServer.cidrs and no others",
        rule(0, |r| {
            r.has(&[
                "- protocol: TCP$",
                "port: 443$",
                "port: 6443$",
                "port: 16443$",
                "^      to:$",
                r"cidr: 10\.96\.0\.1/32$",
                r"cidr: 192\.168\.49\.2/32$",
            ]) && r.count("ipBlock:") == 2
                && r.lacks(&[r"203\.113|169\.254"])
        }),
    );
    t.check(
        "api (full shape): egress rule 2 is DNS on 53 and 5353 over UDP and TCP, to dns.to",
        rule(1, |r| {
            r.has(&[r"cidr: 169\.254\.20\.10/32$"])
                && r.count("port: 53$") == 2
                && r.count("port: 5353$") == 2
                && r.lacks(&[r"kube-dns|10\.96|203\.0"])
        }),
    );
    t.check(
        "api (full shape): egress rule 3 is the issuer on issuer.ports (443, 8443), to the peers of issuer.to",
        rule(2, |r| {
            r.has(&[
                "^      to:$",
                r"cidr: 203\.0\.113\.0/24$",
                "kubernetes.io/metadata.name: identity$",
                "app: keycloak$",
                "port: 443$",
                "port: 8443$",
            ]) && r.lacks(&["port: (53|6443|16443)$", r"10\.96\.0\.1|169\.254"])
        }),
    );
    t.check(
        "api (full shape): the policy's ingress peers are api.networkPolicy.from",
        policy.has(&[
            "kubernetes.io/metadata.name: ingress-nginx$",
            r"cidr: 10\.0\.0\.0/8$",
        ]) && policy.lacks(&["app.kubernetes.io/name: traefik"]),
    );
}

/// The files CI hands to the built API's `--check` (`cargo xtask chart api-shapes`): each shape holds the setting it is named after,
/// and the golden shape holds none of them.
fn shapes(t: &mut Report) -> Result<()> {
    let dir = TempDir::new("api-shapes")?;
    api_config::shapes(dir.path())?;
    let read = |name: &str| -> Result<Doc> {
        let file = dir.path().join(format!("{name}.yaml"));
        std::fs::read_to_string(&file)
            .map(Doc)
            .with_context(|| format!("read {}", file.display()))
    };
    let golden = read("golden")?;
    for (shape, patterns) in [
        ("secretref", &["secretRef:"][..]),
        ("minimal", &["^listen: 0.0.0.0:8080$"]),
        (
            "full",
            &["^listen: 0.0.0.0:8443$", "^healthListen: 0.0.0.0:9091$"],
        ),
        ("runpods", &["runPodSizeClasses", "^  - standard$"]),
        ("metrics", &["^metricsListen: 0.0.0.0:9191$"]),
        ("otel", &["^telemetry:$", "otlp:"]),
        ("otel-ratio", &["^    samplerRatio: 0.05$"]),
        ("workload", &["^workloadListener:$"]),
        (
            "workload-crl",
            &["^  crlUrl: https://openbao.example.com/v1/pki/crl$"],
        ),
        (
            "workload-dnssan",
            &[
                "^workloadClientsMode: dnsSan$",
                "^- dnsSan: orchestrator.agents.svc$",
            ],
        ),
        ("refused/clash", &["^listen: 0.0.0.0:9090$"]),
    ] {
        t.check(
            &format!(
                "api: chart api-shapes writes the shape {shape}, with {}",
                patterns.join(" and ")
            ),
            read(shape)?.has(patterns),
        );
    }
    t.check(
        "api: ... the golden shape has none of the optional settings, the clash no metricsListen, the plain workload shape no crlUrl",
        golden.lacks(&["workload", "runPodSizeClasses", "metricsListen"])
            && read("refused/clash")?.lacks(&["metricsListen"])
            && read("workload")?.lacks(&["crlUrl"]),
    );
    Ok(())
}
