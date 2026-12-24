//! `cargo xtask <group> <job>`: the one entry point for people and CI.
//!
//! Each group is a module that owns its own subcommand enum, so porting a script means adding a variant in that group's file and
//! a file under the group's folder, and nothing here. The jobs are listed in `.agents/docs/reference/commands.md`.

mod check;
mod golden;
mod release;
mod util;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "xtask",
    about = "The repository's checks and tools (.agents/docs/reference/commands.md)",
    version
)]
struct Cli {
    #[command(subcommand)]
    group: Group,
}

#[derive(Subcommand)]
enum Group {
    /// Small checks that guard one rule
    Check {
        #[command(subcommand)]
        job: check::Cmd,
    },
    /// Checked-in files that another repository's output decides
    Golden {
        #[command(subcommand)]
        job: golden::Cmd,
    },
    /// What the release workflows call
    Release {
        #[command(subcommand)]
        job: release::Cmd,
    },
}

fn main() {
    let result = match Cli::parse().group {
        Group::Check { job } => check::run(job),
        Group::Golden { job } => golden::run(job),
        Group::Release { job } => release::run(job),
    };
    if let Err(err) = result {
        if let Some(util::Exit(code)) = err.downcast_ref::<util::Exit>() {
            std::process::exit(*code);
        }
        eprintln!("error: {err:#}");
        let refused = err.downcast_ref::<util::Refused>().is_some();
        std::process::exit(if refused { 2 } else { 1 });
    }
}

#[cfg(test)]
mod tests {
    use super::Cli;
    use clap::CommandFactory;

    #[test]
    fn the_command_line_is_well_formed() {
        Cli::command().debug_assert();
    }
}
