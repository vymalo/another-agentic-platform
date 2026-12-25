//! The Platform API's workload listener (AD-068): mutual TLS for the owner routes, off by default and then not a trace. The person's
//! listener keeps its bearer token and its port; the workload listener has a port, a Service and a NetworkPolicy rule of its own, and
//! its files are mounts, never values of the configuration. The identity mode of its clients (AD-077) is here too.

use anyhow::Result;

use super::helm::{Doc, Helm, Render};
use super::workload_values::{API_ON, CRL, IDENTITY, LIFETIME, ON};
use super::{API, Report, cases};

const VALUES: &str = "tests/workload.values.yaml";
const DNS_SAN: &str = "tests/workload-dnssan.values.yaml";
const NAME: &str = "aap-operator-api";
const WORKLOAD: &str = "aap-operator-api-workload";

fn file(render: &Render) -> Doc {
    render.doc("ConfigMap", NAME)
}

pub fn run(helm: &Helm, report: &mut Report) -> Result<()> {
    let off = helm.render(&[API])?;
    let on = helm.render(&[VALUES])?;
    trace_of_it(helm, &off, report)?;
    services(helm, &on, report)?;
    pod(&on, report);
    configuration(&on, report);
    policy(helm, &on, report)?;
    rights(&off, &on, report);
    revocation(helm, report)?;
    identity(helm, &off, &on, report)?;
    cases::run(helm, report, NAME, &[VALUES], LIFETIME)?;
    cases::run(helm, report, NAME, &[VALUES], CRL)?;
    cases::run(helm, report, NAME, &[VALUES], ON)?;
    cases::run(helm, report, NAME, &[API], API_ON)?;
    cases::run(helm, report, NAME, &[DNS_SAN], IDENTITY)
}

fn trace_of_it(helm: &Helm, off: &Render, t: &mut Report) -> Result<()> {
    t.check(
        "api.workload off (the default): not a trace of it in the API's render (no port, mount, volume, Service or rule)",
        off.lacks("workload|8443|aap-api-workload"),
    );
    t.check(
        "api.workload: the lifetime warning is off by default (no maxLeafLifetimeSecs in the file)",
        file(off).lacks(&["maxLeafLifetimeSecs"]),
    );
    t.check(
        "api.workload.enabled=false with the block still set: not a trace of it (the block is inert, and nothing is half-rendered)",
        helm.render(&[VALUES, "api.workload.enabled=false"])?
            .lacks("workload|9443|aap-api-workload"),
    );
    Ok(())
}

fn services(helm: &Helm, on: &Render, t: &mut Report) -> Result<()> {
    let own = on.doc("Service", WORKLOAD);
    t.check(
        "api.workload on: the Service aap-operator-api-workload selects the API's pods and exposes the TLS port, and nothing else",
        own.has(&[
            "port: 9443",
            "targetPort: workload",
            "app.kubernetes.io/component: api",
        ]) && own.items("  ports:").len() == 1,
    );
    let person = on.doc("Service", NAME);
    t.check(
        "api.workload on: the person's Service still carries only the person's port (the workload port is never on it)",
        person.has(&["port: 8080", "targetPort: http"]) && person.lacks(&["9443|workload"]),
    );
    let ingress = helm
        .render(&[
            VALUES,
            "api.ingress.enabled=true",
            "api.ingress.host=api.agents.example.com",
        ])?
        .doc("Ingress", NAME);
    t.check(
        "api.workload on with an Ingress: the edge routes to the person's Service and never to the workload's",
        ingress.has(&["name: aap-operator-api$", "name: http$"])
            && ingress.lacks(&["workload|9443"]),
    );
    Ok(())
}

