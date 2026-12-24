//! Every job-level skip for the release pull request must be the exact guard ANR-1302 added: the App as the pull request's author
//! and as the run's actor, inside the `!( … )`, so the job runs for everything else. They are copies, because a job-level `if:`
//! cannot read `env`, so an edit to one copy can drift from the rest and nobody notices (ANR-1323).
//!
//! Each `if:` is read as one guard, its continuation lines included, so a guard folded over several lines is checked and not
//! skipped. Its text is compared, not just the presence of the two clauses: a clause moved outside the `!( … )`, a `||` for a `&&`
//! and a clause in a trailing YAML comment all change what the guard does, and fail. One of the two lines above must hold the
//! ANR-1206 comment. No guard at all fails too: the pattern changed, so the check proved nothing.

use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::util::root;

const CANON: &str = "${{ !(startsWith(github.head_ref, 'release-please--') && github.event.pull_request.head.repo.full_name == github.repository && github.event.pull_request.user.login == 'vaam-apps[bot]' && github.actor == 'vaam-apps[bot]')";
const AUTHOR: &str = "github.event.pull_request.user.login == 'vaam-apps[bot]'";
const ACTOR: &str = "github.actor == 'vaam-apps[bot]'";

/// The line without a YAML comment at its end: a comment must not satisfy a check.
fn without_comment(line: &str) -> &str {
    let mut previous = None;
    for (i, c) in line.char_indices() {
        if c == '#' && previous.is_some_and(char::is_whitespace) {
            return line[..i].trim_end();
        }
        previous = Some(c);
    }
    line
}

/// A line that starts a new key, a list item, or is empty ends the `if:` before it.
fn ends_the_guard(line: &str) -> bool {
    let line = line.trim_start();
    let key = line
        .trim_start_matches(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    line.is_empty()
        || line.starts_with("- ")
        || (key.starts_with(':') && line.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_'))
}

/// The number of guards in a workflow, and the problems as `line: message`.
fn check(text: &str) -> (usize, Vec<String>) {
    let lines: Vec<&str> = text.lines().collect();
    let (mut found, mut problems) = (0, Vec::new());
    let mut i = 0;
    while i < lines.len() {
        let start = i;
        i += 1;
        if !without_comment(lines[start])
            .trim_start()
            .starts_with("if:")
        {
            continue;
        }
        let mut guard = without_comment(lines[start]).to_string();
        while i < lines.len() && !ends_the_guard(without_comment(lines[i])) {
            guard.push(' ');
            guard.push_str(without_comment(lines[i]));
            i += 1;
        }
        if !guard.contains("release-please--") {
            continue;
        }
        found += 1;
        let mut bad = |message: &str| problems.push(format!("{}: {message}", start + 1));
        let guard = guard.split_whitespace().collect::<Vec<_>>().join(" ");
        if !guard.contains(CANON) {
            if !guard.contains(AUTHOR) {
                bad(&format!(
                    "the release-PR skip guard lacks the author check ({AUTHOR})"
                ));
            } else if !guard.contains(ACTOR) {
                bad(&format!(
                    "the release-PR skip guard lacks the actor check ({ACTOR})"
                ));
            } else {
                bad(
                    "the release-PR skip guard is not the exact guard: both checks must sit inside the !( ... ) of one `if:`",
                );
            }
        }
        if !lines[start.saturating_sub(2)..start]
            .iter()
            .any(|l| l.contains("ANR-1206"))
        {
            bad(
                "the release-PR skip guard lost its ANR-1206 comment on one of the two lines above",
            );
        }
    }
    (found, problems)
}

/// Checks every workflow under `dir`: GitHub Actions accepts `.yml` and `.yaml`.
fn check_dir(dir: &Path) -> Result<(usize, Vec<String>)> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .with_context(|| format!("read {}", dir.display()))?
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "yml" || x == "yaml"))
        .collect();
    files.sort();
    let (mut found, mut problems) = (0, Vec::new());
    for file in files {
        let text =
            std::fs::read_to_string(&file).with_context(|| format!("read {}", file.display()))?;
        let (n, bad) = check(&text);
        found += n;
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        problems.extend(bad.iter().map(|p| format!(".github/workflows/{name}:{p}")));
    }
    if found == 0 {
        problems.push(
            "::error::no release-PR skip guard found: the pattern changed, so this check proved nothing"
                .to_string(),
        );
    }
    Ok((found, problems))
}

