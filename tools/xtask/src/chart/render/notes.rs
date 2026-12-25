//! What an install prints, `templates/NOTES.txt`: where the API is, and a warning when a NetworkPolicy lets a pod reach any address.

use anyhow::{Context, Result, bail};

use crate::util::TempDir;

use super::helm::{Helm, NAMESPACE, Render};
use super::{API, Report};

/// The notes are not in the output of `helm template`: a ConfigMap that includes them shows them.
const SHOW: &str = r#"apiVersion: v1
kind: ConfigMap
metadata:
  name: notes-check
data:
  notes: |
    {{- include (print $.Template.BasePath "/NOTES.txt") . | nindent 4 }}
"#;
const PROBE: &str = r#"json:toolProbe.to=[{"podSelector":{"matchLabels":{"a":"b"}}}]"#;
const API_ANY_ADDRESS: &str = "NetworkPolicy lets it reach ANY address";

pub fn run(helm: &Helm, t: &mut Report) -> Result<()> {
    let dir = TempDir::new("notes-chart")?;
    let chart = helm.copy_to(&dir)?;
    std::fs::write(chart.join("templates/zz-notes-check.yaml"), SHOW)
        .context("write the template that shows the notes")?;
    let notes = |values: &[&str]| -> Result<Render> {
        match helm.template(&chart, NAMESPACE, values, &[])? {
            Ok(render) => {
                let doc = render.doc("ConfigMap", "notes-check");
                if doc.block("  notes: |").is_empty() {
                    bail!("the notes are empty with {values:?}");
                }
                Ok(Render(doc.0))
            }
            Err(err) => bail!("the notes do not render with {values:?}: {err}"),
        }
    };

    t.check(
        "NOTES (api off): the operator's notes, and nothing about the Platform API",
        notes(&[])?.lacks("Platform API"),
    );
    let n = notes(&[API])?;
    t.check(
        "NOTES (api on, no apiServer.cidrs and no issuer.to): it says the NetworkPolicy lets the API reach ANY address on both lists of ports, and what to set",
        n.has(&[
            r"ANY address on 443, 6443 \(the API server.s ports\): set api.networkPolicy.apiServer.cidrs",
            r"ANY address on 443 \(the issuer.s ports\): set api.networkPolicy.issuer.to",
        ]),
    );
    t.check(
        "NOTES (api on, with an Ingress): the Service, its port, the Ingress's URL and what the edge must do",
        n.has(&[
            r"The Platform API is the Service aap-operator-api\.another-agentic-system\.svc:8080 \(ClusterIP\)",
            r"The Ingress routes https://api\.agents\.example\.com/v1 to it",
            "TLS, a check of the JWT and the rate limits are the edge.s",
            "OPTIONS",
        ]),
    );
    let n = notes(&["tests/api-secretref.values.yaml"])?;
    t.check(
        "NOTES (api on, no Ingress): it says to route /v1 from the edge to the Service",
        n.has(&[
            r"svc:8080 \(ClusterIP\)",
            "There is no Ingress .*route /v1 from your edge to the Service",
        ]) && n.lacks("The Ingress routes"),
    );
    t.check(
        "NOTES (api on, both set): no warning about ANY address",
        notes(&["tests/api-full.values.yaml"])?.lacks(API_ANY_ADDRESS),
    );
    let n = notes(&[API, "api.networkPolicy.apiServer.cidrs[0]=10.96.0.1/32"])?;
    t.check(
        "NOTES (only the API server's addresses set): the warning is about the issuer alone",
        n.has(&[r"ANY address on 443 \(the issuer.s ports\)"]) && n.lacks("API server.s ports"),
    );
    t.check(
        "NOTES (api on, the policy off): no warning about a policy that is not there",
        notes(&[
            API,
            "api.networkPolicy.enabled=false",
            "api.networkPolicy.from=null",
        ])?
        .lacks(API_ANY_ADDRESS),
    );
    t.check(
        "NOTES (toolProbe on, no apiServer.cidrs): it says the operator's rule reaches ANY address on 443 and 6443, and what to set",
        notes(&[PROBE])?.has(&[
            r"The operator.s NetworkPolicy lets it reach ANY address on 443, 6443 \(the API server.s ports\)",
            "networkPolicy.apiServer.cidrs is set",
        ]),
    );
    t.check(
        "NOTES (toolProbe on, the API server's addresses set): no warning about the probe",
        notes(&[PROBE, "networkPolicy.apiServer.cidrs[0]=10.96.0.1/32"])?
            .lacks("The operator.s NetworkPolicy lets it reach ANY address"),
    );
    Ok(())
}
