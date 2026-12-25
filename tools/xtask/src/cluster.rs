//! Tests that ask a real cluster, with the `kubectl` and the context of whoever runs them. Point them at a throwaway cluster, or at the
//! one you mean to check.

mod admission;
mod limits_canary;

use anyhow::{Context, Result};
use clap::Subcommand;
use serde_json::Value;

use crate::util;

#[derive(Subcommand)]
pub enum Cmd {
    /// What the admission policy of run pods lets an agent's account make: a dry run of each case against the API server
    RunPodsAdmission {
        /// The namespace of the agent
        namespace: String,
        /// The agent's service, which has run pods on
        service: String,
    },
    /// Whether a sandboxed runtime class still enforces a memory limit. Exit 0: it does. 1: it does not, or was not checked. 2: this cluster cannot tell
    LimitsCanary {
        /// A namespace that exists, and whose admission policy does not guard your own account
        namespace: String,
        /// The RuntimeClass you mean to name in runPods.runtimeClassName
        runtime_class: String,
    },
}

pub fn run(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::RunPodsAdmission { namespace, service } => admission::run(&namespace, &service),
        Cmd::LimitsCanary {
            namespace,
            runtime_class,
        } => limits_canary::run(&namespace, &runtime_class),
    }
}

fn kubectl(args: &[&str]) -> util::Cmd {
    util::Cmd::new("kubectl").args(args)
}

/// What `kubectl get … -o json` answers, or nothing when it fails.
fn get(args: &[&str]) -> Result<Option<Value>> {
    let (code, out, _) = kubectl(&[&["get"], args, &["-o", "json"]].concat()).capture()?;
    if code != 0 {
        return Ok(None);
    }
    serde_json::from_str(&out)
        .map(Some)
        .with_context(|| format!("read what kubectl says of {args:?}"))
}

/// What a job takes back when it ends, and when a person or CI stops it. The commands are known before the objects are made, so one
/// that has nothing to delete must not fail (`--ignore-not-found`).
struct Cleanup(Vec<util::Cmd>);

impl Cleanup {
    /// One for each run of xtask: a process has one handler of its signals.
    fn new(commands: Vec<util::Cmd>) -> Result<Self> {
        let on_signal = commands.clone();
        ctrlc::set_handler(move || {
            take_back(&on_signal);
            std::process::exit(130);
        })
        .context("listen for the signals that stop this job")?;
        Ok(Self(commands))
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        take_back(&self.0);
    }
}

fn take_back(commands: &[util::Cmd]) {
    for command in commands {
        let failure = match command.capture() {
            Ok((0, _, _)) => continue,
            Ok((_, _, err)) => err,
            Err(err) => err.to_string(),
        };
        eprintln!(
            "not cleaned up: `{}`: {}",
            command.line().trim_start_matches("+ "),
            failure.trim()
        );
    }
}
