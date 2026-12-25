//! The pod-minute meter (AD-069): off by default and then not a trace of it. On, the file's `metering` section, the broker's bearer as
//! a mounted file, and DNS plus exactly the listed broker and collector peers, each on its own port.

use anyhow::Result;

use super::helm::{Helm, Render};
use super::metering_values::{ALONE, NO_TOKEN, WITH_VALUES};
use super::{Report, cases};

const VALUES: &str = "tests/metering.values.yaml";
const OPERATOR: &str = "aap-operator";

fn on(helm: &Helm, values: &[&str]) -> Result<Render> {
    helm.render(&[&[VALUES], values].concat())
}

pub fn run(helm: &Helm, report: &mut Report) -> Result<()> {
    let off = helm.render(&[])?;
    report.check(
        "metering off (the default): no key of the file, volume, mount or egress rule of it",
        off.lacks("metering|broker-token") && off.egress(OPERATOR).len() == 1,
    );
    let r = on(helm, &[])?;
    section(helm, &r, report)?;
    egress(helm, &r, report)?;
    certificate(helm, &r, report)?;
    cases::run(helm, report, OPERATOR, &[], ALONE)?;
    cases::run(helm, report, OPERATOR, &[VALUES], WITH_VALUES)?;
    cases::run(helm, report, OPERATOR, &[VALUES], NO_TOKEN)
}

fn section(helm: &Helm, r: &Render, t: &mut Report) -> Result<()> {
    t.check(
        "metering on: the file's metering section, and the broker's bearer as a file from the named Secret key",
        r.doc("ConfigMap", OPERATOR).has(&[
            "^    metering:$",
            "^      enabled: true$",
            r#"^      source: "example-operator"$"#,
            "^      periodSecs: 20$",
            r#"^        url: "http://orchestrator.agents.svc:8080"$"#,
            "^        timeoutSecs: 4$",
            "^          file: /var/run/secrets/aap/metering/broker-token$",
            r#"^        endpoint: "http://usage-collector.observability.svc:4318"$"#,
            "^        queue: 2048$",
            "^        batch: 256$",
            "^        intervalSecs: 3$",
            "^        timeoutSecs: 8$",
        ]) && r.doc("Deployment", OPERATOR).has(&[
            "name: metering-token",
            "secretName: meter-broker-token",
            "mountPath: /var/run/secrets/aap/metering",
            "key: bearer",
            "path: broker-token",
        ]),
    );
    let other = on(helm, &["metering.broker.tokenSecret.key=other-key"])?;
    t.check(
        "metering on: the Secret's key is the one named, and no key or name of the Secret is in the file (only the mounted path)",
        other
            .doc("Deployment", OPERATOR)
            .has(&["key: other-key"])
            && other
                .doc("ConfigMap", OPERATOR)
                .lacks(&["other-key|meter-broker-token|tokenSecret"]),
    );
    Ok(())
}

fn egress(helm: &Helm, r: &Render, t: &mut Report) -> Result<()> {
    t.check(
        "metering on: egress is DNS, the broker's peers on the broker's port and the collector's peers on the collector's, nothing wider",
        matches!(&r.egress(OPERATOR)[..], [_, dns, broker, collector]
            if dns.has(&["port: 53", "k8s-app: kube-dns"])
                && broker.has(&[
                    "port: 8080$",
                    "^      to:",
                    "kubernetes.io/metadata.name: agents",
                    "app.kubernetes.io/name: orchestrator",
                ])
                && broker.lacks(&[r"port: 53|port: 4318|ipBlock|0\.0\.0\.0/0"])
                && collector.has(&[
                    "port: 4318$",
                    "^      to:",
                    "kubernetes.io/metadata.name: observability",
                    "app.kubernetes.io/name: usage-collector",
                ])
                && collector.lacks(&[r"port: 53|port: 8080|ipBlock|0\.0\.0\.0/0"])),
    );
    let ports = on(
        helm,
        &["metering.broker.port=9000", "metering.collector.port=4000"],
    )?;
    t.check(
        "metering on: each egress port is the one its value says",
        matches!(&ports.egress(OPERATOR)[..], [_, _, broker, collector]
            if broker.has(&["port: 9000$"]) && collector.has(&["port: 4000$"])),
    );
    let open = on(
        helm,
        &["networkPolicy.enabled=false", "json:metering.dns=null"],
    )?;
    t.check(
        "metering on with the NetworkPolicy off needs no DNS peers and renders no policy",
        !open.doc("NetworkPolicy", OPERATOR).exists(),
    );
    Ok(())
}

/// `metering.collector.caFile` is a ConfigMap reference, as `otel.certificate` is (ANR-1194).
fn certificate(helm: &Helm, r: &Render, t: &mut Report) -> Result<()> {
    t.check(
        "metering on, no caFile: the file and the pod hold nothing of caFile",
        r.doc("ConfigMap", OPERATOR).lacks(&["caFile:"])
            && r.doc("Deployment", OPERATOR).lacks(&["metering-ca"]),
    );
    // The key is deliberately not `ca.pem`: the mount names the item `ca.pem`, so the file's path is fixed whatever the key is.
    let r = on(
        helm,
        &[
            "metering.collector.endpoint=https://usage-collector.observability.svc:4318",
            "metering.collector.caFile.configMap=ca-only",
            "metering.collector.caFile.key=bundle.pem",
        ],
    )?;
    let pod = r.doc("Deployment", OPERATOR);
    t.check(
        "metering on with caFile: the file names the bundle's path, the pod mounts it read-only from the named ConfigMap",
        r.doc("ConfigMap", OPERATOR)
            .has(&["caFile: /etc/aap/metering/ca/ca.pem"])
            && pod.has(&["name: ca-only", "key: bundle.pem", "path: ca.pem"])
            && pod.items("          volumeMounts:").iter().any(|m| {
                m.has(&[
                    "name: metering-ca$",
                    "mountPath: /etc/aap/metering/ca",
                    "readOnly: true",
                ])
            }),
    );
    Ok(())
}