fn pod(on: &Render, t: &mut Report) {
    let pod = on.doc("Deployment", NAME);
    t.check(
        "api.workload on: the container opens the TLS port, named workload",
        pod.items("          ports:")
            .iter()
            .any(|port| port.has(&["name: workload$", "containerPort: 9443$"])),
    );
    let mounts = pod.items("          volumeMounts:");
    t.check(
        "api.workload on: the key and the CA bundle are read-only mounts at /etc/aap-api-workload (files, never values)",
        [("workload-tls", "tls"), ("workload-ca", "ca")]
            .iter()
            .all(|(name, at)| {
                mounts.iter().any(|m| {
                    m.has(&[
                        &format!("name: {name}$"),
                        &format!("mountPath: /etc/aap-api-workload/{at}$"),
                        "readOnly: true",
                    ])
                })
            }),
    );
    t.check(
        "api.workload on: the volumes are the deployment's Secret (mode 0440) and its ConfigMap, whose key is mounted as ca.crt",
        pod.has(&[
            r#"secretName: "aap-api-workload-tls""#,
            "defaultMode: 288 # 0440",
            r#"name: "aap-api-workload-ca""#,
            r#"key: "ca-bundle.pem""#,
            "path: ca.crt",
        ]),
    );
    t.check(
        "api.workload on: the pod's fsGroup lets the non-root user read the 0440 key",
        pod.has(&["fsGroup: 65532"]),
    );
}

fn configuration(on: &Render, t: &mut Report) {
    let file = file(on);
    t.check(
        "api.workload on: the configuration says where it listens, which files it reads and whether a certificate is required",
        file.part("    workloadListener:").has(&[
            "handshakeTimeoutSecs: 3",
            "maxHandshakesPerIp: 4",
            "maxConnections: 100",
            "listen: 0.0.0.0:9443",
            "certFile: /etc/aap-api-workload/tls/tls.crt",
            "keyFile: /etc/aap-api-workload/tls/tls.key",
            "clientCaFile: /etc/aap-api-workload/ca/ca.crt",
        ]),
    );
    // The longest lifetime is the shape's 90000 (25 h): a `ttl: 24h` OpenBao role is backdated 30 s, so 86400 would warn about every
    // correct leaf (ANR-1374).
    t.check(
        "api.workload: the lifetime warning is the workload shape's 90000 (ANR-1374)",
        file.has(&["^      maxLeafLifetimeSecs: 90000$"]),
    );
    t.check(
        "api.workload on: the configuration names each workload by its exact SPIFFE id, and grants only the two workload permissions",
        file.has(&[
            "workloadClients:",
            "spiffeId: spiffe://another/ns/another-agents/sa/orchestrator",
            "spiffeId: spiffe://another/ns/another-agents/sa/staff",
            "spiffeId: spiffe://another/ns/another-agents/sa/watcher",
            r"platform:agents\.own",
            r"platform:agents\.read\.owner",
        ]) && file.lacks(&[
            r"platform:agents\.read$",
            r"platform:agents\.write$",
            r"secrets\.pick",
            r"\*",
        ]),
    );
    t.check(
        "api.workload on: the person's listener is as it was (the same listen, health and oidc keys)",
        file.has(&[
            "^    listen: 0.0.0.0:8080$",
            "^    healthListen: 0.0.0.0:8081$",
            "issuer: https://keycloak.example.com",
        ]),
    );
}

fn policy(helm: &Helm, on: &Render, t: &mut Report) -> Result<()> {
    let ingress = on.doc("NetworkPolicy", NAME).items("  ingress:");
    t.check(
        "api.workload on: the NetworkPolicy opens the TLS port to the orchestrator's pods and to them alone",
        matches!(&ingress[..], [_, workload]
            if workload.has(&[
                "app.kubernetes.io/name: orchestrator$",
                "kubernetes.io/metadata.name: another-agents$",
                "port: 9443$",
            ]) && workload.count(" port: ") == 1
                && workload.count("namespaceSelector:") == 1),
    );
    t.check(
        "api.workload on: ... and the person's rule is untouched: the edge, on the API port",
        matches!(&ingress[..], [edge, _]
            if edge.has(&["app.kubernetes.io/name: traefik$", "port: 8080$"])
                && edge.count(" port: ") == 1),
    );
    let open = helm.render(&[
        VALUES,
        "api.networkPolicy.enabled=false",
        "json:api.workload.from=[]",
    ])?;
    t.check(
        "api.workload on with no NetworkPolicy: the API's policy is not rendered, so the peers list may be empty",
        !open.doc("NetworkPolicy", NAME).exists(),
    );
    Ok(())
}

