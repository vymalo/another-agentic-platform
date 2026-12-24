//! The release pull request's branch must still hold release-please's commit (ANR-1326).
//!
//! release-please force-pushes `release-please--…` on every run. Between that push and the checkout in release-please.yml, anyone
//! with write access can push a commit of their own onto the branch. The lock-file commit then lands on top of it, its author is
//! the App, and the final pull_request run skips every guarded job (ANR-1302), so the person's code merges without CI.
//!
//! This is the local half of the guard: it names the top commit and refuses an author that is not release-please's. It must be
//! built and run from the workflow's own checkout, never from the release branch's tree, or a writer's commit could replace it
//! (release-please.yml checks the release branch out into `release/` for that reason). The decisive half is the GitHub API check
//! there: release-please's commit is created through the API, so GitHub signs it, and a person cannot forge that. A repository
//! ruleset that lets only the release App push to `release-please--**` is the complete fix, and it is an owner setting.

use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::util::Cmd;

const BOT: &str = "vaam-apps[bot]";

/// The App's commits carry `<id>+<slug>[bot]@users.noreply.github.com`, the id being its numeric user id.
fn is_the_app(bot: &str, name: &str, email: &str) -> bool {
    let id = email
        .strip_suffix("@users.noreply.github.com")
        .and_then(|rest| rest.strip_suffix(bot))
        .and_then(|rest| rest.strip_suffix('+'));
    name == bot && id.is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
}

pub fn run(dir: &Path) -> Result<()> {
    let bot = std::env::var("RELEASE_BOT")
        .ok()
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| BOT.to_string());
    println!("{}", judge(dir, &bot)?);
    Ok(())
}

fn judge(dir: &Path, bot: &str) -> Result<String> {
    let dir = std::path::absolute(dir).with_context(|| format!("resolve {}", dir.display()))?;
    let log = Cmd::new("git")
        .dir(&dir)
        .args(["log", "-1", "--format=%an%n%ae%n%h"])
        .output()?;
    let mut lines = log.lines();
    let mut next = || lines.next().unwrap_or_default();
    let (name, email, short) = (next(), next(), next());
    if !is_the_app(bot, name, email) {
        eprintln!(
            "::error::the release branch does not hold release-please's commit: top author is {name} <{email}> ({short})"
        );
        bail!("release-branch-author: refused");
    }
    Ok(format!(
        "the release branch holds release-please's commit ({short}, {name})"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::TempDir;

    // The identity read from `release-please--branches--main` on 2026-11-27.
    const EMAIL: &str = "330611300+vaam-apps[bot]@users.noreply.github.com";

    #[test]
    fn only_the_app_with_its_numeric_address_passes() {
        assert!(is_the_app(BOT, BOT, EMAIL));
        for (name, email, why) in [
            ("A Writer", "writer@example.com", "a person"),
            ("A Writer", EMAIL, "a person with the App's address"),
            (BOT, "evil@example.com", "a wrong address"),
            (
                BOT,
                "evil+vaam-apps[bot]@users.noreply.github.com",
                "a lookalike address",
            ),
            (
                BOT,
                "12evil+vaam-apps[bot]@users.noreply.github.com",
                "an id that is not a number",
            ),
            (BOT, "+vaam-apps[bot]@users.noreply.github.com", "no id"),
            (
                BOT,
                "1+other[bot]@users.noreply.github.com",
                "another App's address",
            ),
            (
                "x+release-please[bot]",
                "x+release-please[bot]@users.noreply.github.com",
                "a lookalike author",
            ),
        ] {
            assert!(!is_the_app(BOT, name, email), "accepted {why}");
        }
    }

    #[test]
    fn the_top_commit_of_the_given_directory_is_read() {
        let repo = TempDir::new("release-branch").unwrap();
        let git = |args: &[&str]| {
            Cmd::new("git")
                .dir(repo.path())
                .args(args)
                .output()
                .unwrap()
        };
        git(&["init", "-q", "-b", "main", "."]);
        let commit = |name: &str, email: &str| {
            Cmd::new("git")
                .dir(repo.path())
                .env("GIT_AUTHOR_NAME", name)
                .env("GIT_AUTHOR_EMAIL", email)
                .env("GIT_COMMITTER_NAME", "x")
                .env("GIT_COMMITTER_EMAIL", "x@example.com")
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "commit",
                    "-q",
                    "--allow-empty",
                    "-m",
                    "chore: x",
                ])
                .output()
                .unwrap();
        };
        commit(BOT, EMAIL);
        assert!(
            judge(repo.path(), BOT)
                .unwrap()
                .contains("holds release-please's commit")
        );
        assert!(judge(repo.path(), "renamed[bot]").is_err());
        commit("A Writer", "writer@example.com");
        assert!(judge(repo.path(), BOT).is_err());
    }
}
