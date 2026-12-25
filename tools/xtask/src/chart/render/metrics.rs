//! ServiceMonitors and the metrics of the API (K4), its autoscaling (ANR-1553) and the Grafana dashboards (ANR-1547): off by default
//! and then not a trace; on, exactly these objects.

use anyhow::Result;

use super::helm::{Doc, Helm, NAMESPACE, Render};
use super::metrics_values::{ALONE, WITH_API};
use super::{API, Report, cases};

const VALUES: &str = "tests/metrics.values.yaml";
const API_NAME: &str = "aap-operator-api";
const API_METRICS: &str = "aap-operator-api-metrics";
const PROMETHEUS: &str = r#"[{"namespaceSelector":{"matchLabels":{"kubernetes.io/metadata.name":"monitoring"}},"podSelector":{"matchLabels":{"app.kubernetes.io/name":"prometheus"}}}]"#;

pub fn run(helm: &Helm, report: &mut Report) -> Result<()> {
    off(helm, report)?;
    operator(helm, report)?;
    api_port(helm, report)?;
    api_monitor(helm, report)?;
    autoscaling(helm, report)?;
    dashboards(helm, report)?;
    cases::run(helm, report, API_NAME, &[], ALONE)?;
    cases::run(helm, report, API_NAME, &[API], WITH_API)
}

fn off(helm: &Helm, t: &mut Report) -> Result<()> {
    for (what, values) in [
        ("defaults", &[][..]),
        ("netcup", &["examples/netcup.values.yaml"]),
        ("api on, tests/api.values.yaml", &[API]),
        (
            "api off: an API ServiceMonitor is neither rendered nor checked",
            &["api.metrics.serviceMonitor.enabled=true"],
        ),
    ] {
        t.check(
            &format!("K4 off ({what}): no ServiceMonitor, no scrape label, no metricsListen"),
            helm.render(values)?.lacks(
                r"^kind: ServiceMonitor$|monitoring\.coreos\.com|aap\.vymalo\.com/scrape|metricsListen",
            ),
        );
    }
    let r = helm.render(&[API])?;
    t.check(
        "K4 off (api on): the API's Service is the one it was, with no metrics Service beside it",
        r.lacks(API_METRICS) && r.doc("Service", API_NAME).lacks(&["name: metrics"]),
    );
    t.check(
        "no HPA is rendered by default",
        r.lacks("^kind: HorizontalPodAutoscaler"),
    );
    t.check(
        "dashboards off: no Grafana object is rendered",
        r.lacks("GrafanaFolder|GrafanaDashboard|grafana.integreatly.org"),
    );
    Ok(())
}

/// What the monitor's selector asks for is what the Service is: every label it selects by is one of the Service's, and every port it
/// scrapes is the name of one of the Service's. A search for the label somewhere in the render would pass when the two disagree.
fn selects(render: &Render, monitor: &str, service: &str) -> bool {
    let monitor = render.doc("ServiceMonitor", monitor);
    let service = render.doc("Service", service);
    let trimmed = |doc: &Doc, start: &str| -> Vec<String> {
        doc.block(start)
            .iter()
            .map(|l| l.trim().to_string())
            .collect()
    };
    let wanted = trimmed(&monitor, "    matchLabels:");
    let labels = trimmed(&service, "  labels:");
    let first = |doc: &Doc, start: &str, key: &str| -> Vec<String> {
        doc.items(start)
            .iter()
            .filter_map(|entry| {
                Some(
                    entry
                        .0
                        .trim_start()
                        .strip_prefix(key)?
                        .lines()
                        .next()?
                        .into(),
                )
            })
            .collect()
    };
    let scraped = first(&monitor, "  endpoints:", "- port: ");
    let ports = first(&service, "  ports:", "- name: ");
    !wanted.is_empty()
        && scraped.len() == 1
        && wanted.iter().all(|l| labels.contains(l))
        && scraped.iter().all(|p| ports.contains(p))
}

