//! Traces (slice K5): `otel` (the operator) and `api.otel` (the API). Off by default, and then not a trace of them; on, the traces are in
//! each file, a headers file comes from a Secret volume (never a variable), a CA bundle from a ConfigMap, and egress goes to the named
//! collector peers and nowhere else. Signing (AD-063) is here too: its settings only.

use anyhow::Result;

use super::helm::{Doc, Helm, Render};
use super::otel_values::{ALONE, API_ON, API_OTEL, ON, OTEL, WITH_API};
use super::{API, Report, cases};

const VALUES: &str = "tests/otel.values.yaml";
const API_NAME: &str = "aap-operator-api";
const GONE: &str = "OTEL_|AAP_OTEL_|otel-headers|otel-ca|POD_NAMESPACE|port: 4318|/aap/otel";
/// What names a headers file: none is there without a headers Secret.
const HEADERS: &str = "otel-headers|AAP_OTEL_HEADERS_FILE";

fn pod(render: &Render, name: &str) -> Doc {
    render.doc("Deployment", name)
}

fn file(render: &Render, name: &str) -> Doc {
    render.doc("ConfigMap", name)
}

fn egress(render: &Render, name: &str) -> Vec<Doc> {
    render.doc("NetworkPolicy", name).items("  egress:")
}

pub fn run(helm: &Helm, report: &mut Report) -> Result<()> {
    off(helm, report)?;
    let on = helm.render(&[VALUES])?;
    sections(&on, report);
    headers(helm, &on, report)?;
    certificate(helm, &on, report)?;
    operator_policy(helm, &on, report)?;
    api_policy(helm, &on, report)?;
    api_file(helm, &on, report)?;
    rights(helm, &on, report)?;
    cases::run(helm, report, API_NAME, &[], ALONE)?;
    cases::run(helm, report, API_NAME, &[API], WITH_API)?;
    cases::run(helm, report, API_NAME, &ON, OTEL)?;
    cases::run(helm, report, API_NAME, &API_ON, API_OTEL)
}

fn off(helm: &Helm, t: &mut Report) -> Result<()> {
    for (what, values) in [
        ("the default", &[][..]),
        ("netcup", &["examples/netcup.values.yaml"]),
        ("secret", &["tests/secret.values.yaml"]),
        ("api", &[API]),
        ("run pods", &["tests/runpods.values.yaml"]),
    ] {
        let r = helm.render(values)?;
        t.check(
            &format!("otel off ({what}): not a trace of it (no variable, volume, mount, POD_NAMESPACE or rule on 4318)"),
            r.lacks(GONE),
        );
        t.check(
            &format!("signing off ({what}): not a key of the operator's file"),
            r.lacks("signing"),
        );
    }
    t.check(
        "api off: api.otel is not rendered",
        helm.render(&[
            "api.otel.enabled=true",
            "api.otel.endpoint=http://c:4318/v1/traces",
        ])?
        .lacks(&format!("{GONE}|{API_NAME}")),
    );
    Ok(())
}

/// The operator reads `otel.*` into its configuration file, the API reads `api.otel.*` into its own, and neither the other's.
fn sections(r: &Render, t: &mut Report) {
    let operator = file(r, "aap-operator");
    let api = file(r, API_NAME);
    let operator_pod = pod(r, "aap-operator");
    let api_pod = pod(r, API_NAME);
    t.check(
        "otel: the operator's file has the section of otel.*, one endpoint, and nothing of api.otel",
        operator.has(&[
            r#"endpoint: "https://otel-collector\.observability\.svc:4318/v1/traces""#,
            "^        sampler: traceidratio$",
            "^        samplerRatio: 0.25$",
            "deployment.environment.name: prod",
            "k8s.cluster.name: netcup",
            "service.namespace: another-agentic",
        ]) && operator.count("^        endpoint:") == 1
            && operator.lacks(&[r"otel-gateway|otel-api-|bundle\.pem"]),
    );
    t.check(
        "otel: the API's file has the section of api.otel.*, one endpoint, and its pod nothing of otel",
        api.has(&[
            r"endpoint: https://otel-gateway\.observability\.svc:4319/v1/traces",
            "sampler: always_on",
        ]) && api.count("^        endpoint:") == 1
            && api_pod.has(&["otel-api-headers", "otel-api-ca"])
            && api_pod.lacks(&["otel-collector|otel-operator-|k8s.cluster.name"]),
    );
    // Both take the resource's identity from the downward API, once each; no variable of the exporter is left (ANR-970).
    t.check(
        "otel: neither pod has an OTEL_ variable; POD_NAME is there once, and POD_NAMESPACE from the downward API",
        [&operator_pod, &api_pod].iter().all(|pod| {
            pod.lacks(&["OTEL_"])
                && pod.count("name: POD_NAME$") == 1
                && pod.has(&["name: POD_NAMESPACE", "fieldPath: metadata.namespace"])
        }),
    );
}

