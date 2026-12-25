//! Tables of values: each case is one render of its own, and what must come of it.

use anyhow::{Context, Result};

use super::Report;
use super::helm::{Helm, NAMESPACE};

pub struct Case {
    what: &'static str,
    expect: Expect,
    values: &'static [&'static str],
}

enum Expect {
    /// The render fails, and helm's message holds this text.
    Refused(&'static str),
    Renders,
    /// Every pattern matches a line of the component's configuration file.
    Writes(&'static [&'static str]),
    /// The pattern matches no line of the whole render.
    Omits(&'static str),
}

const fn case(what: &'static str, expect: Expect, values: &'static [&'static str]) -> Case {
    Case {
        what,
        expect,
        values,
    }
}

pub const fn refused(
    what: &'static str,
    says: &'static str,
    values: &'static [&'static str],
) -> Case {
    case(what, Expect::Refused(says), values)
}

pub const fn renders(what: &'static str, values: &'static [&'static str]) -> Case {
    case(what, Expect::Renders, values)
}

pub const fn writes(
    what: &'static str,
    patterns: &'static [&'static str],
    values: &'static [&'static str],
) -> Case {
    case(what, Expect::Writes(patterns), values)
}

pub const fn omits(
    what: &'static str,
    pattern: &'static str,
    values: &'static [&'static str],
) -> Case {
    case(what, Expect::Omits(pattern), values)
}

impl Case {
    fn outcome(&self, helm: &Helm, config: &str, base: &[&str]) -> Result<Result<(), String>> {
        let values = [base, self.values].concat();
        if let Expect::Refused(says) = self.expect {
            return helm.refused(says, &values);
        }
        let render = match helm.template(helm.chart(), NAMESPACE, &values, &[])? {
            Ok(render) => render,
            Err(err) => return Ok(Err(format!("it does not render: {err}"))),
        };
        let (holds, why) = match self.expect {
            Expect::Refused(_) | Expect::Renders => (true, String::new()),
            Expect::Writes(patterns) => (
                render.doc("ConfigMap", config).has(patterns),
                format!("the ConfigMap {config} lacks one of {patterns:?}"),
            ),
            Expect::Omits(pattern) => (render.lacks(pattern), format!("the render has {pattern}")),
        };
        Ok(if holds { Ok(()) } else { Err(why) })
    }
}

/// Runs every case, `base` before the values of each. `config` names the ConfigMap that holds the component's file. The renders do not
/// depend on each other, so they run side by side; the report keeps the order of the table.
pub fn run(
    helm: &Helm,
    report: &mut Report,
    config: &str,
    base: &[&str],
    cases: &[Case],
) -> Result<()> {
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get());
    let share = cases.len().div_ceil(workers).max(1);
    let outcomes = std::thread::scope(|scope| {
        let threads: Vec<_> = cases
            .chunks(share)
            .map(|cases| {
                scope.spawn(move || {
                    cases
                        .iter()
                        .map(|c| c.outcome(helm, config, base))
                        .collect::<Result<Vec<_>>>()
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|t| t.join().expect("a render does not panic"))
            .collect::<Result<Vec<_>>>()
    })
    .context("render the cases")?;
    for (case, outcome) in cases.iter().zip(outcomes.into_iter().flatten()) {
        report.check_or(case.what, outcome);
    }
    Ok(())
}
