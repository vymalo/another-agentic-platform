//! `HOST` and `PORT` fill the API's main listener (ANR-1564, AD-064 amended): the file's `listen` wins when it says one,
//! the environment fills in when the file leaves it out, and a pair that does not make an address is refused rather than
//! silently ignored.

#![allow(clippy::expect_used, clippy::unwrap_used)] // tests may

use std::path::{Path, PathBuf};
use std::process::Command;

fn api() -> Command {
    Command::new(env!("CARGO_BIN_EXE_api"))
}

/// A file of its own under the target directory, so a test never writes where another reads.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("anr1564")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The checked-in example without its `listen:` line: the file leaves the main listener out, so the environment fills it.
fn without_listen(dir: &Path) -> PathBuf {
    let text =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("config.example.yaml"))
            .unwrap();
    let stripped: String = text
        .lines()
        .filter(|l| !l.trim_start().starts_with("listen:"))
        .map(|l| format!("{l}\n"))
        .collect();
    assert!(
        !stripped.contains("\nlisten:"),
        "the `listen:` line is still there"
    );
    let path = dir.join("config.yaml");
    std::fs::write(&path, stripped).unwrap();
    path
}

fn example(dir: &Path) -> PathBuf {
    let text =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("config.example.yaml"))
            .unwrap();
    let path = dir.join("config.yaml");
    std::fs::write(&path, text).unwrap();
    path
}

fn check(config: &Path, env: &[(&str, &str)]) -> (Option<i32>, String, String) {
    let mut command = api();
    command.arg("--config").arg(config).arg("--check");
    command.env_remove("HOST").env_remove("PORT");
    for (key, value) in env {
        command.env(key, value);
    }
    let out = command.output().expect("runs the api");
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn host_and_port_fill_the_main_listener_when_the_file_leaves_it_out() {
    let dir = scratch("fills");
    let config = without_listen(&dir);
    let (code, stdout, stderr) = check(&config, &[("HOST", "0.0.0.0"), ("PORT", "9000")]);
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    assert!(
        stdout.contains("the main listener on 0.0.0.0:9000")
            && stdout.lines().next().is_some_and(|l| l.ends_with(": ok")),
        "--check does not report the resolved address: {stdout}"
    );
}

#[test]
fn without_them_the_default_stands() {
    let dir = scratch("default");
    let config = without_listen(&dir);
    let (code, stdout, stderr) = check(&config, &[]);
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    assert!(
        stdout.contains("the main listener on 0.0.0.0:8080")
            && stdout.lines().next().is_some_and(|l| l.ends_with(": ok")),
        "--check does not report the default: {stdout}"
    );
}

#[test]
fn a_file_that_names_listen_wins_over_the_environment() {
    let dir = scratch("file-wins");
    let config = example(&dir); // the example says `listen: 0.0.0.0:8080`
    let (code, stdout, stderr) = check(&config, &[("HOST", "127.0.0.1"), ("PORT", "9000")]);
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    assert!(
        stdout.contains("the main listener on 0.0.0.0:8080"),
        "the file's `listen` did not win: {stdout}"
    );
}

#[test]
fn a_port_that_is_not_a_port_is_refused() {
    let dir = scratch("refused");
    let config = without_listen(&dir);
    let (code, stdout, stderr) = check(&config, &[("HOST", "0.0.0.0"), ("PORT", "not-a-port")]);
    assert_eq!(code, Some(1), "{stdout}{stderr}");
    assert!(
        stderr.contains("HOST and PORT are set but do not make a listen address"),
        "the refusal does not name the pair: {stderr}"
    );
}
