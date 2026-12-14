//! `aapctl`: see the library for what it does. This only gives it the process's streams and maps its answer to the exit code.

use std::io;
use std::process::ExitCode;

fn main() -> ExitCode {
    // One TLS provider for the process, aws-lc-rs, installed before anything dials: its default groups put the hybrid
    // X25519MLKEM768 first (tests/pq_tls.rs). reqwest 0.12 (no provider of its own) and kube read it. One already installed is a bug.
    if rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .is_err()
    {
        eprintln!("aapctl: a TLS provider was installed before start");
        return ExitCode::FAILURE;
    }
    let code = aap_cli::run(
        std::env::args_os(),
        &mut io::stdin().lock(),
        &mut io::stdout().lock(),
        &mut io::stderr().lock(),
    );
    ExitCode::from(code)
}
