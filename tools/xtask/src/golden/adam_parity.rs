//! The parity goldens of `aap-domain` (`crates/domain/tests/golden/*.json`): written from what the adam-rs chart `deploy/coder`
//! renders, or, with `--check`, compared with it.
//!
//! Run by hand. It needs `helm` 4 (AD-067; the goldens' `source.helm` says which), `python3` with PyYAML, and a clone of
//! https://github.com/vymalo/another-adam-rs that holds the revision below. It needs no cluster, and no network when the clone is
//! there. CI does not run it: the chart is in another repository.
//!
//! ```sh
//! ADAM_RS_DIR=~/src/another-adam-rs cargo xtask golden adam-parity           # rewrite the goldens
//! ADAM_RS_DIR=~/src/another-adam-rs cargo xtask golden adam-parity --check   # diff, write nothing
//! ```
//!
//! To move the pin: change `ADAM_RS_REV` here and in crates/domain/tests/golden/README.md, run it, read the diff of the goldens
//! (that diff is the change of the env contract), and fix `aap-domain`. The operator's chart goldens carry the pin too
//! (`defaultAgentImage`): `UPDATE_GOLDEN=1 sh deploy/operator/tests/render-check.sh` rewrites them, and the same script without the
//! variable fails when one is stale. That script also reads the constant below, so keep it on one line.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::util::{Cmd, TempDir, pass_on, refuse, root};

/// adam-rs aa03090 (v0.41.0, 2026-12-22; the run pod's workspace image 1.100.0-ad9df5b → e0ada7d). Before it, b6ff2ba
/// (2026-12-16; the CPU guard of run pods, #990: `runPods.cpuGuard`, off by default, so no golden gains a variable; the run
/// pod's workspace image 1.100.0-ff349ed → ad9df5b). Before it, abdbd67 (v0.37.0, 2026-12-14; PLAT-3, the pin slice): the
/// `coder` profile of `adam-agent`, settings in `adam.yaml` (ADR 0099, which extract.py turns back into variables), run pods
/// labelled `managed-by: adam-agent`, no cache mount. Before it the goldens were at b5d1c7e (2026-11-27: ADR 0038's run pod —
/// `OPENCODE_MODEL` gone everywhere, `MODEL_API_KEY` out of the run pod, the admission rule refuses a `secretKeyRef`, an
/// `imagePullSecrets` rule, the workspace pin e6a528f → 8c297d3, no `opencode` copied, `RUN_POD_WAIT_SECS` 600 → 1020, #474's
/// activity listener; the newest image that has #474 but not adam's PostgreSQL 18 floor). Before it, the goldens were at 4bc6742
/// (2026-11-14, the last commit of adam-rs's history to touch `deploy/coder`: a bump of the image tag, after `3eca052`), and
/// before that K1 read (4bc6742, 2026-11-14: the chart gained the package cache, the access tier cap and the model's three
/// variables; D15d read 581aeed: the coder's local git runs in a sidecar with no secret, #136 and #137, ADR 0041 open decision
/// 6; `deploy/coder` did not change after it; 7598255 was D15c's: run pods reach the internet only through the egress proxy,
/// #134 and #135, ADR 0042; 3f714d0 was D15a's, the coder refuses a GitHub App key file beside local commands, #131; §59a cites
/// 0391809, the revision of the goldens before). Full hash read from git.
const ADAM_RS_REV: &str = "aa03090746b593a212cf79ceed5b325458417d7e";
const NAMESPACE: &str = "another-agentic-system";
const SCHEMA: &str = "docs/reference/adam-coder.config.schema.json";
const GOLDENS: &str = "crates/domain/tests/golden";

/// The golden of a case: the projection and where it came from (which chart, revision, values and helm).
fn golden(projection: &str, case: &str, helm: &str) -> Result<String> {
    let mut doc: Value = serde_json::from_str(projection).context("the projection is not JSON")?;
    doc.as_object_mut()
        .context("the projection is not an object")?
        .insert(
            "source".into(),
            json!({
                "repository": "https://github.com/vymalo/another-adam-rs",
                "revision": ADAM_RS_REV,
                "chart": "deploy/coder",
                "values": format!("tools/adam-parity/cases/{case}.yaml"),
                "release": "coder",
                "namespace": NAMESPACE,
                "helm": helm,
                "generatedBy": "cargo xtask golden adam-parity",
            }),
        );
    Ok(serde_json::to_string_pretty(&doc)? + "\n")
}

