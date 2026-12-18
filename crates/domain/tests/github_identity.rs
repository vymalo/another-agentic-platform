//! A coder that asks for a GitHub identity (`github.identity`) instead of naming an App (ADR 0131, decision 8): the
//! operator finds the person's App and the config resolves as if it had named it.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use aap_api::{GithubApp, SecretKeyRef};
use aap_domain::Externals;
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
    assert_issue(&issues, "github", "exactly one of app, token and identity");
}

#[test]
fn the_example_still_resolves_with_its_own_app() {
    must_resolve("coder", |_, _| {});
}
