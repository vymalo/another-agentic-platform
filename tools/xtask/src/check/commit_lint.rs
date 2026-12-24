//! The Conventional Commits validator, the single source of truth for the shape of a commit
//! message. The local `commit-msg` hook (`.githooks/commit-msg`) and the commit-lint workflow both
//! call it, so the rule lives in one place and cannot drift. The spec and the reason the type
//! drives the version are in .agents/docs/reference/workflow.md (section "Commits").
//!
//! `check commit-lint --file <path>` reads the first line of a message file that is not a comment
//! (the hook); `--message <line>` reads one subject line (CI: the PR title, each commit).

use std::path::Path;

use anyhow::{Context, Result, bail};

/// The allowed types. Keep in sync with .agents/docs/reference/workflow.md (section "Commits"). `feat` and `fix` drive
/// releases; the rest are changelog-only or hidden.
const TYPES: [&str; 11] = [
    "feat", "fix", "docs", "style", "refactor", "perf", "test", "build", "ci", "chore", "revert",
];

/// The first line of a message file that does not start with `#` (git's comment lines). An empty
/// line is skipped, as the old `sed '/^[^#]/'` did.
pub fn subject_of_file(text: &str) -> String {
    text.lines()
        .find(|l| !l.is_empty() && !l.starts_with('#'))
        .unwrap_or("")
        .to_string()
}

/// Subjects that are not ours to shape: merge commits, git's own Revert, fixup, squash and amend
/// subjects.
pub fn is_skipped(subject: &str) -> bool {
    ["Merge ", "Revert \"", "fixup! ", "squash! ", "amend! "]
        .iter()
        .any(|p| subject.starts_with(p))
}

/// `type(optional-scope)(optional !): description`. The scope is a lowercase kebab or dotted
/// token (a chart name, `deps`, `adr`), the `: ` is mandatory and the description is not empty.
pub fn is_valid(subject: &str) -> bool {
    let Some(kind) = TYPES.iter().find(|t| subject.starts_with(*t)) else {
        return false;
    };
    let mut rest = &subject[kind.len()..];
    if let Some(after) = rest.strip_prefix('(') {
        let Some(close) = after.find(')') else {
            return false;
        };
        let scope = &after[..close];
        let ok = !scope.is_empty()
            && scope
                .chars()
                .all(|c| matches!(c, 'a'..='z' | '0'..='9' | '.' | '_' | '/' | '-'));
        if !ok {
            return false;
        }
        rest = &after[close + 1..];
    }
    rest = rest.strip_prefix('!').unwrap_or(rest);
    rest.strip_prefix(": ").is_some_and(|d| !d.is_empty())
}

const REJECTION: &str = "\u{2716} commit-lint: message is not a valid Conventional Commit.

  required shape:
    <type>[optional-scope][!]: <description>

  allowed <type>: feat fix docs style refactor perf test build ci chore revert
  <scope>       : optional, lowercase — a chart name (core-gateway, observability),
                  or deps / adr / release …  e.g. feat(core-gateway): …
  !             : optional breaking-change marker  e.g. feat(mcp)!: …

  examples:
    feat(observability): add rate-limit quota dashboard
    fix(ai-model): spell out invert:false on BackendTrafficPolicy headers
    docs(adr): ADR 0009 — record a decision
    chore(deps): bump azure/setup-helm to v5
    refactor(core-gateway)!: rename the AuthConfig host key   (breaking)

  why it matters: 'type' decides the version bump (feat→minor,
  fix→patch, ! / BREAKING CHANGE→major) and the CHANGELOG section.
  full spec: .agents/docs/reference/workflow.md (section \"Commits\")";

/// The text printed to stderr for a rejected subject.
pub fn rejection(subject: &str) -> String {
    REJECTION.replacen(
        "\n\n  required shape:",
        &format!("\n\n  offending subject:\n    {subject}\n\n  required shape:"),
        1,
    )
}

pub fn run(file: Option<&Path>, message: Option<&str>) -> Result<()> {
    let subject = match (file, message) {
        (Some(path), None) => {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("read {}", path.display()))?;
            subject_of_file(&text)
        }
        (None, Some(m)) => m.to_string(),
        _ => bail!("give --file <path> or --message <subject>"),
    };
    if is_skipped(&subject) {
        return Ok(());
    }
    if is_valid(&subject) {
        // A soft nudge only, it never fails: tight subjects make a readable changelog.
        if subject.len() > 100 {
            eprintln!(
                "commit-lint: note — subject is {} chars (>100); consider tightening.",
                subject.len()
            );
        }
        return Ok(());
    }
    eprintln!("{}", rejection(&subject));
    bail!("commit-lint: rejected")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conventional_subject_passes() {
        for s in [
            "feat: add a thing",
            "fix(core-gateway): spell it out",
            "chore(deps): bump x",
            "refactor(core-gateway)!: rename the key",
            "docs(adr/0009.x): record",
            "revert: undo",
        ] {
            assert!(is_valid(s), "{s}");
        }
    }

    #[test]
    fn a_wrong_shape_fails() {
        for s in [
            "",
            "add a thing",
            "feature: add",
            "feat add",
            "feat:add",
            "feat: ",
            "feat(): x",
            "feat(Upper): x",
            "feat(scope: x",
            "feat(a b): x",
            "Feat: x",
            "feat!(scope): x",
            "featx: x",
        ] {
            assert!(!is_valid(s), "{s:?}");
        }
    }

    #[test]
    fn git_made_subjects_are_skipped() {
        for s in [
            "Merge branch 'a' into b",
            "Revert \"feat: x\"",
            "fixup! feat: x",
            "squash! x",
            "amend! x",
        ] {
            assert!(is_skipped(s), "{s}");
        }
        assert!(!is_skipped("Merged work"));
    }

    #[test]
    fn the_subject_of_a_file_is_its_first_line_that_is_not_a_comment() {
        assert_eq!(subject_of_file("# comment\n\nfeat: x\n\nbody\n"), "feat: x");
        assert_eq!(subject_of_file("# only comments\n"), "");
    }

    #[test]
    fn the_rejection_names_the_subject() {
        let text = rejection("add a thing");
        assert!(
            text.contains("offending subject:\n    add a thing\n"),
            "{text}"
        );
        assert!(text.contains("required shape:"));
    }

    #[test]
    fn run_fails_on_a_bad_subject_and_passes_a_good_one() {
        assert!(run(None, Some("feat: ok")).is_ok());
        assert!(run(None, Some("nope")).is_err());
        assert!(run(None, Some("Merge x")).is_ok());
    }
}
