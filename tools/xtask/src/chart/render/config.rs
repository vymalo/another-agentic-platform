//! The configuration file the chart renders is one the operator accepts (ANR-962, AD-064), and the activator's too (AD-087). The
//! binary refuses a key it does not have or a value it cannot work with. `--check` reads no file the configuration names (the token
//! and the headers are mounted in the pod, not here), so the Secret names of a render are enough.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use super::Report;
use super::helm::{Helm, NAMESPACE, config_files};
use crate::util::{Cmd, TempDir, is_executable, refuse, root};

/// The activity source on: the agents the operator may ask, and who may reach the activator.
const ACTIVITY: [&str; 3] = [
    "activity.tokenSecret.name=agent-bearer",
    r#"json:activity.activator.allowFrom=[{"namespaceSelector":{"matchLabels":{"kubernetes.io/metadata.name":"orchestrator"}}}]"#,
    r#"json:activity.to=[{"namespaceSelector":{"matchLabels":{"kubernetes.io/metadata.name":"agents"}},"podSelector":{"matchLabels":{"app":"agent"}}}]"#,
];

/// Renders whose operator configuration is checked.
const OPERATOR: [(&str, &[&str]); 16] = [
    ("the default render", &[]),
    ("the netcup render", &["examples/netcup.values.yaml"]),
    ("tests/secret.values.yaml", &["tests/secret.values.yaml"]),
    ("tests/api.values.yaml", &["tests/api.values.yaml"]),
    ("tests/runpods.values.yaml", &["tests/runpods.values.yaml"]),
    ("tests/otel.values.yaml", &["tests/otel.values.yaml"]),
    ("tests/leader.values.yaml", &["tests/leader.values.yaml"]),
    (
        "tests/api-full.values.yaml",
        &["tests/api-full.values.yaml"],
    ),
    ("tests/metrics.values.yaml", &["tests/metrics.values.yaml"]),
    (
        "tests/metering.values.yaml",
        &["tests/metering.values.yaml"],
    ),
    (
        "tests/shared-postgres.values.yaml",
        &["tests/shared-postgres.values.yaml"],
    ),
    (
        "tests/e2e/run-pods.values.yaml",
        &["tests/e2e/run-pods.values.yaml"],
    ),
    // Q213: the CPU guard canary with the real coder installs the chart with these two files and the idle sweep off.
    (
        "tests/e2e/run-pods.values.yaml and cpuguard.values.yaml (cpuguard-coder-e2e.sh)",
        &[
            "tests/e2e/run-pods.values.yaml",
            "tests/e2e/cpuguard.values.yaml",
            "runPods.idleSecs=0",
        ],
    ),
    // ANR-763 P4a: the sleep and wake end-to-end, with the activity source on.
    (
        "tests/e2e/sleep.values.yaml",
        &["tests/e2e/sleep.values.yaml"],
    ),
    (
        "tests/e2e/meter.values.yaml",
        &["tests/e2e/meter.values.yaml"],
    ),
    // The file then holds agentTokensSecret and operatorPod, which the binary requires while the source is on.
    ("the activity source on (ANR-1030b)", &ACTIVITY),
];

/// Renders whose activator configuration is checked, in every namespace.
const ACTIVATOR: [(&str, &[&str]); 2] = [
    ("the activator's file (the activity source on)", &[]),
    (
        "the activator's file with every setting moved",
        &[
            "activity.activator.listenPort=8090",
            "activity.activator.metricsPort=9099",
            "activity.activator.agentPort=9000",
            "activity.activator.hostSuffix=.svc.cluster.local",
            "activity.activator.router.maxStreamDurationSecs=0",
        ],
    ),
];

/// The built operator, from AAP_OPERATOR_BIN.
fn operator_bin() -> Result<PathBuf> {
    let named = std::env::var_os("AAP_OPERATOR_BIN").unwrap_or_default();
    let bin = root().join(&named);
    if named.is_empty() || !is_executable(&bin) {
        refuse!(
            "AAP_OPERATOR_BIN does not name the operator binary, so the configuration the chart renders cannot be checked: `cargo build --locked -p aap-operator`, then AAP_OPERATOR_BIN=target/debug/operator"
        );
    }
    Ok(bin)
}

/// The configuration of one template, given to a command of the binary.
fn accepts(
    helm: &Helm,
    bin: &Path,
    (template, command): (&str, &str),
    values: &[&str],
) -> Result<Result<(), String>> {
    let render = helm.template(helm.chart(), NAMESPACE, values, &["--show-only", template])?;
    let config = match render {
        Ok(render) => config_files(&render.0),
        Err(err) => return Ok(Err(format!("it does not render: {err}"))),
    };
    if config.is_empty() {
        return Ok(Err(format!("{template} renders no config.yaml")));
    }
    let dir = TempDir::new("operator-config")?;
    let file = dir.path().join("config.yaml");
    std::fs::write(&file, config).context("write the configuration")?;
    let (code, out, err) = Cmd::new(bin)
        .args([command, "--check", "--config"])
        .arg(&file)
        .capture()?;
    Ok(if code == 0 {
        Ok(())
    } else {
        Err(format!("the binary refuses it: {out}{err}"))
    })
}

pub fn run(helm: &Helm, report: &mut Report) -> Result<()> {
    let bin = operator_bin()?;
    for (name, values) in OPERATOR {
        report.check_or(
            &format!("{name}: operator run --check"),
            accepts(helm, &bin, ("templates/config.yaml", "run"), values)?,
        );
    }
    for (name, values) in ACTIVATOR {
        let values = [&ACTIVITY[..], values].concat();
        let template = ("templates/activator-configmap.yaml", "activator");
        report.check_or(
            &format!("{name}: operator activator --check"),
            accepts(helm, &bin, template, &values)?,
        );
    }
    Ok(())
}