fn rights(off: &Render, on: &Render, t: &mut Report) {
    t.check(
        "api.workload on: no Secret object, no key and no certificate in the render (the chart holds no PEM)",
        on.lacks("^kind: Secret$|-----BEGIN|PRIVATE KEY"),
    );
    let rules = on.doc("Role", NAME).rules();
    t.check(
        "api.workload on: no ClusterRole, and the API's Role is what it was (no right on Secrets)",
        on.lacks("^kind: Cluster(Role|RoleBinding)$")
            && !rules.is_empty()
            && rules == off.doc("Role", NAME).rules()
            && !rules
                .iter()
                .any(|rule| rule.contains("[secrets") || rule.contains(", secrets")),
    );
}

/// The revocation list is off unless the deployment names a URL. On, the file carries the three keys and the policy opens the
/// endpoint's port (ANR-1373).
fn revocation(helm: &Helm, t: &mut Report) -> Result<()> {
    for (what, values, lines, port) in [
        (
            "api.workload.crl on: the file carries the URL and the two bounds, and the policy opens the endpoint's port",
            &["api.workload.crlUrl=https://openbao.example.com/v1/pki/crl"][..],
            [
                r"crlUrl: https://openbao\.example\.com/v1/pki/crl",
                "crlRefreshSecs: 600$",
                "crlMaxAgeSecs: 7200$",
            ],
            "port: 443$",
        ),
        (
            "api.workload.crl on: an http URL to a cluster-internal Service renders its port and its own bounds",
            &[
                "api.workload.crlUrl=http://openbao.openbao.svc:8200/v1/pki/crl",
                "api.workload.crlRefreshSecs=60",
                "api.workload.crlMaxAgeSecs=180",
            ],
            [
                r"crlUrl: http://openbao\.openbao\.svc:8200/v1/pki/crl",
                "crlRefreshSecs: 60$",
                "crlMaxAgeSecs: 180$",
            ],
            "port: 8200$",
        ),
    ] {
        let r = helm.render(&[&[VALUES], values].concat())?;
        t.check(
            what,
            file(&r).has(&lines)
                && matches!(&r.egress(NAME)[..], [_, _, _, list]
                    if list.has(&[port]) && list.lacks(&["^      to:$"])),
        );
    }
    Ok(())
}

/// Three modes: dnsSan, uriSan and spiffe (reserved). With no identity block the older `clients` are the source, in mode uriSan.
fn identity(helm: &Helm, off: &Render, on: &Render, t: &mut Report) -> Result<()> {
    let dns = file(&helm.render(&[DNS_SAN])?);
    t.check(
        "api.workload in mode dnsSan (AD-077, ANR-1482): the file holds workloadClientsMode: dnsSan and dnsSan entries with the right shape",
        dns.has(&[
            "workloadClientsMode: dnsSan$",
            r"dnsSan: orchestrator\.agents\.svc$",
            r"dnsSan: staff\.agents\.svc$",
            r"dnsSan: watcher\.agents\.svc$",
        ]) && dns.lacks(&["spiffeId:"]),
    );
    t.check(
        "api.workload with the legacy clients (default): the file holds workloadClientsMode: uriSan and spiffeId entries, and no dnsSan",
        file(on).has(&[
            "workloadClientsMode: uriSan$",
            "spiffeId: spiffe://another/ns/another-agents/sa/orchestrator$",
        ]) && file(on).lacks(&["dnsSan:"]),
    );
    t.check(
        "api.workload off (the default): workloadClientsMode is never written, no clients are written",
        file(off).lacks(&["workloadClientsMode|workloadClients:"]),
    );
    Ok(())
}
