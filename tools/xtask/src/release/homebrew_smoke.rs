//! Proves that a release's binaries install through Homebrew on this platform, and that the installed command runs.
//!
//! What it proves: the four URLs and SHA-256 values of the generated formula are the release's, the download for this platform
//! installs, and `aapctl --version` and `aapctl validate -f examples/coder.yaml` work from the installed path. What it does not
//! prove: that aapctl can reach a Platform API, that a person can sign in, or that macOS Gatekeeper accepts the unsigned binary (a
//! formula download is not quarantined; a notarised build is out of scope, AD-071).
//!
//! The tap is a throwaway one made here, so the pull request on the real tap is opened only after this has passed on every platform.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

use crate::util::{Cmd, is_executable, pass_on, refuse};

const TAP: &str = "vymalo/aapctl-smoke";
const LINUX_BREW: &str = "/home/linuxbrew/.linuxbrew/bin/brew";

/// In the order `write-aapctl-formula.mjs` takes them.
const VARIABLES: [&str; 5] = [
    "VERSION",
    "LINUX_X86_64_SHA",
    "LINUX_AARCH64_SHA",
    "DARWIN_X86_64_SHA",
    "DARWIN_ARM64_SHA",
];

/// Variables the children get on top of this process's own; the last value of a name wins.
#[derive(Default)]
struct Env(Vec<(String, String)>);

impl Env {
    fn get(&self, name: &str) -> Option<String> {
        self.0
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
            .or_else(|| std::env::var(name).ok())
    }

    /// The program as the children's `PATH` finds it: a child is looked up on its own `PATH` on Linux only.
    fn cmd(&self, prog: &str) -> Cmd {
        let found = self.which(prog).unwrap_or_else(|| prog.into());
        self.0.iter().fold(Cmd::new(found), |c, (n, v)| c.env(n, v))
    }

    fn which(&self, prog: &str) -> Option<PathBuf> {
        if prog.contains('/') {
            return Some(prog.into());
        }
        std::env::split_paths(&self.get("PATH")?)
            .map(|d| d.join(prog))
            .find(|p| is_executable(p))
    }

    /// Runs it with the streams on the terminal; its exit code is the job's.
    fn run(&self, prog: &str, args: &[&str]) -> Result<()> {
        pass_on(self.cmd(prog).args(args).status()?)
    }

    /// Its output without the trailing newline.
    fn read(&self, prog: &str, args: &[&str]) -> Result<String> {
        let (code, out) = self.cmd(prog).args(args).output_code()?;
        pass_on(code)?;
        Ok(out.trim_end().to_string())
    }
}

/// Adds what `eval "$(brew shellenv)"` sets. bash evaluates Homebrew's own lines, so no shell syntax is parsed here.
fn linux_env(mut env: Env, brew: &Path) -> Result<Env> {
    if !is_executable(brew) {
        bail!("{} is not an executable file", brew.display());
    }
    let script = r#"set -euo pipefail; eval "$("$1" shellenv)"; env -0"#;
    let set = env.read("bash", &["-c", script, "bash", &brew.to_string_lossy()])?;
    env.0.extend(
        set.split('\0')
            .filter_map(|pair| pair.split_once('='))
            .map(|(n, v)| (n.to_string(), v.to_string())),
    );
    let found = env.which("brew");
    if found.as_deref() != Some(brew) {
        bail!("brew on PATH is {found:?}, not {}", brew.display());
    }
    Ok(env)
}

fn smoke(mut env: Env, linux_brew: &Path) -> Result<()> {
    let mut values = Vec::new();
    for name in VARIABLES {
        match env.get(name).filter(|v| !v.is_empty()) {
            Some(value) => values.push(value),
            None => refuse!("{name} is not set"),
        }
    }
    let version = &values[0];
    if env.read("uname", &["-s"])? == "Linux" {
        env = linux_env(env, linux_brew)?;
    }
    env.run("brew", &["--version"])?;

    env.run("brew", &["tap-new", "--no-git", TAP])?;
    let tap = env.read("brew", &["--repository", TAP])?;
    let mut write = vec!["tools/release/write-aapctl-formula.mjs", &tap];
    write.extend(values.iter().map(String::as_str));
    env.run("node", &write)?;

    // Fully qualified, as the tap's README asks: the name selects this tap and the formula type.
    env.run("brew", &["install", "--formula", &format!("{TAP}/aapctl")])?;
    let aapctl = format!("{}/bin/aapctl", env.read("brew", &["--prefix"])?);
    if !is_executable(Path::new(&aapctl)) {
        bail!("{aapctl} is not an executable file");
    }
    let says = env.read(&aapctl, &["--version"])?;
    println!("{says}");
    if !says.contains(version.as_str()) {
        bail!("aapctl --version says '{says}', not {version}");
    }
    env.run(&aapctl, &["validate", "-f", "examples/coder.yaml"])
}

