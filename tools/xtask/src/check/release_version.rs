//! One version for the workspace and both charts (AD-070). release-please (release-please-config.json) moves the version of
//! `.release-please-manifest.json` and of every line marked `# x-release-please-version` in its `extra-files`. This check fails when
//! a marker is missing, a file it moves is not listed, or the versions differ. With an argument (release.yml passes the tag without
//! its `v`), every version must also be that one.

use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::util::{refuse, root};

const MARKER: &str = "x-release-please-version";
const FILES: [&str; 3] = [
    "Cargo.toml",
    "deploy/operator/Chart.yaml",
    "deploy/operator-crds/Chart.yaml",
];

/// `X.Y.Z`, digits only.
fn is_version(s: &str) -> bool {
    let parts: Vec<_> = s.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// The version of the first line that is `<prefix>X.Y.Z<suffix>` as a whole.
fn find<'a>(
    mut lines: impl Iterator<Item = &'a str>,
    prefix: &str,
    suffix: &str,
) -> Option<String> {
    lines.find_map(|l| {
        let v = l.strip_prefix(prefix)?.strip_suffix(suffix)?;
        is_version(v).then(|| v.to_string())
    })
}

/// The files, read from a checkout.
struct Files {
    config: String,
    manifest: String,
    cargo: String,
    /// Each crate's Cargo.toml: its path and its text.
    crates: Vec<(String, String)>,
    /// `operator` and `operator-crds`.
    charts: [String; 2],
}

impl Files {
    fn read(root: &Path) -> Result<Self> {
        let read = |path: &str| {
            let path = root.join(path);
            std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))
        };
        let mut crates = Vec::new();
        for parent in ["crates", "bin"] {
            let dir = root.join(parent);
            for entry in
                std::fs::read_dir(&dir).with_context(|| format!("read {}", dir.display()))?
            {
                let path = format!(
                    "{parent}/{}/Cargo.toml",
                    entry?.file_name().to_string_lossy()
                );
                if root.join(&path).is_file() {
                    crates.push((path.clone(), read(&path)?));
                }
            }
        }
        crates.sort();
        Ok(Self {
            config: read("release-please-config.json")?,
            manifest: read(".release-please-manifest.json")?,
            cargo: read(FILES[0])?,
            crates,
            charts: [read(FILES[1])?, read(FILES[2])?],
        })
    }
}

/// The problems, and every version as `name`, `version` (empty when it was not found).
fn check(f: &Files) -> (Vec<String>, Vec<(String, String)>) {
    let mut fails = Vec::new();
    let mut versions = Vec::new();
    let mut found =
        |fails: &mut Vec<String>, name: String, version: Option<String>, missing: String| {
            if version.is_none() {
                fails.push(missing);
            }
            versions.push((name, version.unwrap_or_default()));
        };
    let marked = |text: &str| text.lines().filter(|l| l.contains(MARKER)).count();

    let manifest = serde_json::from_str::<serde_json::Value>(&f.manifest)
        .ok()
        .and_then(|m| Some(m.get(".")?.as_str()?.to_string()));
    found(
        &mut fails,
        "manifest".into(),
        manifest,
        ".release-please-manifest.json has no version for the package '.'".into(),
    );
    for file in FILES {
        if !f.config.contains(&format!("\"path\": \"{file}\"")) {
            fails.push(format!(
                "release-please-config.json does not list {file} in extra-files"
            ));
        }
    }

    // Exactly one marked line, `version` of [workspace.package]: every crate takes it.
    let n = marked(&f.cargo);
    if n != 1 {
        fails.push(format!(
            "Cargo.toml has {n} lines marked {MARKER}, want 1 (the workspace's version)"
        ));
    }
    let package = f
        .cargo
        .lines()
        .skip_while(|l| *l != "[workspace.package]")
        .skip(1)
        .take_while(|l| !l.starts_with('['));
    found(
        &mut fails,
        "cargo".into(),
        find(package, "version = \"", &format!("\" # {MARKER}")),
        format!("Cargo.toml: [workspace.package] has no 'version = \"X.Y.Z\" # {MARKER}' line"),
    );
    for (path, text) in &f.crates {
        if !text.lines().any(|l| l == "version.workspace = true") {
            fails.push(format!(
                "{path} does not take the workspace's version (version.workspace = true)"
            ));
        }
    }

    // `version` and `appVersion`, both marked, nothing else marked.
    for (chart, text) in ["operator", "operator-crds"].iter().zip(&f.charts) {
        let n = marked(text);
        if n != 2 {
            fails.push(format!(
                "deploy/{chart}/Chart.yaml has {n} lines marked {MARKER}, want 2 (version, appVersion)"
            ));
        }
        found(
            &mut fails,
            format!("{chart}.version"),
            find(text.lines(), "version: ", &format!(" # {MARKER}")),
            format!("deploy/{chart}/Chart.yaml has no 'version: X.Y.Z # {MARKER}' line"),
        );
        found(
            &mut fails,
            format!("{chart}.appVersion"),
            find(text.lines(), "appVersion: \"", &format!("\" # {MARKER}")),
            format!("deploy/{chart}/Chart.yaml has no 'appVersion: \"X.Y.Z\" # {MARKER}' line"),
        );
    }
    (fails, versions)
}

