//! Sets the image tag of one component in a values file and says what changed. A tag that is already current changes nothing, so
//! a second run is a no-op and the workflow never commits twice. The `bump` job of operator-image.yml writes the tags in git with
//! it, and `bump-dry-run` runs the same code on pull requests.

use std::path::Path;

use anyhow::{Context, Result, bail};
use clap::ValueEnum;

use super::values;
use crate::util::refuse;

#[derive(Clone, Copy, ValueEnum)]
pub enum Component {
    Operator,
    Api,
}

impl Component {
    fn path(self) -> &'static [&'static str] {
        match self {
            Self::Operator => &["image", "tag"],
            Self::Api => &["api", "image", "tag"],
        }
    }
}

/// `sha-` and seven lower-case hex digits.
fn is_build_tag(tag: &str) -> bool {
    tag.strip_prefix("sha-").is_some_and(|h| {
        h.len() == 7
            && h.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// The current tag, and the new text (`None` when the tag is current). `None` when the file has no such key.
fn bump(text: &str, tag: &str, component: Component) -> Option<(String, Option<String>)> {
    let lines = values::lines(text);
    let path = component.path();
    let at = *values::find(&lines, path).first()?;
    let current = values::value(lines[at]);
    if current.is_empty() {
        return None;
    }
    if current == tag {
        return Some((current, None));
    }
    let line = format!("{}tag: {tag}\n", "  ".repeat(path.len() - 1));
    let mut lines = lines;
    lines[at] = &line;
    Some((current, Some(lines.concat())))
}

pub fn run(file: &Path, tag: &str, component: Component) -> Result<()> {
    if !is_build_tag(tag) {
        refuse!("refusing tag '{tag}': expected sha-<7 hex digits>");
    }
    let text = std::fs::read_to_string(file).with_context(|| format!("read {}", file.display()))?;
    let key = component.path().join(".");
    match bump(&text, tag, component) {
        None => bail!("no {key} found in {}", file.display()),
        Some((_, None)) => println!("unchanged: {key} is already {tag}"),
        Some((current, Some(new))) => {
            std::fs::write(file, new).with_context(|| format!("write {}", file.display()))?;
            println!("changed: {key} {current} -> {tag}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::values::fixture::{DECOYS, changed, real};
    use super::*;
    use crate::util::{Refused, TempDir};

    #[test]
    fn a_new_tag_changes_its_own_line_only() {
        for (component, old, before, after) in [
            (
                Component::Operator,
                "sha-0000000",
                "  tag: sha-0000000 # bumped by CI",
                "  tag: sha-abc1234",
            ),
            (
                Component::Api,
                "sha-1111111",
                "    tag: sha-1111111 # bumped by CI",
                "    tag: sha-abc1234",
            ),
        ] {
            let (current, new) = bump(DECOYS, "sha-abc1234", component).unwrap();
            assert_eq!(current, old);
            assert_eq!(changed(DECOYS, &new.unwrap()), [(before, after)]);
        }
    }

    #[test]
    fn the_current_tag_changes_nothing_quoted_or_not() {
        let quoted = DECOYS.replace("sha-0000000 # bumped by CI", "\"sha-0000000\"");
        for text in [DECOYS, &quoted] {
            let (_, new) = bump(text, "sha-0000000", Component::Operator).unwrap();
            assert!(new.is_none());
        }
    }

    #[test]
    fn a_file_without_the_key_is_an_error() {
        let operator_only = "image:\n  repository: x\n  tag: sha-0000000\n";
        assert!(bump(operator_only, "sha-abc1234", Component::Api).is_none());
        let none = "replicaCount: 1\nimage:\n  repository: x\n";
        assert!(bump(none, "sha-abc1234", Component::Operator).is_none());
        assert!(bump("image:\n  tag:\n", "sha-abc1234", Component::Operator).is_none());
    }

    #[test]
    fn a_tag_that_is_no_build_is_refused_and_the_file_kept() {
        let dir = TempDir::new("bump").unwrap();
        let file = dir.path().join("values.yaml");
        std::fs::write(&file, DECOYS).unwrap();
        for tag in [
            "latest",
            "sha-abc123",
            "sha-abc12345",
            "sha-ABCDEF1",
            "sha-abcdefg",
            "v1.2.3",
            "",
        ] {
            let err = run(&file, tag, Component::Operator).unwrap_err();
            assert!(err.downcast_ref::<Refused>().is_some(), "{tag}");
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), DECOYS);
        assert!(run(&dir.path().join("none.yaml"), "sha-abc1234", Component::Api).is_err());
    }

    #[test]
    fn the_real_file_is_bumped_twice_and_changes_once() {
        let dir = TempDir::new("bump-real").unwrap();
        let file = dir.path().join("values.yaml");
        for component in [Component::Operator, Component::Api] {
            std::fs::write(&file, real()).unwrap();
            run(&file, "sha-1234567", component).unwrap();
            let once = std::fs::read_to_string(&file).unwrap();
            assert_eq!(changed(&real(), &once).len(), 1);
            run(&file, "sha-1234567", component).unwrap();
            assert_eq!(std::fs::read_to_string(&file).unwrap(), once);
        }
    }

    #[test]
    fn a_component_that_is_gone_is_not_accepted() {
        // The usage ingest is removed (AD-069).
        assert!(Component::from_str("usage-ingest", false).is_err());
        assert!(Component::from_str("web", false).is_err());
    }
}
