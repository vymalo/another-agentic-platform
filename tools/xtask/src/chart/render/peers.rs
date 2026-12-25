//! The lists of peers of the chart's NetworkPolicies, which never open to every namespace or address (ANR-1191), and the tool probe
//! (AD-053), whose list says which MCP servers the operator may reach. The policy names peers, never host names: it is what bounds it.

use anyhow::Result;

use super::helm::{Helm, Render};
use super::peers_values::{ALONE, ON, PROBE_DNS, TOOLS};
use super::{Report, cases};

const OPERATOR: &str = "aap-operator";
const OTEL: &str = "tests/otel.values.yaml";

/// The third egress rule of the operator: the probe's.
fn probe_rule(render: &Render, patterns: &[&str]) -> bool {
    render
        .egress(OPERATOR)
        .get(2)
        .is_some_and(|rule| rule.has(patterns))
}

pub fn run(helm: &Helm, report: &mut Report) -> Result<()> {
    selectors(helm, report)?;
    let off = helm.render(&[])?;
    probe_off(helm, &off, report)?;
    probe_on(helm, &off, report)?;
    timeout(helm, report)?;
    cases::run(helm, report, OPERATOR, &[], ALONE)?;
    cases::run(helm, report, OPERATOR, &[TOOLS], ON)
}

fn selectors(helm: &Helm, t: &mut Report) -> Result<()> {
    for (key, peer, says) in [
        (
            "matchLabels",
            r#"{"matchLabels":{"probe":"mcp"}}"#,
            &["matchLabels:", "probe: mcp"][..],
        ),
        (
            "matchExpressions",
            r#"{"matchExpressions":[{"key":"a","operator":"In","values":["b"]}]}"#,
            &["matchExpressions:", "key: a", "operator: In"],
        ),
    ] {
        let to = format!(r#"json:toolProbe.to=[{{"namespaceSelector":{peer}}}]"#);
        let r = helm.render(&[&to, PROBE_DNS])?;
        t.check(
            &format!("a namespaceSelector with {key} alone renders, and the operator's egress rule carries the peer"),
            probe_rule(&r, &[&["^      to:", "namespaceSelector:"], says].concat()),
        );
    }
    Ok(())
}

fn probe_off(helm: &Helm, off: &Render, t: &mut Report) -> Result<()> {
    let traces = helm.render(&[OTEL])?;
    t.check(
        "toolProbe off (the default): no rule and no variable of it in the default or the traces render (one egress rule, three with traces), and no port 80",
        [(off, 1), (&traces, 3)]
            .iter()
            .all(|(r, rules)| r.egress(OPERATOR).len() == *rules && r.lacks("port: 80$|toolProbe")),
    );
    let empty = helm.render(&["json:toolProbe={}"])?;
    t.check(
        "toolProbe: {} renders off and no rule",
        empty.egress(OPERATOR).len() == 1 && empty.lacks("port: 80$"),
    );
    Ok(())
}

fn probe_on(helm: &Helm, off: &Render, t: &mut Report) -> Result<()> {
    let r = helm.render(&[TOOLS])?;
    t.check(
        "toolProbe on: the operator's policy gains a DNS rule and the probe's peers on its ports, each with a to, and nothing else (three rules)",
        matches!(&r.egress(OPERATOR)[..], [_, dns, tools]
            if dns.has(&[
                "port: 53",
                "protocol: UDP",
                "protocol: TCP",
                "^      to:",
                "k8s-app: kube-dns",
            ]) && tools.has(&[
                "port: 80$",
                "port: 443$",
                "^      to:",
                "kubernetes.io/metadata.name: tools",
            ]) && tools.lacks(&[r"port: 53|ipBlock|0\.0\.0\.0/0"])),
    );
    let role = r.doc("Role", OPERATOR);
    t.check(
        "toolProbe on: the file gains the probe's two keys and nothing else; the Role is what it was (egress, no right)",
        off.doc("ConfigMap", OPERATOR).lacks(&["toolProbe"])
            && r.doc("ConfigMap", OPERATOR).has(&[
                "^    toolProbe:$",
                "^      enabled: true$",
                "^      timeoutSecs: 5$",
            ])
            && role.exists()
            && role.0 == off.doc("Role", OPERATOR).0,
    );
    let own = helm.render(&[
        r#"json:toolProbe.to=[{"podSelector":{"matchLabels":{"app":"mcp"}}}]"#,
        "json:toolProbe.ports=[8080]",
    ])?;
    t.check(
        "toolProbe: the rule is exactly the peers and ports listed (a pod selector and 8080, not the defaults)",
        matches!(&own.egress(OPERATOR)[..], [_, _, tools]
            if tools.has(&["app: mcp", "port: 8080"])
                && tools.lacks(&["port: 80$|port: 443$|kubernetes.io/metadata.name: tools"])),
    );
    let traces = helm.render(&[OTEL, TOOLS])?;
    t.check(
        "toolProbe and traces on: five rules, the traces ones where they were and the probe's after them",
        matches!(&traces.egress(OPERATOR)[..], [_, _, collector, dns, tools]
            if collector.has(&["port: 4318", "opentelemetry-collector"])
                && dns.has(&["port: 53", "k8s-app: kube-dns"])
                && tools.has(&["port: 80", "kubernetes.io/metadata.name: tools"])),
    );
    Ok(())
}

fn timeout(helm: &Helm, t: &mut Report) -> Result<()> {
    for (what, value, line) in [
        (
            "toolProbe.timeoutSecs is the deadline the operator reads",
            "toolProbe.timeoutSecs=9",
            "^      timeoutSecs: 9$",
        ),
        (
            "toolProbe.timeoutSecs left out is the default 5 (the chart renders a number, never an empty value)",
            "toolProbe.timeoutSecs=null",
            "^      timeoutSecs: 5$",
        ),
    ] {
        t.check(
            what,
            helm.render(&[TOOLS, value])?
                .doc("ConfigMap", OPERATOR)
                .has(&[line]),
        );
    }
    Ok(())
}
