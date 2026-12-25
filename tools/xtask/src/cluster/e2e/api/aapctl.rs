//! Step 6b: `aapctl` against the deployed API (K9b-1), a second client of its contract. `bin/cli/tests/remote.rs` holds the same command
//! line against the same router over the Memory ports.
//!
//! The token is in the environment of the command, and never an argument: everybody who may list the processes reads those. Every byte
//! it says, the `--verbose` trace included, is kept for the scan of step 7.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use super::super::client::{Person, When};
use super::super::platform_api::{
    self, MODEL, MODEL_KEY, MODEL_SECRET, READ, READER, WRITE, WRITER, absent, is_the_dashboards,
    until_ready,
};
use super::super::{head, list, ok, step};
use super::{AGENT, NAMESPACE, Test, agent_form, agent_path};
use crate::util::Cmd;

const ADMIN: Person = (
    "aapctl-writer",
    "platform:agents.read,platform:agents.write,platform:models.write,platform:secrets.pick",
);
const VIEWER: Person = ("aapctl-reader", READ);
/// The proxy of a runner must not stand between the command and the port-forward.
const PROXIES: [&str; 6] = [
    "HTTPS_PROXY",
    "https_proxy",
    "HTTP_PROXY",
    "http_proxy",
    "ALL_PROXY",
    "all_proxy",
];

pub fn program() -> Result<PathBuf> {
    super::super::program("AAPCTL_BIN", "aap-cli", &[], "aapctl")
}

struct Aapctl<'a> {
    test: &'a Test<'a>,
    program: &'a Path,
    /// The configuration file, this run's own.
    config: PathBuf,
}

/// What one command said.
struct Said {
    code: i32,
    out: String,
    err: String,
}

impl Said {
    fn exits(self, code: i32, what: &str) -> Result<Self> {
        ensure!(
            self.code == code,
            "{what}: wanted exit {code}, got {}: {}",
            self.code,
            head(&self.err, 800)
        );
        Ok(self)
    }

    /// It succeeded, and its output is this one line.
    fn says(self, line: &str, what: &str) -> Result<Self> {
        let said = self.exits(0, what)?;
        ensure!(
            said.out.trim_end() == line,
            "{what}: wanted '{line}', got '{}'",
            head(&said.out, 300)
        );
        Ok(said)
    }

    /// The same, and the trace has no write.
    fn wrote_nothing(self, line: &str, what: &str) -> Result<()> {
        let said = self.says(line, what)?;
        ensure!(
            said.err.contains("> GET") && !said.err.contains("> PUT"),
            "{what} sent a PUT, or left no trace: {}",
            head(&said.err, 600)
        );
        Ok(())
    }

    fn json(&self) -> Result<Value> {
        serde_json::from_str(&self.out)
            .with_context(|| format!("it is not JSON: {}", head(&self.out, 600)))
    }
}

/// The command, with its token where only its own process sees it.
fn command(program: &Path, token: &str, args: &[&str]) -> Cmd {
    PROXIES
        .iter()
        .fold(Cmd::new("env"), |env, name| env.args(["-u", name]))
        .env("AAPCTL_TOKEN", token)
        .env("NO_PROXY", "127.0.0.1,localhost")
        .arg(program)
        .args(args)
}

