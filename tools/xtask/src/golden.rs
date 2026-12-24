//! `cargo xtask golden <job>`: checked-in files that another repository's output decides, so they are written by hand.

mod adam_parity;

use anyhow::Result;
use clap::Subcommand;

#[derive(Subcommand)]
pub enum Cmd {
    /// Write the parity goldens of aap-domain from adam-rs's coder chart (needs ADAM_RS_DIR, helm 4, python3 with PyYAML)
    AdamParity {
        /// Compare and write nothing; exit 1 when a golden is stale
        #[arg(long)]
        check: bool,
    },
}

pub fn run(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::AdamParity { check } => adam_parity::run(check),
    }
}
