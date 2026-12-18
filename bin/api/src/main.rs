//! The Platform API: the composition root of the admin dashboard's API (AD-020, §60a).
//!
//! `api --config <file>` reads one YAML configuration file, composes the router of `aap-platform-api` with the Kubernetes
//! objects (`aap-objects-kubernetes`) and the OIDC authenticator (`aap-auth-oidc`), serves it, and serves `/healthz` and
//! `/readyz` on a port of their own. `api --config <file> --check` only says whether the file is usable. `api openapi` prints
//! the OpenAPI document of the API (K8) and needs no file.

mod catalog;
mod config;
mod crl;
mod github_app;
mod mtls;
mod run;
mod serve;

use std::io;
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::Parser;

fn main() -> ExitCode {
    // `api openapi` prints the OpenAPI document of the API and needs no configuration, as the operator's `crdgen` needs none:
    // it is how `docs/api/platform-api-v1.openapi.json` is regenerated.
    if std::env::args().nth(1).as_deref() == Some("openapi") {
        print!("{}", aap_platform_api::openapi::pretty());
        return ExitCode::SUCCESS;
    }
    // One TLS provider for the process, aws-lc-rs, installed before anything dials: its default groups put the hybrid
    // X25519MLKEM768 first (tests/pq_tls.rs). reqwest 0.13 (no provider of its own) and kube read it. One already installed is a bug.
    if rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .is_err()
    {
        eprintln!("api: a TLS provider was installed before start");
        return ExitCode::FAILURE;
    }
    match real_main(run::Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("api: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn real_main(args: run::Args) -> Result<()> {
    // `--check` says whether the file is one the API can work with — the traces it asks for and the filter of its log included,
    // and it reads none of the files they name. A running API never stops for a tracing setting: it warns once and runs with
    // tracing off (`run::run`), because tracing is not a security control.
    if args.check {
        // The first line stays exactly `<file>: ok` — scripts and the image's smoke test match it — and the second says the
        // address `HOST`/`PORT` resolved to (ANR-1564), so a deployment can read back what the pair did.
        let settings = config::load(&args.config)?;
        println!("{}: ok", args.config.display());
        println!("the main listener on {}", settings.listen);
        return Ok(());
    }
    // The file first: its `log.filter` is the subscriber's, so a running API has no `RUST_LOG` to read (ANR-970).
    let settings = config::load(&args.config)?;
    let filter = tracing_subscriber::EnvFilter::new(&settings.log_filter);
    // JSON is one object per line and has no colour; `text` keeps the human line (`log.format`).
    match settings.log_format {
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
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("starting the async runtime")?
        .block_on(run::run(settings))
}
