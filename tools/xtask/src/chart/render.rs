//! Assertions on the rendered chart, `deploy/operator`: the properties the design depends on, so a careless edit to the templates or
//! the values fails CI instead of widening the operator. The end-to-end tests' values are checked here too.
//!
//! A render is a value: a check names the render it reads, and no check depends on the one before it.

mod activity;
mod activity_values;
mod api;
mod api_values;
mod cases;
mod config;
mod cpu_guard;
mod cpu_guard_values;
mod e2e;
mod e2e_meter;
mod e2e_run_pods;
mod golden;
mod helm;
mod metering;
mod metering_values;
mod metrics;
mod metrics_values;
mod notes;
mod operator;
mod operator_values;
mod otel;
mod otel_values;
mod peers;
mod peers_values;
mod release;
mod run_pods;
mod run_pods_values;
mod shared_postgres;
mod shared_postgres_values;
mod workload;
mod workload_values;

use anyhow::{Result, bail};

use helm::Helm;

/// The values with the Platform API on.
const API: &str = "tests/api.values.yaml";

/// The checks that ran: each is printed as `ok` or `FAIL`, and a failure does not stop the others.
#[derive(Default)]
pub struct Report {
    ok: usize,
    failed: usize,
}

impl Report {
    pub fn check(&mut self, what: &str, holds: bool) {
        self.check_or(what, if holds { Ok(()) } else { Err(String::new()) });
    }

    /// A check that says why it failed.
    pub fn check_or(&mut self, what: &str, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.ok += 1;
                println!("ok   {what}");
            }
            Err(why) => {
                self.failed += 1;
                let colon = if why.is_empty() { "" } else { ": " };
                println!("FAIL {what}{colon}{}", why.trim_end());
            }
        }
    }
}

/// What the Platform API's values refuse.
fn api_refusals(helm: &Helm, report: &mut Report) -> Result<()> {
    let least: Vec<_> = api_values::LEAST.iter().map(|(value, _)| *value).collect();
    let enabled = |values: &[&'static str]| [&["api.enabled=true"], values].concat();
    for (missing, says) in api_values::LEAST {
        let others: Vec<_> = least.iter().copied().filter(|v| *v != missing).collect();
        report.check_or(
            &format!("api on without {missing} is refused (nothing to default it to)"),
            helm.refused(says, &enabled(&others))?,
        );
    }
    let all = helm.template(helm.chart(), helm::NAMESPACE, &enabled(&least), &[])?;
    report.check_or(
        "the least a deployment must say (an issuer, an audience, a roles claim, a registry, who reaches the API) is enough to render",
        all.map(|_| ()),
    );
    let config = "aap-operator-api";
    cases::run(helm, report, config, &[], api_values::ALONE)?;
    cases::run(helm, report, config, &[API], api_values::CASES)
}

pub fn run(update: bool) -> Result<()> {
    let helm = Helm::new()?;
    let mut report = Report::default();
    golden::run(&helm, &mut report, update)?;
    config::run(&helm, &mut report)?;
    operator::run(&helm, &mut report)?;
    cases::run(
        &helm,
        &mut report,
        "aap-operator",
        &[],
        operator_values::CASES,
    )?;
    api::run(&helm, &mut report)?;
    api_refusals(&helm, &mut report)?;
    notes::run(&helm, &mut report)?;
    run_pods::run(&helm, &mut report)?;
    metrics::run(&helm, &mut report)?;
    otel::run(&helm, &mut report)?;
    activity::run(&helm, &mut report)?;
    metering::run(&helm, &mut report)?;
    shared_postgres::run(&helm, &mut report)?;
    peers::run(&helm, &mut report)?;
    workload::run(&helm, &mut report)?;
    cpu_guard::run(&helm, &mut report)?;
    release::run(&helm, &mut report)?;
    e2e::run(&helm, &mut report)?;
    e2e_run_pods::run(&helm, &mut report)?;
    e2e_meter::run(&helm, &mut report)?;
    if report.failed > 0 {
        bail!(
            "render-checks: {} of {} failed",
            report.failed,
            report.ok + report.failed
        );
    }
    println!("render-checks: {} ok", report.ok);
    Ok(())
}
