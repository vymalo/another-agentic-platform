//! Pins the operator's and the Platform API's images, by tag AND digest, in the values file of a COPY of the chart that a release
//! packages (AD-070, release.yml). It refuses a file that git tracks: in git the tags are `sha-<7>` and are written by
//! `cargo xtask chart bump-tag` only. So a release tag lives only in the packaged chart, and no commit on main names a release.

use std::path::Path;

use anyhow::{Context, Result, bail};

use super::values;
use crate::util::{Cmd, is_version, refuse};

/// `sha256:` and 64 lower-case hex digits.
fn is_digest(s: &str) -> bool {
    s.strip_prefix("sha256:").is_some_and(|h| {
        h.len() == 64
            && h.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// The text with the four keys set. An error when one of them is not there exactly once.
fn pin(text: &str, version: &str, operator: &str, api: &str) -> Result<String> {
    let mut lines: Vec<String> = values::lines(text).into_iter().map(String::from).collect();
    let mut wrong = Vec::new();
    for (path, value) in [
        (&["image", "tag"][..], version),
        (&["image", "digest"], operator),
        (&["api", "image", "tag"], version),
        (&["api", "image", "digest"], api),
    ] {
        let found = values::find(&values::lines(text), path);
        match found[..] {
            [at] => {
                let indent = "  ".repeat(path.len() - 1);
                lines[at] = format!("{indent}{}: \"{value}\"\n", path[path.len() - 1]);
            }
            _ => wrong.push(format!("{} {} times", path.join("."), found.len())),
        }
    }
    if !wrong.is_empty() {
        bail!("found {}; want each key once", wrong.join(", "));
    }
    Ok(lines.concat())
}

/// Whether git tracks the file. Only a tracked file makes `git ls-files --error-unmatch` succeed.
fn is_tracked(file: &Path) -> Result<bool> {
    let file = file
        .canonicalize()
        .with_context(|| format!("find {}", file.display()))?;
    let (dir, name) = (file.parent(), file.file_name());
    let (Some(dir), Some(name)) = (dir, name) else {
        bail!("{} is not a file in a directory", file.display());
    };
    let (code, _, _) = Cmd::new("git")
        .args(["ls-files", "--error-unmatch", "--"])
        .arg(name)
        .dir(dir)
        .capture()?;
    Ok(code == 0)
}

pub fn run(file: &Path, version: &str, operator: &str, api: &str) -> Result<()> {
    if !is_version(version) {
        refuse!("refusing version '{version}': expected X.Y.Z (the release tag without its v)");
    }
    for d in [operator, api] {
        if !is_digest(d) {
            refuse!("refusing digest '{d}': expected sha256: and 64 hex digits");
        }
    }
    if !file.is_file() {
        refuse!("no such file: {}", file.display());
    }
    if is_tracked(file)? {
        refuse!(
            "refusing {}: git tracks it, and in git the image tags are sha-<7>, written by `cargo xtask chart bump-tag` only; pin a copy (AD-070)",
            file.display()
        );
    }
    let text = std::fs::read_to_string(file).with_context(|| format!("read {}", file.display()))?;
    let pinned = pin(&text, version, operator, api)
        .with_context(|| format!("not pinned: {} is left as it was", file.display()))?;
    let mut changed = 0;
    for (old, new) in text.lines().zip(pinned.lines()).filter(|(o, n)| o != n) {
        println!("< {old}\n> {new}");
        changed += 1;
    }
    std::fs::write(file, pinned).with_context(|| format!("write {}", file.display()))?;
    println!("pinned: image and api.image to {version} ({changed} lines changed)");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::values::fixture::{DECOYS, changed, real};
    use super::*;
    use crate::util::{Refused, TempDir, root};

    const V: &str = "0.2.0";

    fn digest(c: char) -> String {
        format!("sha256:{}", c.to_string().repeat(64))
    }

    #[test]
    fn the_four_keys_are_set_and_nothing_else() {
        let (op, api) = (digest('1'), digest('2'));
        for text in [DECOYS.to_string(), real()] {
            let pinned = pin(&text, V, &op, &api).unwrap();
            let new: Vec<_> = changed(&text, &pinned).iter().map(|c| c.1).collect();
            assert_eq!(
                new,
                [
                    "  tag: \"0.2.0\"",
                    &format!("  digest: \"{op}\""),
                    "    tag: \"0.2.0\"",
                    &format!("    digest: \"{api}\""),
                ]
            );
            assert_eq!(
                pin(&pinned, V, &op, &api).unwrap(),
                pinned,
                "set, not added"
            );
        }
    }

    #[test]
    fn a_key_that_is_not_there_once_is_an_error() {
        let (op, api) = (digest('1'), digest('2'));
        let none = DECOYS.replace("    digest: \"\"\n", "");
        let err = pin(&none, V, &op, &api).unwrap_err().to_string();
        assert!(err.contains("api.image.digest 0 times"), "{err}");
        let twice = format!("{DECOYS}image:\n  tag: again\n");
        let err = pin(&twice, V, &op, &api).unwrap_err().to_string();
        assert!(err.contains("image.tag 2 times"), "{err}");
    }

    #[test]
    fn the_file_git_tracks_is_refused() {
        let file = root().join("deploy/operator/values.yaml");
        let before = real();
        let err = run(&file, V, &digest('1'), &digest('2')).unwrap_err();
        assert!(err.downcast_ref::<Refused>().is_some());
        assert!(err.to_string().contains("chart bump-tag"));
        assert_eq!(real(), before);
    }

    #[test]
    fn input_it_does_not_understand_is_refused_and_the_file_kept() {
        let dir = TempDir::new("pin").unwrap();
        let file = dir.path().join("values.yaml");
        std::fs::write(&file, DECOYS).unwrap();
        let (op, api) = (digest('1'), digest('2'));
        let long = format!("{api}0");
        let upper = api.replace("sha256", "SHA256");
        for (v, o, a) in [
            ("v0.2.0", &op, &api),
            ("0.2", &op, &api),
            ("latest", &op, &api),
            ("sha-abc1234", &op, &api),
            (V, &"sha256:abc".to_string(), &api),
            (V, &op, &long),
            (V, &op, &upper),
        ] {
            let err = run(&file, v, o, a).unwrap_err();
            assert!(err.downcast_ref::<Refused>().is_some(), "{v} {o} {a}");
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), DECOYS);
        let err = run(&dir.path().join("none.yaml"), V, &op, &api).unwrap_err();
        assert!(err.downcast_ref::<Refused>().is_some());
        // A copy outside git is pinned.
        run(&file, V, &op, &api).unwrap();
        assert_eq!(
            changed(DECOYS, &std::fs::read_to_string(&file).unwrap()).len(),
            4
        );
    }
}
