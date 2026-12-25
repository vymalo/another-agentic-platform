//! The golden renders, `tests/golden/<name>.yaml`: a change of the templates that moves an object shows in the diff.
//!
//! They are rendered with both image tags `sha-0000000`, because the bump job rewrites the real ones on main after every build, and
//! no workflow checks that commit. The same holds for the chart's own version (AD-070): release-please moves it, and it is in every
//! object's labels. So they are rendered from a copy of the chart whose version is 0.1.0.

use anyhow::{Context, Result, bail};

use super::Report;
use super::helm::{Helm, NAMESPACE};
use crate::util::{Cmd, TempDir, is_version};

/// Each golden and its values file. The first two have every optional component off, as `default` has.
const GOLDENS: [(&str, &[&str]); 13] = [
    ("default", &[]),
    ("netcup", &["examples/netcup.values.yaml"]),
    ("secret", &["tests/secret.values.yaml"]),
    ("api", &["tests/api.values.yaml"]),
    ("runpods", &["tests/runpods.values.yaml"]),
    ("leader", &["tests/leader.values.yaml"]),
    ("workload", &["tests/workload.values.yaml"]),
    ("metering", &["tests/metering.values.yaml"]),
    ("cpuguard", &["tests/cpuguard.values.yaml"]),
    ("shared-postgres", &["tests/shared-postgres.values.yaml"]),
    ("dashboards", &["tests/dashboards.values.yaml"]),
    ("otel", &["tests/otel.values.yaml"]),
    ("signing", &["tests/signing.values.yaml"]),
];

const MARKER: &str = " # x-release-please-version";

/// `Chart.yaml` with `version` and `appVersion` at 0.1.0. `None` when each is not there once, with release-please's marker.
fn at_first_version(chart: &str) -> Option<String> {
    let mut seen = [0, 0];
    let lines: Vec<String> = chart
        .lines()
        .map(|line| {
            for (i, (start, end)) in [("version: ", ""), ("appVersion: \"", "\"")]
                .into_iter()
                .enumerate()
            {
                let version = line
                    .strip_prefix(start)
                    .and_then(|l| l.strip_suffix(MARKER)?.strip_suffix(end));
                if version.is_some_and(is_version) {
                    seen[i] += 1;
                    return format!("{start}0.1.0{end}{MARKER}");
                }
            }
            line.to_string()
        })
        .collect();
    (seen == [1, 1]).then(|| lines.join("\n") + "\n")
}

/// The first line that differs.
fn difference(have: &str, want: &str) -> String {
    let (mut have, mut want) = (have.lines(), want.lines());
    for n in 1.. {
        match (have.next(), want.next()) {
            (None, None) => break,
            (h, w) if h == w => {}
            (h, w) => {
                return format!(
                    "line {n} is {:?}, the golden has {:?} (rewrite the goldens with --update after a deliberate change)",
                    h.unwrap_or_default(),
                    w.unwrap_or_default()
                );
            }
        }
    }
    "the line ends differ".into()
}

pub fn run(helm: &Helm, report: &mut Report, update: bool) -> Result<()> {
    let dir = TempDir::new("golden-chart")?;
    let copy = dir.path().join("operator");
    Cmd::new("cp")
        .arg("-R")
        .arg(helm.chart())
        .arg(&copy)
        .output()?;
    let Some(chart) = at_first_version(&helm.read("Chart.yaml")?) else {
        bail!("Chart.yaml does not have one version and one appVersion with the marker{MARKER}");
    };
    std::fs::write(copy.join("Chart.yaml"), chart).context("write the copy's Chart.yaml")?;

    let tags = [
        "--set",
        "image.tag=sha-0000000",
        "--set",
        "api.image.tag=sha-0000000",
    ];
    for (name, values) in GOLDENS {
        let render = match helm.template(&copy, NAMESPACE, values, &tags)? {
            Ok(render) => render.0,
            Err(err) => bail!("the golden {name} does not render: {err}"),
        };
        let file = format!("tests/golden/{name}.yaml");
        if update {
            std::fs::write(helm.chart().join(&file), &render)
                .with_context(|| format!("write {file}"))?;
            println!("wrote {file}");
        }
        let golden = helm.read(&file)?;
        report.check_or(
            &format!(
                "the render of {} equals {file}",
                values.first().unwrap_or(&"the defaults")
            ),
            if render == golden {
                Ok(())
            } else {
                Err(difference(&render, &golden))
            },
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_two_versions_move() {
        let chart = format!(
            "name: x\nversion: 1.22.3{MARKER}\nappVersion: \"1.22.3\"{MARKER}\nkubeVersion: \">=1.37.0-0\"\n"
        );
        let first = at_first_version(&chart).unwrap();
        assert_eq!(first, chart.replace("1.22.3", "0.1.0"));
        assert!(at_first_version(&chart.replace(MARKER, "")).is_none());
        assert!(at_first_version("version: 1.0.0 # x-release-please-version\n").is_none());
    }

    #[test]
    fn a_difference_names_its_line() {
        assert!(
            difference("a\nb\n", "a\nc\n").starts_with("line 2 is \"b\", the golden has \"c\"")
        );
        assert!(difference("a\n", "a\nc\n").starts_with("line 2 is \"\""));
    }

    #[test]
    fn every_golden_file_has_a_render() {
        let dir = crate::util::root().join("deploy/operator/tests/golden");
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        let mut want: Vec<_> = GOLDENS.iter().map(|(n, _)| format!("{n}.yaml")).collect();
        files.sort();
        want.sort();
        assert_eq!(files, want);
    }
}