/// The entry of a list whose first or later line names it.
fn mount(deployment: &Doc, name: &str) -> Option<Doc> {
    deployment
        .items("          volumeMounts:")
        .into_iter()
        .find(|m| m.has(&[&format!("name: {name}$")]))
}

fn headers(helm: &Helm, r: &Render, t: &mut Report) -> Result<()> {
    let operator = pod(r, "aap-operator");
    let api = pod(r, API_NAME);
    t.check(
        "otel: the operator's file names the header, and the mounted file its value",
        file(r, "aap-operator").has(&[
            "^        headers:$",
            r#"^          "authorization":$"#,
            "^            file: /var/run/secrets/aap/otel/headers$",
        ]),
    );
    t.check(
        "otel: the headers are a Secret volume (0440), of the operator and of the API",
        operator.has(&[
            "secretName: otel-operator-headers",
            "defaultMode: 288",
            "key: headers",
            "path: headers",
        ]) && api.has(&[
            "secretName: otel-api-headers",
            "defaultMode: 288",
            "key: token",
        ]),
    );
    t.check(
        "otel: the headers are mounted read-only, in both pods",
        [&operator, &api].iter().all(|pod| {
            mount(pod, "otel-headers")
                .is_some_and(|m| m.has(&["mountPath: /var/run/secrets/aap/otel", "readOnly: true"]))
        }),
    );
    t.check(
        "otel: no OTEL_EXPORTER_OTLP_HEADERS, no secretKeyRef, no Secret rendered and no token-looking value",
        r.lacks("OTEL_EXPORTER_OTLP_HEADERS|secretKeyRef|^kind: Secret$")
            && r.lacks("(ghp_|github_pat_|gho_|sk-[A-Za-z0-9]{8}|-----BEGIN|AKIA[0-9A-Z]{16}|xox[bp]-|eyJ[A-Za-z0-9_-]{20})"),
    );
    let without = helm.render(&[
        VALUES,
        "api.otel.headersSecret.name=",
        "api.otel.headersSecret.key=",
    ])?;
    t.check(
        "otel: the API pod gets an fsGroup only to read its headers file",
        api.part("      securityContext:")
            .count("^        fsGroup: 65532$")
            == 1
            && pod(&without, API_NAME).lacks(&["fsGroup"]),
    );
    Ok(())
}