pub fn run() -> Result<()> {
    let (found, problems) = check_dir(&root().join(".github/workflows"))?;
    for p in &problems {
        eprintln!("{p}");
    }
    if !problems.is_empty() {
        bail!(
            "release-skip: {} problem(s) in {found} guards",
            problems.len()
        );
    }
    println!("{found} release-PR skip guards are the exact guard, with the ANR-1206 comment");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::TempDir;

    const COMMENT: &str = "    # ANR-1206: the release pull request only moves version strings.\n";
    const BRANCH: &str = "startsWith(github.head_ref, 'release-please--')";
    const REPO: &str = "github.event.pull_request.head.repo.full_name == github.repository";

    fn job(above: &str, guard: &str) -> String {
        format!("jobs:\n  test:\n{above}    if: {guard}\n    runs-on: ubuntu-latest\n")
    }

    fn passes(text: &str) {
        assert_eq!(check(text), (1, vec![]), "{text}");
    }

    fn fails(text: &str, why: &str) {
        let (found, problems) = check(text);
        assert_eq!((found, problems.len()), (1, 1), "{text}\n{problems:?}");
        assert!(problems[0].contains(why), "{problems:?}");
    }

    #[test]
    fn the_exact_guard_passes_alone_with_more_clauses_and_folded() {
        passes(&job(COMMENT, &format!("{CANON} }}}}")));
        passes(&job(
            COMMENT,
            &format!("{CANON} && needs.changes.outputs.rust == 'true' }}}}"),
        ));
        passes(&job(COMMENT, &format!(">-\n      {CANON} }}}}")));
        let folded = CANON
            .replace(" && ", "\n        && ")
            .replace("github.head_ref, ", "github.head_ref,\n          ");
        passes(&job(COMMENT, &format!(">-\n      {folded} }}}}")));
    }

    #[test]
    fn a_missing_clause_fails() {
        fails(
            &job(
                COMMENT,
                &format!("${{{{ !({BRANCH} && {REPO} && {AUTHOR}) }}}}"),
            ),
            "lacks the actor check",
        );
        fails(
            &job(
                COMMENT,
                &format!("${{{{ !({BRANCH} && {REPO} && {ACTOR}) }}}}"),
            ),
            "lacks the author check",
        );
        fails(
            &job(
                COMMENT,
                &format!(">-\n      ${{{{ !({BRANCH} && {REPO}\n      && {AUTHOR}) }}}}"),
            ),
            "lacks the actor check",
        );
    }

    #[test]
    fn a_clause_in_a_trailing_comment_does_not_count() {
        fails(
            &job(
                COMMENT,
                &format!("${{{{ !({BRANCH} && {REPO} && {AUTHOR}) }}}} # {ACTOR}"),
            ),
            "lacks the actor check",
        );
    }

    #[test]
    fn a_clause_outside_or_an_or_is_not_the_exact_guard() {
        fails(
            &job(
                COMMENT,
                &format!("${{{{ !({BRANCH} && {REPO}) && {AUTHOR} && {ACTOR} }}}}"),
            ),
            "is not the exact guard",
        );
        fails(
            &job(
                COMMENT,
                &format!("${{{{ !({BRANCH} || {REPO} && {AUTHOR} && {ACTOR}) }}}}"),
            ),
            "is not the exact guard",
        );
    }

    #[test]
    fn the_comment_is_on_one_of_the_two_lines_above() {
        let good = format!("{CANON} }}}}");
        passes(&job(&format!("{COMMENT}    needs: changes\n"), &good));
        fails(&job("", &good), "lost its ANR-1206 comment");
        fails(
            &job(&format!("{COMMENT}    # one\n    # two\n"), &good),
            "lost its ANR-1206 comment",
        );
    }

    #[test]
    fn a_commented_guard_and_another_if_are_not_guards() {
        let text = format!("jobs:\n  test:\n    # if: {CANON} }}}}\n    if: always()\n");
        assert_eq!(check(&text), (0, vec![]));
    }

    #[test]
    fn both_extensions_are_read_and_no_guard_at_all_fails() {
        let dir = TempDir::new("release-skip").unwrap();
        let write = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
        write("none.yml", "jobs:\n  test:\n    runs-on: ubuntu-latest\n");
        let (_, problems) = check_dir(dir.path()).unwrap();
        assert!(
            problems[0].contains("no release-PR skip guard found"),
            "{problems:?}"
        );
        write("a.yml", &job(COMMENT, &format!("{CANON} }}}}")));
        write(
            "b.yaml",
            &job(
                COMMENT,
                &format!("${{{{ !({BRANCH} && {REPO} && {AUTHOR}) }}}}"),
            ),
        );
        let (found, problems) = check_dir(dir.path()).unwrap();
        assert_eq!(found, 2);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].starts_with(".github/workflows/b.yaml:4: "),
            "{problems:?}"
        );
    }
}
