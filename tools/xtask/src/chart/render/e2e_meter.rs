//! The end-to-end of the pod-minute meter: tests/e2e/meter.values.yaml, as meter-e2e.sh installs it (the stubs' address and ports on the
//! runner), and the script, the stubs and the run pod, read as text.

use anyhow::Result;

use super::Report;
use super::e2e::{IMAGE, text};
use super::helm::{Helm, Render};
use crate::util::Cmd;

const OPERATOR: &str = "aap-operator";

pub fn run(helm: &Helm, report: &mut Report) -> Result<()> {
    let r = helm.render_in(
        "aap-e2e-meter",
        &[&["tests/e2e/meter.values.yaml"], &IMAGE[..]].concat(),
    )?;
    values(&r, report);
    files(helm, report)
}

fn values(r: &Render, t: &mut Report) {
    let file = r.doc("ConfigMap", OPERATOR);
    t.check(
        "meter e2e: the values turn the meter on (period 5, the broker's file, the collector's endpoint) and run pods on with the one admitted node type",
        file.has(&[
            "^    metering:$",
            "^      enabled: true$",
            r#"^      source: "aap-operator"$"#,
            "^      periodSecs: 5$",
            "^      broker:$",
            r#"^        url: "http://172.18.0.1:18080"$"#,
            "^        token:$",
            "^          file: /var/run/secrets/aap/metering/broker-token$",
            "^      collector:$",
            r#"^        endpoint: "http://172.18.0.1:14318"$"#,
            "^    runPods:$",
            "^      nodeType:$",
            "^        admitted:$",
            "^        - standard$",
            "^        labelKey: aap-e2e/node-type$",
        ]),
    );
    t.check(
        "meter e2e: runPods.nodeType admits exactly one value (the meter reads a run pod's node type from its node affinity, and with none or several it knows no line)",
        file.part("      nodeType:").count("^        - ") == 1,
    );
    t.check(
        "meter e2e: the operator mounts the broker's bearer from meter-broker-token/token at /var/run/secrets/aap/metering",
        r.doc("Deployment", OPERATOR).has(&[
            "name: metering-token",
            "mountPath: /var/run/secrets/aap/metering",
            "secretName: meter-broker-token",
            "- key: token",
            "path: broker-token",
        ]),
    );
    t.check(
        "meter e2e: the operator's policy is DNS and exactly the runner's address on the broker's and the collector's ports (four egress rules)",
        matches!(&r.egress(OPERATOR)[..], [_, dns, broker, collector]
            if dns.has(&["port: 53$", "k8s-app: kube-dns"])
                && broker.has(&["cidr: 172.18.0.1/32", "port: 18080$"])
                && collector.has(&["cidr: 172.18.0.1/32", "port: 14318$"])),
    );
}

fn files(helm: &Helm, t: &mut Report) -> Result<()> {
    let script = text(helm, "meter-e2e.sh")?;
    t.check(
        "meter e2e: the script's namespace, label, node type, run pod and run id are the values' and the fixtures', and it overrides the placeholders with the stubs' address and ports",
        script.lines(&["ns=${AAP_E2E_NAMESPACE:-aap-e2e-meter}", "made_by=meter-e2e"])
            && script.has(&[
                "^node_type_key=aap-e2e/node-type ",
                "^node_type_value=standard ",
                "^pod=e2e-meter-run ",
                "^run_id=e2e-meter-run-1 ",
            ])
            && script.says(&[
                "kind-*) ;;",
                "export HELM_KUBECONTEXT=",
                "meter-stubs.mjs",
                "meter-stubs: ready",
                "metering.broker.url=$broker_url",
                "metering.broker.port=$broker_port",
                "metering.collector.endpoint=$collector_url",
                "metering.collector.port=$collector_port",
                r#"metering.broker.to=[{\"ipBlock\""#,
                r#"metering.collector.to=[{\"ipBlock\""#,
            ]),
    );
    // The stubs print these words with the prefix `meter-stubs: ` of their log.
    t.check(
        "meter e2e: the stubs' readiness and port lines are the ones the script waits for and parses, and both name the broker's route and the collector's",
        text(helm, "meter-stubs.mjs")?.says(&[
            r#"log("ready")"#,
            "broker listening on 0.0.0.0:",
            "collector listening on 0.0.0.0:",
            "internal/runs",
            "v1/logs",
        ]) && script.says(&[
            "meter-stubs: ready",
            "meter-stubs: broker listening on 0",
            "meter-stubs: collector listening on 0",
            "internal/runs",
            "v1/logs",
        ]),
    );
    t.check(
        "meter e2e: the run pod carries the facts the meter reads (the coder's labels, the 12-hex label and the run-id annotation, the size weight 1, the admitted node type) and runs sleep 90 on the stand-in",
        text(helm, "meter-run.yaml")?.lines(&[
            "    aap-e2e/made-by: meter-e2e",
            "    app.kubernetes.io/managed-by: adam-agent",
            "    app.kubernetes.io/component: run",
            "    app.kubernetes.io/instance: e2e-meter",
            "    app.kubernetes.io/name: e2e-meter-run",
            r#"    adam.vymalo.com/run: "0123456789ab""#,
            "    adam.vymalo.com/run-id: e2e-meter-run-1",
            r#"    agents.vymalo.com/size-weight: "1""#,
            "              - key: aap-e2e/node-type",
            r#"      command: ["sleep", "90"]"#,
            "      image: aap-stub:ci",
        ]),
    );
    let (code, _, _) = Cmd::new("sh")
        .arg("-n")
        .arg(helm.chart().join("tests/e2e/meter-e2e.sh"))
        .capture()?;
    t.check(
        "meter e2e: the script is a shell script sh can read",
        code == 0,
    );
    Ok(())
}
