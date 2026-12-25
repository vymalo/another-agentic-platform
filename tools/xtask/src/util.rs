//! Helpers shared by every group. A porter adds to this file only what a second job needs; one
//! job's own helper stays in that job's file.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

/// An error for input a job refuses (a bad argument, a file it will not touch): `main` exits 2 for
/// it, as the shell scripts did, and 1 for any other error.
#[derive(Debug)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

/// Returns early with a [`Refused`] error (exit code 2).
macro_rules! refuse {
    ($($arg:tt)*) => {
        return Err($crate::util::Refused(format!($($arg)*)).into())
    };
}
pub(crate) use refuse;

/// A child's exit code that the job passes on as its own (`--check` exits 78, a skipped check 77).
/// `main` exits with it and prints nothing.
#[derive(Debug)]
pub struct Exit(pub i32);

impl std::fmt::Display for Exit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "exit {}", self.0)
    }
}

impl std::error::Error for Exit {}

/// Passes a child's exit code on: `Ok` for 0, an [`Exit`] error for any other.
pub fn pass_on(code: i32) -> Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(Exit(code).into())
    }
}

/// `X.Y.Z`, digits only.
pub fn is_version(s: &str) -> bool {
    let parts: Vec<_> = s.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// A regular file with an execute bit (`[ -x file ]`).
pub fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// A fresh temporary directory (`mktemp -d`) that is removed when it is dropped.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(label: &str) -> Result<Self> {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "xtask-{label}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
        Ok(Self(dir))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The repository root: `tools/xtask/../..`, fixed when xtask is built.
pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("tools/xtask sits two levels below the repository root")
        .to_path_buf()
}

/// The variables a child must not inherit. `cargo run` (the `cargo xtask` alias) and rustup's
/// proxy export them to xtask, and a nested `cargo` that inherits them ignores the
/// `rust-toolchain.toml` of the directory it runs in (`RUSTUP_TOOLCHAIN`) or sees xtask's own
/// package (`CARGO_PKG_*`, `CARGO_MANIFEST_DIR`, ...). `RUSTC_WRAPPER` and `CARGO_HOME`-style
/// settings are the machine's, so they stay.
pub fn is_leaked_var(name: &str) -> bool {
    matches!(
        name,
        "RUSTUP_TOOLCHAIN"
            | "CARGO"
            | "CARGO_MANIFEST_DIR"
            | "CARGO_MANIFEST_PATH"
            | "CARGO_BIN_NAME"
            | "CARGO_CRATE_NAME"
            | "CARGO_PRIMARY_PACKAGE"
    ) || name.starts_with("CARGO_PKG_")
        || name.starts_with("CARGO_BIN_EXE_")
}