impl Aapctl<'_> {
    fn with_token(&self, token: &str, args: &[&str], input: &str) -> Result<Said> {
        let command = command(self.program, token, args)
            .args(["--server", &self.test.api.url(), "--config"])
            .arg(&self.config)
            .arg("--verbose");
        let (code, out, err) = command.feed(input.as_bytes())?;
        let mut seen = self.test.run.seen.borrow_mut();
        for text in [&out, &err] {
            seen.push_str(text);
            seen.push('\n');
        }
        Ok(Said { code, out, err })
    }

    /// With a new token: one lasts five minutes, and a wait may be longer.
    fn run(&self, person: Person, args: &[&str]) -> Result<Said> {
        let token = self.test.api.issuer.token(self.test.run, person)?;
        self.with_token(&token, args, "")
    }

    fn file(&self, name: &str, text: &str) -> Result<String> {
        let path = self.test.run.work.path().join(name);
        std::fs::write(&path, text)?;
        Ok(path.to_string_lossy().into_owned())
    }

    /// The model, from a file: a create, and then nothing to write.
    fn model(&self) -> Result<()> {
        let model = json!({
            "apiVersion": "agents.vymalo.com/v1alpha1",
            "kind": "ModelEndpoint",
            "metadata": {"name": MODEL, "namespace": NAMESPACE},
            "spec": {
                "title": "E2E gateway",
                "baseUrl": {"value": "http://model.invalid/v1"},
                "apiKeySecretRef": {"name": MODEL_SECRET, "key": MODEL_KEY},
                "models": ["e2e-model"],
            },
        });
        // JSON is YAML.
        let file = self.file("model.yaml", &model.to_string())?;
        self.run(ADMIN, &["apply", "-f", &file])?
            .says(&format!("model/{MODEL} created"), "apply the model")?;
        is_the_dashboards(self.test.run, &format!("modelendpoint/{MODEL}"))?;
        self.run(ADMIN, &["apply", "-f", &file])?
            .wrote_nothing(&format!("model/{MODEL} unchanged"), "apply the model again")?;
        let models = self
            .run(VIEWER, &["get", "models", "-o", "json"])?
            .exits(0, "list the models")?
            .json()?;
        ensure!(
            list(&models["models"]).any(|model| model["name"] == MODEL),
            "aapctl does not list the model: {models}"
        );
        ok(
            "aapctl applies the model from a file (created, then unchanged with no PUT) and lists it",
        );
        Ok(())
    }

    /// The API makes the agent, `export` prints it, `delete --wait` takes it away, and `apply` makes it again from the file.
    fn agent(&self, title: &str) -> Result<String> {
        self.test
            .api
            .put(WRITER, &agent_path(), When::New, &agent_form(title))?
            .expect(201, "create the agent for aapctl to export")?;
        let exported = self
            .run(VIEWER, &["export", "agent", AGENT])?
            .exits(0, "export the agent")?
            .out;
        for want in ["kind: AgentConfig", "kind: AgentService", MODEL, title] {
            ensure!(
                exported.contains(want),
                "the export does not hold '{want}': {}",
                head(&exported, 600)
            );
        }
        self.delete_agent()?;
        let file = self.file("agent.yaml", &exported)?;
        self.run(ADMIN, &["apply", "-f", &file])?.says(
            &format!("agent/{AGENT} created"),
            "apply the exported agent",
        )?;
        is_the_dashboards(self.test.run, &format!("agentservice/{AGENT}"))?;
        until_ready(|| {
            self.run(VIEWER, &["get", "agent", AGENT, "-o", "json"])?
                .exits(0, "read the agent")?
                .json()
        })?;
        self.run(ADMIN, &["apply", "-f", &file])?
            .wrote_nothing(&format!("agent/{AGENT} unchanged"), "apply the agent again")?;
        ok(
            "the agent that the API made, aapctl exported, deleted with --wait and made again from that file is ready, and applying it again writes nothing",
        );
        Ok(exported)
    }

    fn delete_agent(&self) -> Result<()> {
        self.run(
            ADMIN,
            &["delete", "agent", AGENT, "--wait", "--timeout", "240"],
        )?
        .exits(0, "delete the agent with --wait")?;
        absent(
            self.test.run,
            &format!("agentservice/{AGENT}"),
            "aapctl delete --wait returned",
        )?;
        platform_api::is_gone(self.test.run, AGENT, false)
    }

    /// An old tag is exit 3, a person without the permission is exit 4, and neither writes.
    fn refusals(&self, title: &str, exported: &str) -> Result<()> {
        const MOVED: &str = "E2E aapctl chat, moved";
        let (api, path) = (&self.test.api, agent_path());
        let file = self.file("agent.yaml", exported)?;
        let old = self
            .run(VIEWER, &["get", "agent", AGENT, "-o", "etag"])?
            .exits(0, "the agent's tag")?
            .out;
        let old = old.trim();
        ensure!(!old.is_empty(), "aapctl printed no tag");
        api.with_the_tag(READER, &path, |tag| {
            api.put(WRITER, &path, tag, &agent_form(MOVED))
        })?
        .expect(200, "move the agent")?;
        let stale = self
            .run(ADMIN, &["apply", "-f", &file, "--if-match", old])?
            .exits(3, "apply with the tag of before the change")?;
        ensure!(
            stale.err.contains("412 stale"),
            "the stale apply does not say 412 stale: {}",
            head(&stale.err, 600)
        );
        self.test.is_titled(MOVED, "a stale apply")?;
        self.run(ADMIN, &["apply", "-f", &file])?
            .says(&format!("agent/{AGENT} configured"), "apply without a tag")?;
        self.test.is_titled(title, "apply without a tag")?;
        let edited = exported.replace(title, "E2E aapctl edited");
        ensure!(edited != exported, "the edited copy has no new title");
        let edited = self.file("edited.yaml", &edited)?;
        let refused = self
            .run(VIEWER, &["apply", "-f", &edited])?
            .exits(4, "apply by a reader")?;
        ensure!(
            refused.err.contains(WRITE),
            "the refusal does not name {WRITE}: {}",
            head(&refused.err, 600)
        );
        self.test.is_titled(title, "a refused apply")?;
        ok(format!(
            "an old --if-match is exit 3 (412 stale) and writes nothing, apply with no tag puts the file back, a reader is exit 4 naming {WRITE}"
        ));
        Ok(())
    }

    /// A token kept in a file: `login` has the server accept it, the next command uses it, and `logout` forgets it.
    fn login(&self) -> Result<()> {
        let person = ("aapctl-login", READ);
        let token = self.test.api.issuer.token(self.test.run, person)?;
        self.with_token("", &["login", "--token-stdin"], &(token + "\n"))?
            .exits(0, "login --token-stdin")?;
        let mode = std::fs::metadata(&self.config)
            .context("login wrote no configuration file")?
            .permissions()
            .mode();
        ensure!(
            mode & 0o777 == 0o600,
            "the configuration file has the mode {mode:o}, not 0600"
        );
        let who = self
            .with_token("", &["whoami"], "")?
            .exits(0, "whoami with the kept token")?;
        ensure!(
            who.out.contains(READ),
            "whoami does not list the permission: {}",
            head(&who.out, 400)
        );
        self.with_token("", &["logout"], "")?.exits(0, "logout")?;
        self.with_token("", &["whoami"], "")?
            .exits(4, "whoami after logout")?;
        ok(
            "login --token-stdin keeps the token in a file of mode 0600, whoami uses it and logout forgets it (exit 4 after)",
        );
        Ok(())
    }
}