fn operator(helm: &Helm, t: &mut Report) -> Result<()> {
    let peers = format!("json:networkPolicy.metrics.allowFrom={PROMETHEUS}");
    let on = ["metrics.serviceMonitor.enabled=true", &peers];
    let r = helm.render(
        &[
            &on[..],
            &[
                "metrics.serviceMonitor.interval=1m",
                "metrics.serviceMonitor.labels.release=prom",
            ],
        ]
        .concat(),
    )?;
    t.check(
        "the operator's ServiceMonitor is on the port metrics of the release's namespace, with the interval and labels",
        r.doc("ServiceMonitor", "aap-operator").has(&[
            "apiVersion: monitoring.coreos.com/v1",
            "release: prom",
            "interval: 1m",
            "port: metrics",
            "path: /metrics",
            "aap.vymalo.com/scrape: metrics",
            "app.kubernetes.io/name: aap-operator",
            &format!("- {NAMESPACE}"),
        ]),
    );
    // The metrics Service, and not the registry's.
    t.check(
        "the operator's ServiceMonitor selects the metrics Service by the label it alone carries",
        selects(&r, "aap-operator", "aap-operator-metrics")
            && r.doc("Service", "aap-operator-metrics").has(&[
                "aap.vymalo.com/scrape: metrics",
                "name: metrics",
                "port: 9090",
            ])
            && Doc(r.0.clone()).count("^ *aap.vymalo.com/scrape: metrics") == 2,
    );
    t.check(
        "the operator's NetworkPolicy lets the Prometheus pods in on 9090",
        helm.render(&on)?
            .doc("NetworkPolicy", "aap-operator")
            .has(&["monitoring", "port: 9090"]),
    );
    Ok(())
}

/// The port is exposed only for who is named, or for a ServiceMonitor.
fn api_port(helm: &Helm, t: &mut Report) -> Result<()> {
    let peers = format!("json:api.metrics.allowFrom={PROMETHEUS}");
    let r = helm.render(&[API, &peers])?;
    t.check(
        "api.metrics.allowFrom exposes the port: a Service, a container port and the file's metricsListen, and no ServiceMonitor",
        r.doc("Service", API_METRICS).has(&[
            "aap.vymalo.com/scrape: metrics",
            "name: metrics",
            "port: 9090",
            "targetPort: metrics",
        ]) && r
            .doc("Deployment", API_NAME)
            .has(&["name: metrics", "containerPort: 9090"])
            && r.doc("ConfigMap", API_NAME)
                .has(&["metricsListen: 0.0.0.0:9090"])
            && r.lacks("^kind: ServiceMonitor$"),
    );
    let ingress = r.doc("NetworkPolicy", API_NAME).items("  ingress:");
    t.check(
        "api.metrics.allowFrom is a policy rule for those peers alone: two ingress rules, the edge on the API port, the named peers on 9090 and on nothing else",
        matches!(&ingress[..], [edge, metrics]
            if edge.has(&["port: 8080$"]) && edge.lacks(&["port: 9090", "monitoring"])
                && metrics.has(&["monitoring", "port: 9090$"]) && metrics.lacks(&["port: 8080"])),
    );
    let r = helm.render(&[API, &peers, "api.metrics.port=9191"])?;
    t.check(
        "api.metrics.port is the Service's, the container's, the file's and the policy's",
        r.doc("Service", API_METRICS).has(&["port: 9191"])
            && r.doc("ConfigMap", API_NAME)
                .has(&["metricsListen: 0.0.0.0:9191"])
            && r.doc("Deployment", API_NAME).has(&["containerPort: 9191"])
            && r.doc("NetworkPolicy", API_NAME).has(&["port: 9191"]),
    );
    Ok(())
}