/// The names of the cases, sorted.
fn cases(dir: &Path) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("read {}", dir.display()))? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        out.extend(name.strip_suffix(".yaml").map(str::to_string));
    }
    out.sort();
    Ok(out)
}

/// The chart and the schema of adam-rs at the pinned revision, in `work`.
fn extract(adam: &Path, work: &Path) -> Result<()> {
    let tar = work.join("adam.tar");
    Cmd::new("git")
        .dir(adam)
        .args(["archive", "--output"])
        .arg(&tar)
        .args([ADAM_RS_REV, "deploy/coder", SCHEMA])
        .output()?;
    Cmd::new("tar")
        .arg("-xf")
        .arg(&tar)
        .arg("-C")
        .arg(work)
        .output()?;
    Ok(())
}

pub fn run(check: bool) -> Result<()> {
    let adam = std::env::var_os("ADAM_RS_DIR")
        .map(PathBuf::from)
        .unwrap_or_default();
    if adam.as_os_str().is_empty() {
        refuse!("set ADAM_RS_DIR to a clone of vymalo/another-adam-rs");
    }
    let adam = std::path::absolute(adam)?;
    let work = TempDir::new("adam-parity")?;
    extract(&adam, work.path())?;
    let helm = Cmd::new("helm").args(["version", "--short"]).output()?;

    let tools = root().join("tools/adam-parity");
    let mut stale = 0;
    for case in cases(&tools.join("cases"))? {
        let manifests = Cmd::new("helm")
            .args(["template", "coder"])
            .arg(work.path().join("deploy/coder"))
            .args(["--namespace", NAMESPACE, "-f"])
            .arg(tools.join("cases").join(format!("{case}.yaml")))
            .output()?;
        let (code, projection, err) = Cmd::new("python3")
            .env("ADAM_CONFIG_SCHEMA", work.path().join(SCHEMA))
            .arg(tools.join("extract.py"))
            .feed(manifests.as_bytes())?;
        eprint!("{err}");
        pass_on(code)?;

        let text = golden(&projection, &case, helm.trim())?;
        let path = format!("{GOLDENS}/{case}.json");
        if !check {
            std::fs::write(root().join(&path), text).with_context(|| format!("write {path}"))?;
            println!("wrote {path}");
            continue;
        }
        let fresh = work.path().join(format!("{case}.json"));
        std::fs::write(&fresh, text)?;
        match Cmd::new("diff").args(["-u", &path]).arg(&fresh).status()? {
            0 => {}
            1 => {
                eprintln!("stale: {path}");
                stale += 1;
            }
            code => bail!("diff failed on {path} (exit {code})"),
        }
    }
    if stale > 0 {
        bail!("adam-parity: {stale} stale golden(s)");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_golden_says_where_it_came_from_and_sorts_its_keys() {
        let text = golden("{\"workloads\": [], \"budgets\": {}}", "coder", "v4.3.2").unwrap();
        assert!(
            text.starts_with(
                "{\n  \"budgets\": {},\n  \"source\": {\n    \"chart\": \"deploy/coder\","
            ),
            "{text}"
        );
        assert!(text.ends_with("  \"workloads\": []\n}\n"), "{text}");
        assert!(golden("[]", "coder", "v4.3.2").is_err());
    }

    #[test]
    fn every_golden_has_the_bytes_this_job_would_write() {
        for case in cases(&root().join("tools/adam-parity/cases")).unwrap() {
            let path = root().join(GOLDENS).join(format!("{case}.json"));
            let text = std::fs::read_to_string(&path).unwrap();
            let doc: Value = serde_json::from_str(&text).unwrap();
            let helm = doc["source"]["helm"].as_str().unwrap().to_string();
            assert_eq!(golden(&text, &case, &helm).unwrap(), text, "{case}");
        }
    }
}
