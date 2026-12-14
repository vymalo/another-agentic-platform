//! The operator: the composition root (AD-020). `crdgen` prints the CRDs; `run` reads one configuration file
//! (`config.example.yaml` documents every key), composes the Kubernetes runtime provider, the store (CloudNativePG, or
//! referenced Secrets) and the controllers, and serves health, metrics and, with a token, the agent registry.
//!
//! `operator activator` runs the activator (AD-087) from the same binary and its own file; its `--check` and exit codes are `run`'s.
//!
//! `operator run --check` reads the file, says whether the operator can work with it, and exits: 0 when it can, 78
//! (`EX_CONFIG`) when it is refused, and 1 for anything else.

mod activator;
mod config;
mod metering;
mod run;
#[cfg(feature = "runtime-kubernetes")]
mod serve;
mod token;

use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

/// The another-agentic-platform operator.
#[derive(Debug, Parser)]
#[command(name = "operator", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Print the CustomResourceDefinitions as multi-document YAML.
    Crdgen,
    /// Print the JSON Schema of the configuration file (ANR-962), as `bin/operator/config.schema.json` holds it.
    Schema,
    /// Run the controllers: reconcile AgentService and AgentConfig objects.
    Run(RunArgs),
    /// Run the activator (AD-058, AD-087): the front that holds a request for a sleeping agent while the operator wakes it, for
    /// one namespace.
    Activator(ActivatorArgs),
    /// Print the JSON Schema of the activator's configuration file, as `bin/operator/activator.config.schema.json` holds it.
    ActivatorSchema,
}

/// The settings of `activator`: where the file is, and whether to stop after reading it.
#[derive(Debug, clap::Args)]
struct ActivatorArgs {
    /// The configuration file (`activator.config.example.yaml` documents every key).
    #[arg(long, default_value = activator::DEFAULT_PATH)]
    config: PathBuf,

    /// Read the configuration file, say whether the activator can work with it, and exit. Needs no cluster.
    #[arg(long)]
    check: bool,
}

/// The settings of `run`: where the file is, and whether to stop after reading it.
#[derive(Debug, clap::Args)]
struct RunArgs {
    /// The configuration file (`config.example.yaml` documents every key).
    #[arg(long, default_value = config::DEFAULT_PATH)]
    config: PathBuf,

    /// Read the configuration file, say whether the operator can work with it, and exit. Needs no cluster and reads no
    /// file the configuration names (a Secret is mounted in the pod, not on the machine that checks a chart).
    #[arg(long)]
    check: bool,
}

fn main() -> ExitCode {
    // One TLS provider for the process, aws-lc-rs, installed before anything dials: its default groups put the hybrid
    // X25519MLKEM768 first (tests/pq_tls.rs). reqwest 0.12 (no provider of its own) and kube read it. One already installed is a bug.
    if rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .is_err()
    {
        eprintln!("operator: a TLS provider was installed before start");
        return ExitCode::FAILURE;
    }
    match real_main(Cli::parse()) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("operator: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn real_main(cli: Cli) -> Result<ExitCode> {
    match cli.command {
        Command::Crdgen => {
            crdgen(&mut io::stdout().lock())?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Schema => {
            print!("{}", config::schema()?);
            Ok(ExitCode::SUCCESS)
        }
        Command::ActivatorSchema => {
            print!("{}", activator::schema()?);
            Ok(ExitCode::SUCCESS)
        }
        Command::Activator(args) => {
            // As `run`: a file that is refused is `EX_CONFIG` (78), one that cannot be read is 1.
            let settings = match activator::load(&args.config) {
                Ok(settings) => settings,
                Err(err) => {
                    eprintln!("operator: {err:#}");
                    return Ok(ExitCode::from(err.exit_code()));
                }
            };
            if args.check {
                println!("{}: ok", args.config.display());
                println!(
                    "the activator for namespace {} on {}",
                    settings.namespace, settings.listen
                );
                return Ok(ExitCode::SUCCESS);
            }
            init_log(&settings.log_filter, settings.log_format);
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .context("starting the async runtime")?
                .block_on(activator::run(settings))?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Run(args) => {
            // The file is the only way in (ANR-962): without it there is nothing to run. A file that is refused is
            // `EX_CONFIG` (78), and one that cannot be read (missing, a directory, no permission) is 1, so that a deployment
            // and a script can tell the author's mistake from a pod whose mount is wrong.
            let settings = match config::load(&args.config) {
                Ok(settings) => settings,
                Err(err) => {
                    eprintln!("operator: {err:#}");
                    return Ok(ExitCode::from(err.exit_code()));
                }
            };
            if args.check {
                // The first line stays exactly `<file>: ok` — scripts and the image's smoke test match it — and the second
                // says the address `HOST`/`PORT` resolved to (ANR-1564).
                println!("{}: ok", args.config.display());
                println!("the registry on {}", settings.listen.registry);
                return Ok(ExitCode::SUCCESS);
            }
            init_log(&settings.log_filter, settings.log_format);
            let result = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .context("starting the async runtime")?
                .block_on(run::run(settings));
            // A reference the file names that gives nothing (a token file that is missing or empty) is the file refused: 78.
            if let Err(err) = &result
                && config::is_reference_refused(err)
            {
                eprintln!("operator: {err:#}");
                return Ok(ExitCode::from(config::EXIT_CONFIG));
            }
            result?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

/// Start the log: the filter, and JSON (one object per line, no colour) or the human line (`log.format`).
fn init_log(filter: &str, format: config::LogFormat) {
    let filter = tracing_subscriber::EnvFilter::try_new(filter)
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    match format {
        config::LogFormat::Json => tracing_subscriber::fmt()
            .json()
            .with_ansi(false)
            .with_env_filter(filter)
            .with_writer(io::stderr)
            .init(),
        config::LogFormat::Text => tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_writer(io::stderr)
            .init(),
    }
}

/// Header of the generated file. `deploy/crds/agents.vymalo.com.yaml` starts with it.
const HEADER: &str = "# Generated by `cargo run -p aap-operator -- crdgen`. Do not edit.\n\
                      # CI fails when this file differs from the output of the command.\n";

/// Write the CRDs of `aap-api` as one YAML document each.
fn crdgen(out: &mut impl Write) -> Result<()> {
    out.write_all(HEADER.as_bytes())?;
    for crd in aap_api::crds() {
        out.write_all(b"---\n")?;
        let yaml = serde_yaml::to_string(&crd).context("serialising a CRD to YAML")?;
        out.write_all(yaml.as_bytes())?;
    }
    out.flush()?;
    Ok(())
}