fn certificate(helm: &Helm, r: &Render, t: &mut Report) -> Result<()> {
    let operator = pod(r, "aap-operator");
    let api = pod(r, API_NAME);
    let read_only = |pod: &Doc| {
        mount(pod, "otel-ca")
            .is_some_and(|m| m.has(&["mountPath: /etc/aap/otel/ca", "readOnly: true"]))
    };
    t.check(
        "otel: the CA bundle is a read-only ConfigMap mount and the file names its path, of the operator and of the API",
        file(r, "aap-operator").has(&["^        certificate: /etc/aap/otel/ca/ca.pem$"])
            && operator.has(&["name: otel-operator-ca", "key: ca.pem", "path: ca.pem"])
            && file(r, API_NAME).has(&["certificate: /etc/aap/otel/ca/ca.pem"])
            && api.has(&["name: otel-api-ca", "key: bundle.pem"])
            && read_only(&operator)
            && read_only(&api),
    );

    let r = helm.render(&ON)?;
    let operator = file(&r, "aap-operator");
    t.check(
        "otel: with no headers Secret and no CA ConfigMap the file names neither, and the pod has no volume for them",
        operator.has(&[r#"^        endpoint: "http://c:4318/v1/traces"$"#])
            && operator.lacks(&["^        headers:$|^        certificate:$|resourceAttributes"])
            && pod(&r, "aap-operator").lacks(&[HEADERS, "otel-ca|OTEL_"]),
    );

    // A collector on a private CA that wants no token: the file names the certificate and the volume mounts it, or the pod names a file
    // that is not there.
    for (name, on, values) in [
        (
            "aap-operator",
            &ON[..],
            [
                "otel.endpoint=https://c:4318/v1/traces",
                "otel.certificate.configMap=only-ca",
                "otel.certificate.key=ca.pem",
            ],
        ),
        (
            API_NAME,
            &API_ON,
            [
                "api.otel.endpoint=https://c:4318/v1/traces",
                "api.otel.certificate.configMap=only-ca",
                "api.otel.certificate.key=ca.pem",
            ],
        ),
    ] {
        let r = helm.render(&[on, &values].concat())?;
        let pod = pod(&r, name);
        t.check(
            &format!("otel ({name}): a CA bundle with no headers Secret still gets its volume and mount, and no headers volume"),
            file(&r, name).has(&["^        certificate: /etc/aap/otel/ca/ca.pem$"])
                && pod.has(&["name: only-ca$"])
                && read_only(&pod)
                && pod.lacks(&[HEADERS]),
        );
    }
    Ok(())
}

/// The operator's policy has one rule (the API server); with otel on it has DNS and the collector too, each with a `to`.
fn operator_policy(helm: &Helm, on: &Render, t: &mut Report) -> Result<()> {
    t.check(
        "otel off: the operator's NetworkPolicy has one egress rule",
        egress(&helm.render(&[])?, "aap-operator").len() == 1,
    );
    t.check(
        "otel on: the operator's NetworkPolicy has three (API server, DNS, the collector), the DNS and collector rules each with a to, the collector's on its port alone",
        matches!(&egress(on, "aap-operator")[..], [server, dns, collector]
            if server.has(&["port: 443", "port: 6443"])
                && server.lacks(&["^      to:"])
                && dns.has(&["port: 53", "protocol: UDP", "protocol: TCP", "^      to:", "k8s-app: kube-dns"])
                && collector.has(&["port: 4318", "^      to:", "observability", "opentelemetry-collector"])
                && collector.lacks(&["port: 53|port: 443|ipBlock"])),
    );
    // A rule that names a port of the collector or of DNS has a `to`: none is open egress.
    let open: Vec<_> = ["aap-operator", API_NAME]
        .iter()
        .flat_map(|name| egress(on, name))
        .filter(|rule| rule.has(&["port: (4318|4319|53)$"]) && !rule.has(&["^      to:"]))
        .collect();
    t.check(
        "otel: no egress rule of the collector, the DNS or the API's collector is without a to",
        open.is_empty(),
    );
    Ok(())
}

fn api_policy(helm: &Helm, on: &Render, t: &mut Report) -> Result<()> {
    let rules = egress(on, API_NAME);
    t.check(
        "otel: the API's NetworkPolicy has three egress rules off and four on, the fourth to api.otel.to on api.otel.ports (and not the operator's)",
        egress(&helm.render(&[API])?, API_NAME).len() == 3
            && rules.len() == 4
            && rules[3].has(&["port: 4319", "^      to:", "otel-gateway"])
            && rules[3].lacks(&["port: 4318|opentelemetry-collector|port: 443|port: 53"]),
    );
    Ok(())
}

fn api_file(helm: &Helm, on: &Render, t: &mut Report) -> Result<()> {
    // values.yaml holds `samplerRatio: "1"`, a string, and `OtlpSection.samplerRatio` is an `f64`: a quoted ratio makes the API refuse the
    // file and crash-loop (the review of ANR-970 found it). The chart writes a number.
    let r = helm.render(
        &[
            &API_ON[..],
            &[
                "api.otel.sampler=traceidratio",
                "api.otel.samplerRatio=0.05",
            ],
        ]
        .concat(),
    )?;
    t.check(
        "api.otel: a traceidratio ratio is a number in the file, not the string values.yaml holds (ANR-970 review)",
        file(&r, API_NAME).has(&["^        sampler: traceidratio$", "^        samplerRatio: 0.05$"]),
    );
    let off = helm.render(&[VALUES, "api.otel.enabled=false", "otel.enabled=false"])?;
    t.check(
        "otel: the API's configuration file names the traces with api.otel on, and has no telemetry section with it off (ANR-970)",
        file(on, API_NAME).has(&["^    telemetry:$", "endpoint: https://otel-gateway"])
            && file(&off, API_NAME).lacks(&["telemetry"]),
    );
    Ok(())
}

fn rights(helm: &Helm, on: &Render, t: &mut Report) -> Result<()> {
    let rules = on.doc("Role", "aap-operator").rules();
    t.check(
        "otel: the operator's Role is what it was (the kubelet resolves the Secret and the ConfigMap) and still names no Secret",
        !rules.is_empty()
            && rules == helm.render(&[])?.doc("Role", "aap-operator").rules()
            && !rules.iter().any(|r| r.to_lowercase().contains("secrets")),
    );
    Ok(())
}