pub fn run() -> Result<()> {
    smoke(Env::default(), Path::new(LINUX_BREW))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::{Exit, Refused, TempDir};
    use std::fs;

    /// Writes a program. `install` makes the file that runs, not this process: a program another test starts holds this process's
    /// open files until it has started, and Linux does not run a file that is open for writing (ETXTBSY).
    fn stub(path: &Path, body: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text = path.with_extension("text");
        fs::write(&text, format!("#!/bin/sh\n{body}\n")).unwrap();
        Cmd::new("install")
            .args(["-m", "755"])
            .arg(&text)
            .arg(path)
            .output()
            .unwrap();
    }

    /// A runner of `os` whose brew, node and aapctl write their arguments to `calls`.
    struct Runner {
        dir: TempDir,
        env: Vec<(String, String)>,
    }

    impl Runner {
        fn new(os: &str) -> Self {
            let dir = TempDir::new("brew").unwrap();
            let d = dir.path().display().to_string();
            let bin = dir.path().join("bin");
            stub(&bin.join("uname"), &format!("echo {os}"));
            stub(&bin.join("node"), &format!("echo \"node $*\" >> {d}/calls"));
            stub(
                &dir.path().join("prefix/bin/aapctl"),
                &format!(
                    "echo \"aapctl $*\" >> {d}/calls\n[ \"$1\" != --version ] || echo \"aapctl $SAYS\""
                ),
            );
            let brew = format!(
                r#"[ "$1" = shellenv ] && {{ echo "export PATH=\"{d}/linuxbrew:$PATH\";"; exit 0; }}
echo "brew $*" >> {d}/calls
[ "$FAIL_BREW" = "$1" ] && exit 9
case "$1" in --repository) echo {d}/tap ;; --prefix) echo {d}/prefix ;; esac"#
            );
            stub(&dir.path().join("linuxbrew/brew"), &brew);
            if os != "Linux" {
                stub(&bin.join("brew"), &brew);
            }
            let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
            let mut env = vec![("PATH".to_string(), path), ("SAYS".into(), "1.2.3".into())];
            for (n, v) in VARIABLES.iter().zip(["1.2.3", "a", "b", "c", "d"]) {
                env.push((n.to_string(), v.to_string()));
            }
            Self { dir, env }
        }

        fn set(mut self, name: &str, value: &str) -> Self {
            self.env.push((name.into(), value.into()));
            self
        }

        fn run(&self) -> Result<()> {
            smoke(
                Env(self.env.clone()),
                &self.dir.path().join("linuxbrew/brew"),
            )
        }

        fn calls(&self) -> String {
            fs::read_to_string(self.dir.path().join("calls")).unwrap_or_default()
        }
    }

    #[test]
    fn both_systems_install_the_formula_from_the_throwaway_tap_and_run_it() {
        for os in ["Linux", "Darwin"] {
            let r = Runner::new(os);
            r.run().expect(os);
            let tap = r.dir.path().join("tap");
            assert_eq!(
                r.calls(),
                format!(
                    "brew --version\nbrew tap-new --no-git {TAP}\nbrew --repository {TAP}\n\
                     node tools/release/write-aapctl-formula.mjs {} 1.2.3 a b c d\n\
                     brew install --formula {TAP}/aapctl\nbrew --prefix\n\
                     aapctl --version\naapctl validate -f examples/coder.yaml\n",
                    tap.display()
                )
            );
        }
    }

    #[test]
    fn another_version_or_no_binary_fails() {
        assert!(Runner::new("Linux").set("SAYS", "1.2.2").run().is_err());
        let r = Runner::new("Darwin");
        fs::remove_file(r.dir.path().join("prefix/bin/aapctl")).unwrap();
        assert!(r.run().is_err());
    }

    #[test]
    fn a_failing_brew_step_keeps_its_exit_code() {
        for step in ["--version", "tap-new", "install"] {
            let err = Runner::new("Linux")
                .set("FAIL_BREW", step)
                .run()
                .unwrap_err();
            assert_eq!(err.downcast_ref::<Exit>().map(|e| e.0), Some(9), "{step}");
        }
    }

    #[test]
    fn a_missing_variable_is_refused_before_anything_runs() {
        for name in VARIABLES {
            let r = Runner::new("Linux").set(name, "");
            assert!(
                r.run().unwrap_err().downcast_ref::<Refused>().is_some(),
                "{name}"
            );
            assert_eq!(r.calls(), "");
        }
    }

    #[test]
    fn linux_needs_the_linuxbrew_brew() {
        let r = Runner::new("Linux");
        fs::remove_file(r.dir.path().join("linuxbrew/brew")).unwrap();
        assert!(r.run().is_err());
        assert_eq!(r.calls(), "");
    }
}
