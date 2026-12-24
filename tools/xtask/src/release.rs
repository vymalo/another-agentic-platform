//! `cargo xtask release <job>`: what the release workflows call.

mod homebrew_smoke;

use anyhow::Result;
use clap::Subcommand;

#[derive(Subcommand)]
pub enum Cmd {
    /// Install the released aapctl through Homebrew from a throwaway tap and run it (VERSION and the four *_SHA variables)
    HomebrewSmoke,
}

pub fn run(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::HomebrewSmoke => homebrew_smoke::run(),
    }
}
