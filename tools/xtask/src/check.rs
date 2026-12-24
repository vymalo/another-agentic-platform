//! `cargo xtask check <job>`: the small checks that guard one rule. Add a variant to `Cmd` and a line to `run`; the code of a
//! check is a file under `check/`.

mod commit_lint;
mod dependencies;
mod docs_checker;
mod docs_guardrails;
mod no_shell;
mod release_branch_author;
mod release_skip;
mod release_version;

use std::path::PathBuf;

use anyhow::Result;
use clap::Subcommand;

#[derive(Subcommand)]
pub enum Cmd {
    /// No shell script that tools/xtask/shell.allow does not list; no listed script that is gone
    NoShell,
    /// A commit subject is a Conventional Commit (the commit-msg hook and the commit-lint workflow)
    CommitLint {
        /// Read the first line that is not a comment of this message file (the hook)
        #[arg(long, conflicts_with = "message", required_unless_present = "message")]
        file: Option<PathBuf>,
        /// Check this one subject line (CI: the PR title, each commit)
        #[arg(long)]
        message: Option<String>,
    },
    /// TLS is rustls on aws-lc-rs, no ring, no second TLS stack or HTTP client (CARGO_FLAGS, BASE_REF, ALLOW_NEW_PACKAGES)
    Dependencies,
    /// The diagram and link checker judges a `path:line` in a fence, in a URL and in prose as it should (needs node)
    DocsChecker,
    /// The agent guide's word budget, the length of every page and the prose of the changed pages (needs node)
    DocsGuardrails {
        /// The ref the changed pages are read against
        #[arg(default_value = "origin/main")]
        base: String,
    },
    /// The top commit of the release branch is release-please's own (RELEASE_BOT names the App)
    ReleaseBranchAuthor {
        /// The checkout of the release branch
        #[arg(default_value = ".")]
        dir: PathBuf,
    },
    /// Every job-level skip for the release pull request is the exact guard
    ReleaseSkip,
    /// One version for the workspace and both charts, every marker in place; with a version, all are that version
    ReleaseVersion {
        /// X.Y.Z, without a leading v
        version: Option<String>,
        /// The checkout to read (default: the one xtask was built in)
        #[arg(long)]
        root: Option<PathBuf>,
    },
}

pub fn run(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::NoShell => no_shell::run(),
        Cmd::CommitLint { file, message } => commit_lint::run(file.as_deref(), message.as_deref()),
        Cmd::Dependencies => dependencies::run(),
        Cmd::DocsChecker => docs_checker::run(),
        Cmd::DocsGuardrails { base } => docs_guardrails::run(&base),
        Cmd::ReleaseBranchAuthor { dir } => release_branch_author::run(&dir),
        Cmd::ReleaseSkip => release_skip::run(),
        Cmd::ReleaseVersion { version, root } => {
            release_version::run(version.as_deref(), root.as_deref())
        }
    }
}
