//! Step 6a: tool providers made through the API, and the operator's probe of them (K3b).

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use super::super::client::{Person, When};
use super::super::platform_api::{MODEL_KEY, MODEL_SECRET};
use super::super::{Background, POLL, Run, list, ok, program, secs, step, until};
use super::Test;
use crate::util::Cmd;

const TOOLER: Person = (
    "tooler",
    "platform:toolproviders.write,platform:agents.read,platform:secrets.pick",
);

/// The stub MCP server (`crates/tool-probe/examples/test-mcp.rs`), a program on this machine that lists three tools.
pub struct Server {
    _process: Background,
    url: String,
    pub port: u16,
}

impl Server {
    pub fn start(run: &Run, host: &str) -> Result<Self> {
        let target = ["--example", "test-mcp", "--features", "testkit"];
        let binary = program(
            "TEST_MCP_BIN",
            "aap-tool-probe",
            &target,
            "examples/test-mcp",
        )?;
        let process = Cmd::new(binary)
            .args(["--listen", "0.0.0.0:0"])
            .args(["--tools", "list_pods,get_pod,list_namespaces"])
            .background(&run.work.path().join("mcp.log"))?;
        let port = until(secs(30), secs(1), "the stub MCP server to start", || {
            let log = process.printed()?;
            port_of(&log).with_context(|| format!("it said: {log}"))
        })?;
        Ok(Self {
            _process: process,
            url: format!("http://{host}:{port}/mcp"),
            port,
        })
    }
}

fn port_of(log: &str) -> Option<u16> {
    log.lines()
        .find_map(|line| line.strip_prefix("listening on http://"))?
        .strip_suffix("/mcp")?
        .rsplit_once(':')?
        .1
        .parse()
        .ok()
}

/// The status and the reason of the condition `Reachable`.
fn reachable(provider: &Value) -> Option<(&str, &str)> {
    let found = list(&provider["status"]["conditions"])
        .find(|condition| condition["type"] == "Reachable")?;
    Some((found["status"].as_str()?, found["reason"].as_str()?))
}

fn form(name: &str, url: &str, headers: Value) -> Value {
    json!({"name": name, "title": "E2E MCP", "url": url, "headers": headers, "tools": [], "optional": false})
}

pub fn run(test: &Test, server: &Server) -> Result<()> {
    step("6a. tool providers, probed by the operator");
    let secret = json!({"secret": MODEL_SECRET, "key": MODEL_KEY});
    let header = json!({"Authorization": {"prefix": "Bearer ", "secret": secret}});
    let tools = json!(["get_pod", "list_namespaces", "list_pods"]);
    for (name, headers, want, listed) in [
        ("e2e-mcp", json!({}), ("True", "Probed"), tools),
        // The operator reads no Secret, so it does not ask a server that needs a header.
        (
            "e2e-mcp-header",
            header,
            ("Unknown", "NeedsHeader"),
            Value::Null,
        ),
    ] {
        let path = format!("/v1/tool-servers/{name}");
        test.api
            .put(TOOLER, &path, When::New, &form(name, &server.url, headers))?
            .expect(201, &format!("create {name}"))?
            .etag()?;
        let provider = until(secs(120), POLL, &format!("{name} to be judged"), || {
            let (provider, _) = test.api.now(TOOLER, &path)?;
            let (status, _) = reachable(&provider).context("no condition Reachable yet")?;
            ensure!(status == want.0, "it is {}", provider["status"]);
            Ok(provider)
        })?;
        let status = &provider["status"];
        ensure!(
            reachable(&provider) == Some(want),
            "{name} is not {want:?}: {status}"
        );
        ensure!(
            status["probe"]["tools"] == listed,
            "the tools of {name} are not {listed}: {status}"
        );
    }
    ok(
        "the operator reached the MCP server through toolProbe: Reachable True, Probed, with its three tools; one that names a header is Unknown, NeedsHeader, with no tools",
    );
    for name in ["e2e-mcp", "e2e-mcp-header"] {
        let path = format!("/v1/tool-servers/{name}");
        test.api
            .with_the_tag(TOOLER, &path, |tag| test.api.delete(TOOLER, &path, tag))?
            .expect(204, &format!("delete {name}"))?;
    }
    ok("both are deleted with their ETags");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_port_is_the_one_of_the_line_it_prints() {
        let line = "listening on http://0.0.0.0:41/mcp\n";
        assert_eq!(port_of(line), Some(41));
        assert_eq!(port_of("test-mcp: no\n"), None);
        assert_eq!(port_of("listening on http://0.0.0.0:41/other\n"), None);
    }
}
