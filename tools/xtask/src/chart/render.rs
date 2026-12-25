//! Assertions on the rendered chart, `deploy/operator`: the properties the design depends on, so a careless edit to the templates or
//! the values fails CI instead of widening the operator. The sections move here from `tests/render-check.sh`, one after the other;
//! what is not here yet is still there.
//!
//! A render is a value: a check names the render it reads, and no check depends on the one before it.

mod config;
mod golden;
mod helm;
mod operator;

use anyhow::{Result, bail};

use helm::Helm;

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

pub fn run(update: bool) -> Result<()> {
    let helm = Helm::new()?;
    let mut report = Report::default();
    golden::run(&helm, &mut report, update)?;
    config::run(&helm, &mut report)?;
    operator::run(&helm, &mut report)?;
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
