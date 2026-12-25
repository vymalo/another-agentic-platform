//! The CPU guard of run pods (`runPods.cpuGuard`, mining detection). Off by default, with run pods on or off, and then not a key of the
//! operator's file and not a rule of `metrics.k8s.io`; on, the settings and one read-only rule.

use anyhow::Result;

use super::cpu_guard_values::{ALONE, GUARD, ON};
use super::helm::Helm;
use super::{Report, cases};

const OPERATOR: &str = "aap-operator";
const ROLE: &str = "aap-operator-run-pods";
const GONE: &str = r"cpuGuard|metrics\.k8s\.io|RUN_POD_CPU_GUARD";

pub fn run(helm: &Helm, report: &mut Report) -> Result<()> {
    report.check(
        "the CPU guard off, run pods off: nothing of it in the render",
        helm.render(&[])?.lacks(GONE),
    );
    let off = helm.render(&["tests/runpods.values.yaml"])?;
    let before = off.doc("Role", ROLE).rules();
    report.check(
        "the CPU guard off, run pods on: no key of it in the settings, no rule of metrics.k8s.io, and the Role is the two rules it was",
        off.lacks(GONE) && before.len() == 2,
    );
    let r = helm.render(&["tests/cpuguard.values.yaml"])?;
    let mut rules = r.doc("Role", ROLE).rules();
    let metrics: Vec<_> = rules
        .iter()
        .position(|rule| rule.contains("metrics.k8s.io"))
        .map(|at| rules.remove(at))
        .into_iter()
        .collect();
    report.check(
        "the CPU guard on: the settings hold the nine values, and the Role gains get and list on pods of metrics.k8s.io, and nothing else",
        r.doc("ConfigMap", OPERATOR).has(&[
            "^      cpuGuard:$",
            "^        enabled: true$",
            "^        action: flag$",
            "^        source: metrics-api$",
            "^        sampleSecs: 20$",
            "^        highFraction: 0.9$",
            "^        quietSecs: 240$",
            "^        sustainedSecs: 900$",
            "^        warmupSecs: 60$",
            "^        warnSecs: 1800$",
        ]) && metrics == [r#"["metrics.k8s.io"] ["pods"] ["get", "list"]"#]
            && rules == before,
    );
    report.check(
        "the CPU guard on with the defaults: stop, 30, 0.8, 300, 600, 120, 0",
        helm.render(&GUARD)?.doc("ConfigMap", OPERATOR).has(&[
            "^        action: stop$",
            "^        sampleSecs: 30$",
            "^        highFraction: 0.8$",
            "^        quietSecs: 300$",
            "^        sustainedSecs: 600$",
            "^        warmupSecs: 120$",
            "^        warnSecs: 0$",
        ]),
    );
    cases::run(helm, report, OPERATOR, &[], ALONE)?;
    cases::run(helm, report, OPERATOR, &GUARD, ON)
}
