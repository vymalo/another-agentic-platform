//! Renders the chart with the Platform API on and writes the configuration file its pod would read: the `config.yaml` of the
//! ConfigMap `aap-operator-api`. CI gives the file of every shape to the built image's `api --check`, which finds a shape the chart
//! renders and the binary refuses. It does not prove there is no other such value: the chart refuses what it can check at render
//! time (`_validate.tpl`), and the binary refuses the rest at start.

use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::util::{Cmd, root};

/// A shape of values: its name, its values file under `deploy/operator/tests`, and what it sets beside that.
struct Shape {
    name: &'static str,
    values: Option<&'static str>,
    set: &'static [&'static str],
}

const fn shape(name: &'static str, values: &'static str, set: &'static [&'static str]) -> Shape {
    Shape {
        name,
        values: Some(values),
        set,
    }
}

const SHAPES: [Shape; 12] = [
    shape("golden", "api", &[]),
    // No CloudNativePG, an issuer over plain http.
    shape("secretref", "api-secretref", &[]),
    // The least a deployment must say, nothing else.
    Shape {
        name: "minimal",
        values: None,
        set: &[
            "api.config.oidc.issuer=https://keycloak.example.com/realms/another-agentic",
            "api.config.oidc.audiences[0]=another-agentic",
            "api.config.oidc.rolesClaim=agentic_roles",
            "api.config.defaults.allowedImageRegistries[0]=ghcr.io",
            "api.networkPolicy.from[0].podSelector.matchLabels.app=edge",
        ],
    },
    // Every value the chart exposes, none left to its default, so the binary reads each one the chart writes.
    shape("full", "api-full", &[]),
    // Run pods on: the file lists the size classes and a work volume, and the binary checks a coder that asks for the first class.
    shape("runpods", "runpods", &[]),
    // The file carries `metricsListen`, on a port that is not the binary's default.
    shape("metrics", "metrics", &[]),
    // Tracing on (ANR-970): the file's `telemetry.otlp`, with the header a `file` reference and the CA a path.
    shape("otel", "otel", &[]),
    // The ratio must render as a number: a quoted "1" makes the binary refuse the file and the pod crash-loop.
    shape(
        "otel-ratio",
        "otel",
        &[
            "api.otel.sampler=traceidratio",
            "api.otel.samplerRatio=0.05",
        ],
    ),
    // The workload listener on (ANR-1011): the binary checks the SPIFFE ids, permissions and port. It reads no file the listener names.
    shape("workload", "workload", &[]),
    // The same with the revocation list on (ANR-1373): `crlUrl`, `crlRefreshSecs` and `crlMaxAgeSecs`.
    shape(
        "workload-crl",
        "workload",
        &["api.workload.crlUrl=https://openbao.example.com/v1/pki/crl"],
    ),
    // The listener in mode 1 (AD-077, ANR-1482): `workloadClientsMode: dnsSan`, and each client names a `dnsSan`.
    shape("workload-dnssan", "workload-dnssan", &[]),
    // The binary must REFUSE this one: the API is on 9090 and the metrics port is not exposed, so the file has no `metricsListen`
    // and the binary's default for it (127.0.0.1:9090) is the API's own port.
    shape(
        "refused/clash",
        "api",
        &["api.port=9090", "api.metrics.port=9191"],
    ),
];

/// The literal block under `data:` (`  config.yaml: |`), indented by four spaces. It ends at the first line indented less.
fn config_of(render: &str) -> Option<String> {
    let block: String = render
        .lines()
        .skip_while(|l| *l != "  config.yaml: |")
        .skip(1)
        .map_while(|l| {
            if l.is_empty() {
                Some("")
            } else {
                l.strip_prefix("    ")
            }
        })
        .flat_map(|l| [l, "\n"])
        .collect();
    (!block.is_empty()).then_some(block)
}

pub fn run(out: &Path, helm_args: &[String]) -> Result<()> {
    // From the caller's directory: the arguments name files.
    let here = std::env::current_dir().context("the current directory")?;
    let render = Cmd::new("helm")
        .args(["template", "aap-operator"])
        .arg(root().join("deploy/operator"))
        .args(["--namespace", "another-agentic-system"])
        .args(["--set", "api.enabled=true"])
        .args(["--show-only", "templates/api-configmap.yaml"])
        .args(helm_args)
        .dir(here)
        .output()?;
    let Some(config) = config_of(&render) else {
        bail!("the render holds no config.yaml (is api.enabled refused, or the ConfigMap gone?)");
    };
    std::fs::write(out, config).with_context(|| format!("write {}", out.display()))
}

pub fn shapes(dir: &Path) -> Result<()> {
    let refused = dir.join("refused");
    std::fs::create_dir_all(&refused).with_context(|| format!("create {}", refused.display()))?;
    for shape in &SHAPES {
        let mut args = Vec::new();
        if let Some(values) = shape.values {
            let file = root().join(format!("deploy/operator/tests/{values}.values.yaml"));
            args.extend(["-f".to_string(), file.to_string_lossy().into_owned()]);
        }
        for set in shape.set {
            args.extend(["--set".to_string(), (*set).to_string()]);
        }
        run(&dir.join(format!("{}.yaml", shape.name)), &args)
            .with_context(|| format!("the shape {}", shape.name))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_block_ends_at_the_first_line_indented_less() {
        let render = "data:\n  other: x\n  config.yaml: |\n    a: 1\n\n    b:\n      c: 2\n  next: |\n    d: 3\n";
        assert_eq!(config_of(render).unwrap(), "a: 1\n\nb:\n  c: 2\n");
        assert!(config_of("data:\n  other: x\n").is_none());
        assert!(config_of("data:\n  config.yaml: |\nkind: x\n").is_none());
    }

    #[test]
    fn every_shape_has_its_own_name_and_a_values_file_that_exists() {
        let mut names: Vec<_> = SHAPES.iter().map(|s| s.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), SHAPES.len());
        for values in SHAPES.iter().filter_map(|s| s.values) {
            let file = format!("deploy/operator/tests/{values}.values.yaml");
            assert!(root().join(&file).is_file(), "{file}");
        }
    }
}
