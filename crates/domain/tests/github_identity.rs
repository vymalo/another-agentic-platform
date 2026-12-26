//! A coder that asks for a GitHub identity (`github.identity`) instead of naming an App (ADR 0131, decision 8): the
//! operator finds the person's App and the config resolves as if it had named it.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use aap_api::{GithubApp, SecretKeyRef};
use aap_domain::Externals;
use aap_ports::{EnvValue, VolumeSource};
use common::{assert_issue, issues_with, must_resolve, must_resolve_with, remove, set};
use serde_json::json;

const GITHUB: &str = "/spec/harness/adam/coder/github";

fn app() -> GithubApp {
    GithubApp {
        id: "1001".into(),
        owners: Some(vec!["alice".into()]),
        installation_id: None,
        private_key_secret_ref: SecretKeyRef {
            name: "github-app-1001".into(),
            key: "private-key".into(),
        },
    }
}

fn externals() -> Externals {
    Externals::default().with_default_image("registry.invalid/agent:tag")
}

#[test]
fn an_identity_resolves_to_the_same_agent_as_the_app_it_found() {
    let named = must_resolve_with("coder", &externals(), |_, c| {
        set(
            c,
            &format!("{GITHUB}/app"),
            json!({"id": "1001", "owners": ["alice"],
                   "privateKeySecretRef": {"name": "github-app-1001", "key": "private-key"}}),
        );
    });
    let asked = must_resolve_with("coder", &externals().with_github_app(app()), |_, c| {
        remove(c, &format!("{GITHUB}/app"));
        set(c, &format!("{GITHUB}/identity"), json!({}));
    });
    assert_eq!(asked.digest, named.digest);
}

#[test]
fn an_identity_with_no_app_found_is_refused_naming_the_field() {
    let issues = issues_with("coder", &externals(), |_, c| {
        remove(c, &format!("{GITHUB}/app"));
        set(c, &format!("{GITHUB}/identity"), json!({}));
    });
    assert_issue(&issues, "github.identity", "no GitHub App");
}

#[test]
fn an_identity_beside_an_app_or_a_token_is_refused() {
    let issues = issues_with("coder", &externals().with_github_app(app()), |_, c| {
        set(c, &format!("{GITHUB}/identity"), json!({}));
    });
    assert_issue(
        &issues,
        "github",
        "exactly one of app, token, identity and none",
    );
}

#[test]
fn the_example_still_resolves_with_its_own_app() {
    must_resolve("coder", |_, _| {});
}

/// `github.none`: the coder is told so on purpose, holds no key and names no account.
#[test]
fn a_coder_with_no_github_account_says_so_and_holds_no_key() {
    let agent = must_resolve_with("coder", &externals(), |_, c| {
        remove(c, &format!("{GITHUB}/app"));
        set(c, &format!("{GITHUB}/none"), json!({}));
        remove(c, "/spec/tools/githubMcp");
    });
    let env = &agent.runtime.workloads[0].container.env;
    let auth = env.iter().find(|e| e.name == "GITHUB_AUTH").unwrap();
    assert_eq!(auth.value, EnvValue::Literal("none".into()));
    for absent in [
        "GITHUB_APP_ID",
        "GITHUB_APP_PRIVATE_KEY_PATH",
        "GITHUB_TOKEN",
        "GITHUB_MCP_URL",
    ] {
        assert!(!env.iter().any(|e| e.name == absent), "{absent} is set");
    }
}

#[test]
fn a_coder_with_no_github_account_has_nobody_to_create_or_read_as() {
    let issues = issues_with("coder", &externals(), |_, c| {
        remove(c, &format!("{GITHUB}/app"));
        set(c, &format!("{GITHUB}/none"), json!({}));
        set(
            c,
            "/spec/harness/adam/coder/createRepoOwners",
            json!(["alice"]),
        );
        set(c, "/spec/tools/githubMcp", json!({"sidecar": true}));
    });
    assert_issue(&issues, "createRepoOwners", "github.none");
    assert_issue(&issues, "githubMcp.sidecar", "github.none");
}

/// `caBundle`: the coder has no folder to carry the deployment's private CA in.
#[test]
fn a_private_ca_is_one_read_only_file_and_sets_no_variable() {
    let agent = must_resolve_with("coder", &externals(), |_, c| {
        set(
            c,
            "/spec/harness/adam/coder/caBundle",
            json!({"name": "private-ca", "key": "ca.pem"}),
        );
    });
    for w in &agent.runtime.workloads {
        let mount = w
            .container
            .mounts
            .iter()
            .find(|m| m.path == "/etc/adam/ca")
            .unwrap();
        assert!(mount.read_only);
        assert!(!w.container.env.iter().any(|e| e.name == "MCP_CA_FILE"));
        assert!(w.volumes.iter().any(|v| v.name == mount.volume
            && matches!(&v.source, VolumeSource::ExternalFile { name, key, .. } if name == "private-ca" && key == "ca.pem")));
    }
    let issues = issues_with("coder", &externals(), |_, c| {
        set(
            c,
            "/spec/harness/adam/coder/caBundle",
            json!({"name": "private-ca", "key": "../ca.pem"}),
        );
    });
    assert_issue(&issues, "coder.caBundle.key", "name of the file");
}

#[test]
fn no_account_beside_an_app_is_refused() {
    let issues = issues_with("coder", &externals(), |_, c| {
        set(c, &format!("{GITHUB}/none"), json!({}));
    });
    assert_issue(
        &issues,
        "github",
        "exactly one of app, token, identity and none",
    );
}