fn api_monitor(helm: &Helm, t: &mut Report) -> Result<()> {
    let r = helm.render(&[
        API,
        "api.metrics.serviceMonitor.enabled=true",
        &format!("json:api.metrics.allowFrom={PROMETHEUS}"),
        "api.metrics.serviceMonitor.interval=15s",
        "api.metrics.serviceMonitor.labels.release=prom",
    ])?;
    t.check(
        "the API's ServiceMonitor is on the port metrics of the release's namespace, with the interval and labels",
        r.doc("ServiceMonitor", API_NAME).has(&[
            "apiVersion: monitoring.coreos.com/v1",
            "release: prom",
            "interval: 15s",
            "port: metrics",
            "path: /metrics",
            "aap.vymalo.com/scrape: metrics",
            "app.kubernetes.io/component: api",
            &format!("- {NAMESPACE}"),
        ]),
    );
    t.check(
        "the API's ServiceMonitor selects its metrics Service (and not the API's own, which has no scrape label)",
        selects(&r, API_NAME, API_METRICS)
            && r.doc("Service", API_NAME)
                .lacks(&["aap.vymalo.com/scrape"])
            && r.doc("Service", API_METRICS)
                .has(&["aap.vymalo.com/scrape: metrics"]),
    );
    t.check(
        "the API's ServiceMonitor, with peers named, renders the policy rule too",
        r.doc("NetworkPolicy", API_NAME).has(&["port: 9090"]),
    );

    let r = helm.render(&[VALUES])?;
    let schema = helm.read("tests/schemas/monitoring.coreos.com/servicemonitor_v1.json")?;
    t.check(
        "tests/metrics.values.yaml (both ServiceMonitors, every metrics value set, the schema vendored for kubeconform) renders what CI validates",
        r.doc("ServiceMonitor", "aap-operator")
            .has(&["port: metrics", "interval: 1m"])
            && r.doc("ServiceMonitor", API_NAME).has(&["interval: 15s"])
            && r.doc("ConfigMap", API_NAME)
                .has(&["metricsListen: 0.0.0.0:9191"])
            && !schema.is_empty(),
    );
    Ok(())
}

/// On, an HPA owns the count and the Deployment renders no `replicas` at all, so a GitOps sync and the HPA cannot fight over it (no Argo
/// `ignoreDifferences` needed).
fn autoscaling(helm: &Helm, t: &mut Report) -> Result<()> {
    let on = "api.autoscaling.enabled=true";
    let r = helm.render(&[API, on])?;
    t.check(
        "api.autoscaling renders an HPA for the API, min 1, max 3 and a CPU target of 80 by default",
        r.doc("HorizontalPodAutoscaler", API_NAME).has(&[
            "minReplicas: 1",
            "maxReplicas: 3",
            "averageUtilization: 80",
            "name: cpu",
            "kind: Deployment",
            "name: aap-operator-api",
        ]),
    );
    t.check(
        "with api.autoscaling on the API's Deployment renders no replicas: the HPA owns the count",
        r.doc("Deployment", API_NAME).lacks(&["^  replicas:"]),
    );
    t.check(
        "api.autoscaling carries the bounds it is given",
        helm.render(&[
            API,
            on,
            "api.autoscaling.minReplicas=2",
            "api.autoscaling.maxReplicas=5",
            "api.autoscaling.targetCPUUtilizationPercentage=60",
        ])?
        .doc("HorizontalPodAutoscaler", API_NAME)
        .has(&["minReplicas: 2", "maxReplicas: 5", "averageUtilization: 60"]),
    );
    let r = helm.render(&[API, "json:api.autoscaling=null"])?;
    t.check(
        "api.autoscaling: null is off, not an error: no HPA and the Deployment keeps its replicas",
        r.lacks("^kind: HorizontalPodAutoscaler")
            && r.doc("Deployment", API_NAME).has(&["^  replicas:"]),
    );
    Ok(())
}

/// The chart ships `dashboards/` (tools/dashboards writes the JSON) and renders the Grafana operator's objects over it.
fn dashboards(helm: &Helm, t: &mut Report) -> Result<()> {
    let r = helm.render(&["tests/dashboards.values.yaml"])?;
    t.check(
        "tests/dashboards.values.yaml: the folder, with the instance selector and the label",
        r.doc("GrafanaFolder", "aap-operator-dashboards").has(&[
            r#"title: "another-platform""#,
            "dashboards: grafana",
            "grafana.com/folder: another-platform",
        ]),
    );
    for (name, file) in [
        ("aap-operator-operator", "dashboards/operator.json"),
        ("aap-operator-api", "dashboards/api.json"),
    ] {
        let dashboard = r.doc("GrafanaDashboard", name);
        t.check(
            &format!("{name}: a dashboard in that folder, on that instance"),
            dashboard.has(&["folderRef: aap-operator-dashboards", "dashboards: grafana"]),
        );
        // Its uid is in the JSON, so the whole block is the file.
        let json: String = dashboard
            .block("  json: |")
            .iter()
            .flat_map(|l| [l.strip_prefix("    ").unwrap_or(l), "\n"])
            .collect();
        t.check(
            &format!("{name}: its json is {file}, byte for byte"),
            !json.is_empty() && json == helm.read(file)?,
        );
    }
    Ok(())
}