fn quote(arg: &str) -> String {
    let plain = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:,@+%".contains(c));
    if plain {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

/// A command to run from the repository root. It echoes its line
/// (`+ prog args`) before it runs.
#[derive(Clone)]
pub struct Cmd {
    prog: String,
    args: Vec<String>,
    dir: Option<PathBuf>,
    envs: Vec<(String, String)>,
}

impl Cmd {
    pub fn new(prog: impl AsRef<OsStr>) -> Self {
        Self {
            prog: prog.as_ref().to_string_lossy().into_owned(),
            args: Vec::new(),
            dir: None,
            envs: Vec::new(),
        }
    }

    /// Runs it in `dir` instead of the repository root.
    pub fn dir(mut self, dir: impl AsRef<Path>) -> Self {
        self.dir = Some(dir.as_ref().to_path_buf());
        self
    }

    /// Sets one variable for the child (after the leaked ones are removed).
    pub fn env(mut self, name: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Self {
        self.envs.push((
            name.as_ref().to_string_lossy().into_owned(),
            value.as_ref().to_string_lossy().into_owned(),
        ));
        self
    }

    pub fn arg(mut self, a: impl AsRef<OsStr>) -> Self {
        self.args.push(a.as_ref().to_string_lossy().into_owned());
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        for a in args {
            self = self.arg(a);
        }
        self
    }

    /// The line echoed before the command runs.
    pub fn line(&self) -> String {
        let mut parts = vec![quote(&self.prog)];
        parts.extend(self.args.iter().map(|a| quote(a)));
        format!("+ {}", parts.join(" "))
    }

    fn command(&self) -> Command {
        let mut c = Command::new(&self.prog);
        c.args(&self.args);
        c.current_dir(self.dir.clone().unwrap_or_else(root));
        for (name, _) in std::env::vars_os() {
            if name.to_str().is_some_and(is_leaked_var) {
                c.env_remove(name);
            }
        }
        c.envs(self.envs.iter().map(|(k, v)| (k, v)));
        c
    }

    /// Runs it, returns its exit code and its standard output; its standard error stays on the
    /// terminal. Only a command that cannot start is an error, so a caller can read the code
    /// (`git grep` exits 1 for "no match").
    pub fn output_code(&self) -> Result<(i32, String)> {
        let out = self
            .command()
            .stderr(Stdio::inherit())
            .output()
            .with_context(|| format!("start {}", self.prog))?;
        Ok((
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        ))
    }

    /// Runs it with every stream on the terminal and returns its exit code. Only a command that
    /// cannot start is an error. Echoes the command line first.
    pub fn status(&self) -> Result<i32> {
        eprintln!("{}", self.line());
        let status = self
            .command()
            .status()
            .with_context(|| format!("start {}", self.prog))?;
        Ok(status.code().unwrap_or(-1))
    }

    /// Runs it and returns its exit code with its standard output and its standard error, both
    /// captured: for a caller that shows the error later, in a message of its own.
    pub fn capture(&self) -> Result<(i32, String, String)> {
        let out = self
            .command()
            .output()
            .with_context(|| format!("start {}", self.prog))?;
        Ok((
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        ))
    }

    /// [`Cmd::capture`], with `input` on its standard input.
    pub fn feed(&self, input: &[u8]) -> Result<(i32, String, String)> {
        use std::io::Write;
        let mut child = self
            .command()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("start {}", self.prog))?;
        let mut stdin = child.stdin.take().context("no standard input")?;
        let out = std::thread::scope(|scope| {
            // It may stop reading before the end: its exit code says whether that is an error.
            scope.spawn(move || stdin.write_all(input));
            child.wait_with_output()
        })
        .with_context(|| format!("wait for {}", self.prog))?;
        Ok((
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        ))
    }

    /// Starts it in the background, with everything it prints in the file `log`. It ends when the
    /// returned [`Background`] is dropped, and also when xtask itself ends, however that happens.
    pub fn background(&self, log: &Path) -> Result<Background> {
        // The shell waits on a pipe that only xtask holds: the pipe closes when xtask is gone. A
        // signal to the whole group ends `cat`, and the command is stopped then too.
        const KEEPER: &str =
            r#"trap : INT TERM HUP; "$@" & cat >/dev/null; kill $! 2>/dev/null; wait $!"#;
        let file = std::fs::File::create(log).with_context(|| format!("make {}", log.display()))?;
        let mut keeper = Cmd::new("sh").args(["-c", KEEPER, "sh", &self.prog]);
        keeper = keeper.args(&self.args);
        keeper.dir.clone_from(&self.dir);
        keeper.envs.clone_from(&self.envs);
        let child = keeper
            .command()
            .stdin(Stdio::piped())
            .stdout(file.try_clone()?)
            .stderr(file)
            .spawn()
            .with_context(|| format!("start {}", self.prog))?;
        Ok(Background {
            child,
            log: log.to_path_buf(),
        })
    }

    /// Runs it, returns its standard output; its standard error stays on the terminal. An exit
    /// code other than 0 is an error, and so is a command that cannot start.
    pub fn output(&self) -> Result<String> {
        let (code, out) = self.output_code()?;
        if code != 0 {
            bail!(
                "`{}` failed (exit {code})",
                self.line().trim_start_matches("+ ")
            );
        }
        Ok(out)
    }
}

/// A command that runs in the background: see [`Cmd::background`].
pub struct Background {
    child: std::process::Child,
    log: PathBuf,
}

impl Background {
    /// What it printed so far.
    pub fn printed(&self) -> Result<String> {
        std::fs::read_to_string(&self.log).with_context(|| format!("read {}", self.log.display()))
    }
}

impl Drop for Background {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_holds_the_workspace_files() {
        assert!(root().join("tools/xtask/Cargo.toml").is_file());
        assert!(root().join("CLAUDE.md").is_file());
    }

    #[test]
    fn a_child_does_not_inherit_the_toolchain_of_xtask() {
        assert!(is_leaked_var("RUSTUP_TOOLCHAIN"));
        assert!(is_leaked_var("CARGO_PKG_NAME"));
        assert!(!is_leaked_var("CARGO_HOME"));
        assert!(!is_leaked_var("RUSTC_WRAPPER"));
    }

    #[test]
    fn a_command_line_is_quoted_like_a_shell_would() {
        let c = Cmd::new("git").args(["log", "a b", "it's"]);
        assert_eq!(c.line(), r"+ git log 'a b' 'it'\''s'");
    }

    #[test]
    fn a_background_command_ends_with_its_handle() {
        let dir = TempDir::new("background").unwrap();
        let started = Cmd::new("sh")
            .args(["-c", "echo $$; exec sleep 60"])
            .background(&dir.path().join("log"))
            .unwrap();
        let pid = loop {
            if let Some((pid, _)) = started.printed().unwrap().split_once('\n') {
                break pid.to_string();
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        let runs = || Cmd::new("kill").args(["-0", &pid]).capture().unwrap().0 == 0;
        assert!(runs());
        drop(started);
        assert!(!runs());
    }
}