/// One version everywhere: the wanted one, or else the manifest's.
fn differing(want: Option<&str>, versions: &[(String, String)]) -> Vec<String> {
    let first = want.unwrap_or(&versions[0].1);
    let tag = if want.is_some() { " (the tag)" } else { "" };
    versions
        .iter()
        .filter(|(_, v)| v != first)
        .map(|(name, v)| format!("{name} is '{v}', not '{first}'{tag}"))
        .collect()
}

pub fn run(want: Option<&str>, dir: Option<&Path>) -> Result<()> {
    if let Some(w) = want
        && !is_version(w)
    {
        refuse!("'{w}' is not a version X.Y.Z");
    }
    let files = Files::read(dir.unwrap_or(&root()))?;
    let (mut fails, versions) = check(&files);
    fails.extend(differing(want, &versions));
    for f in &fails {
        println!("FAIL {f}");
    }
    if !fails.is_empty() {
        bail!("release-version: {} problem(s)", fails.len());
    }
    let list: Vec<String> = versions.iter().map(|(n, v)| format!("{n}={v}")).collect();
    println!("one version: {} ({})", versions[0].1, list.join(" "));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good() -> Files {
        let chart =
            format!("name: x\nversion: 0.9.0 # {MARKER}\nappVersion: \"0.9.0\" # {MARKER}\n");
        Files {
            config: FILES.map(|f| format!("{{ \"path\": \"{f}\" }}\n")).concat(),
            manifest: "{\n  \".\": \"0.9.0\"\n}\n".into(),
            cargo: format!(
                "[workspace]\n\n[workspace.package]\nversion = \"0.9.0\" # {MARKER}\nedition = \"2024\"\n\n[profile.dev]\n"
            ),
            crates: vec![(
                "crates/a/Cargo.toml".into(),
                "[package]\nversion.workspace = true\n".into(),
            )],
            charts: [chart.clone(), chart],
        }
    }

    /// The problems after one edit of the good files.
    fn after(edit: impl FnOnce(&mut Files)) -> Vec<String> {
        let mut files = good();
        edit(&mut files);
        let (mut fails, versions) = check(&files);
        fails.extend(differing(None, &versions));
        fails
    }

    fn one(fails: Vec<String>, text: &str) {
        assert!(fails.iter().any(|f| f.contains(text)), "{text}: {fails:?}");
    }

    #[test]
    fn a_version_is_three_numbers() {
        assert!(is_version("0.9.12"));
        for s in ["", "1.2", "1.2.3.4", "1.2.x", "v1.2.3", "1..3"] {
            assert!(!is_version(s), "{s}");
        }
    }

    #[test]
    fn the_good_files_pass_with_six_versions() {
        assert!(after(|_| ()).is_empty());
        assert_eq!(check(&good()).1.len(), 6);
    }

    #[test]
    fn each_drift_fails() {
        one(
            after(|f| f.manifest = "{}".into()),
            "no version for the package '.'",
        );
        one(
            after(|f| f.config = f.config.replace("Cargo.toml", "x")),
            "does not list Cargo.toml",
        );
        one(
            after(|f| f.cargo = f.cargo.replace(&format!(" # {MARKER}"), "")),
            "Cargo.toml has 0 lines marked",
        );
        one(
            after(|f| f.cargo.push_str(&format!("x = 1 # {MARKER}\n"))),
            "Cargo.toml has 2 lines marked",
        );
        one(
            after(|f| f.cargo = f.cargo.replace("[workspace.package]", "[other]")),
            "[workspace.package] has no 'version",
        );
        one(
            after(|f| f.crates[0].1 = "version = \"0.9.0\"\n".into()),
            "crates/a/Cargo.toml does not take",
        );
        one(
            after(|f| f.charts[1].push_str(&format!("y: 1 # {MARKER}\n"))),
            "operator-crds/Chart.yaml has 3 lines",
        );
        one(
            after(|f| f.charts[0] = f.charts[0].replacen("version: 0.9.0", "version: 0.9", 1)),
            "has no 'version:",
        );
        one(
            after(|f| f.charts[0] = f.charts[0].replace("\"0.9.0\"", "0.9.0")),
            "has no 'appVersion:",
        );
        one(
            after(|f| f.charts[0] = f.charts[0].replacen("0.9.0", "0.8.0", 1)),
            "operator.version is '0.8.0', not '0.9.0'",
        );
    }

    #[test]
    fn a_tag_must_be_every_version() {
        let (_, versions) = check(&good());
        assert!(differing(Some("0.9.0"), &versions).is_empty());
        let fails = differing(Some("1.0.0"), &versions);
        assert_eq!(fails.len(), 6);
        assert_eq!(fails[0], "manifest is '0.9.0', not '1.0.0' (the tag)");
    }

    #[test]
    fn a_word_that_is_no_version_is_refused() {
        let err = run(Some("v1.2.3"), None).unwrap_err();
        assert!(err.downcast_ref::<crate::util::Refused>().is_some());
    }
}