pub fn run(test: &Test, program: &Path) -> Result<()> {
    const TITLE: &str = "E2E aapctl chat";
    step("6b. aapctl against the deployed API");
    let aapctl = Aapctl {
        test,
        program,
        config: test.run.work.path().join("aapctl.yaml"),
    };
    aapctl.model()?;
    let exported = aapctl.agent(TITLE)?;
    aapctl.refusals(TITLE, &exported)?;
    aapctl.login()?;
    aapctl.delete_agent()?;
    aapctl
        .run(ADMIN, &["delete", "model", MODEL])?
        .exits(0, "delete the model")?;
    absent(
        test.run,
        &format!("modelendpoint/{MODEL}"),
        "aapctl delete model returned",
    )?;
    ok("aapctl deletes the agent, waiting for the operator's finalizer, and then the model");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_is_not_an_argument() {
        let line = command(Path::new("/aapctl"), "t0ken", &["whoami"]).line();
        assert!(line.ends_with(" /aapctl whoami"), "{line}");
        assert!(!line.contains("t0ken"));
    }

    #[test]
    fn a_put_in_the_trace_is_a_write() {
        let said = |err: &str| Said {
            code: 0,
            out: "x unchanged\n".into(),
            err: err.into(),
        };
        assert!(said("> GET /a\n").wrote_nothing("x unchanged", "a").is_ok());
        assert!(
            said("> GET /a\n> PUT /a\n")
                .wrote_nothing("x unchanged", "a")
                .is_err()
        );
        assert!(said("").wrote_nothing("x unchanged", "a").is_err());
        assert!(said("> GET /a\n").wrote_nothing("x created", "a").is_err());
    }
}
