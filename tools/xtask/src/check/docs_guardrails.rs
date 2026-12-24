//! The docs guardrails of AA-SSDLC, run by the Docs workflow and by hand (`cargo xtask check docs-guardrails [BASE]`):
//!
//! 1. the agent guide fits its word budget (CLAUDE.md; AGENTS.md is a symlink to it);
//! 2. no page is over 2,400 words, about a 10-minute read, except the ones listed in `tools/docs-check/long-pages.txt`, which wait
//!    for their split. A listed page that is short now fails until its line goes. Vendored skills, release notes, licences and
//!    third-party texts are not counted;
//! 3. the pages this change adds or edits pass the plain-language check, paragraph by paragraph. A paragraph moved verbatim is
//!    skipped, so an untouched page never fails.

use anyhow::{Context, Result, bail};

use crate::util::{Cmd, pass_on, root};

const LISTED: &str = "tools/docs-check/long-pages.txt";
const MAX_WORDS: usize = 2400;
const AGENT_DIRS: [&str; 5] = [
    ".agents/skills/",
    ".claude/",
    ".goose/",
    ".kiro/",
    ".opencode/",
];

fn is_vendored(path: &str) -> bool {
    AGENT_DIRS.iter().any(|d| path.starts_with(d))
        || path.contains("node_modules")
        || path.starts_with("third-party")
}

/// Whether a page's length counts.
fn is_counted(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    !is_vendored(path)
        && !["CHANGELOG", "LICENSE", "LICENCE"]
            .iter()
            .any(|p| name.starts_with(p))
}

/// Whether a changed page is prose of ours: not vendored, generated, copied, or release notes.
fn is_our_prose(path: &str) -> bool {
    !is_vendored(path)
        && path != "CHANGELOG.md"
        && !path.starts_with("docs/.vitepress/")
        && !path.starts_with("docs/reference/crds/")
}

/// What is wrong with a page of `words` words.
fn length_problem(path: &str, words: usize, listed: bool) -> Option<String> {
    match (words > MAX_WORDS, listed) {
        (true, false) => Some(format!("{path}: {words} words, over 2,400: split it")),
        (false, true) => Some(format!(
            "{path}: {words} words, no longer long: remove its line from {LISTED}"
        )),
        _ => None,
    }
}

pub fn run(base: &str) -> Result<()> {
    let skills = ".agents/skills";
    pass_on(
        Cmd::new("node")
            .arg(format!(
                "{skills}/aa-context-budget/scripts/context-budget.mjs"
            ))
            .args(["--strict", "CLAUDE.md"])
            .status()?,
    )?;

    let read = |path: &str| {
        std::fs::read(root().join(path))
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .with_context(|| format!("read {path}"))
    };
    let list = read(LISTED)?;
    let pages = Cmd::new("git").args(["ls-files", "*.md"]).output()?;
    let mut long = Vec::new();
    for page in pages.lines().filter(|p| is_counted(p)) {
        let words = read(page)?.split_ascii_whitespace().count();
        long.extend(length_problem(page, words, list.lines().any(|l| l == page)));
    }
    if !long.is_empty() {
        eprintln!("{}", long.join("\n"));
        bail!(
            "docs-guardrails: {} page(s) of the wrong length",
            long.len()
        );
    }

    let changed = Cmd::new("git")
        .args([
            "diff",
            "--name-only",
            "--diff-filter=AMR",
            base,
            "--",
            "*.md",
        ])
        .output()?;
    let changed: Vec<&str> = changed.lines().filter(|p| is_our_prose(p)).collect();
    if changed.is_empty() {
        println!("prose-check: no changed page");
        return Ok(());
    }
    pass_on(
        Cmd::new("node")
            .arg(format!(
                "{skills}/aa-plain-language/scripts/prose-check.mjs"
            ))
            .args(["--strict", "--diff", base])
            .args(changed)
            .status()?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_page_fails_unless_listed_and_a_listed_one_must_be_long() {
        assert_eq!(length_problem("a.md", 2400, false), None);
        assert_eq!(length_problem("a.md", 2401, true), None);
        assert!(
            length_problem("a.md", 2401, false)
                .unwrap()
                .ends_with("split it")
        );
        assert!(
            length_problem("a.md", 2400, true)
                .unwrap()
                .contains("no longer long")
        );
    }

    #[test]
    fn vendored_and_generated_pages_are_left_out() {
        for path in [
            ".agents/skills/x/SKILL.md",
            ".claude/a.md",
            "docs/node_modules/a.md",
            "third-party/a.md",
        ] {
            assert!(!is_counted(path) && !is_our_prose(path), "{path}");
        }
        for path in [
            "CLAUDE.md",
            ".agents/docs/a.md",
            "docs/a.md",
            "crates/x/README.md",
        ] {
            assert!(is_counted(path) && is_our_prose(path), "{path}");
        }
        assert!(!is_counted("CHANGELOG.md") && !is_our_prose("CHANGELOG.md"));
        assert!(!is_counted("x/LICENSE.md"));
        assert!(
            is_counted("docs/reference/crds/a.md") && !is_our_prose("docs/reference/crds/a.md")
        );
    }
}
