//! `spec.environmentRef`, read (AD-023, AD-029, owner decision 2026-12-19 AD-088): an agent that names an
//! `AgentEnvironment` gets exactly what an agent with the same environment written inline gets, the digest
//! included. The rest is what is checked of the object, and what moves the digest.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use aap_api::AgentEnvironment;
use aap_domain::Externals;
use common::{assert_issue, example, issues_with, must_resolve_with, remove, set};
use serde_json::{Value, json};

const NS: &str = "another-agentic-system";
const DEFAULT_IMAGE: &str = "ghcr.io/vymalo/another-adam-rs/coder:sha-9a1fd4e@sha256:c3c178b7d73599f40d53f798616e510346abd3300a622b09b2bc233109f12b44";

fn object(name: &str, namespace: &str, spec: &Value) -> AgentEnvironment {
    serde_json::from_value(json!({
        "apiVersion": "agents.vymalo.com/v1alpha1", "kind": "AgentEnvironment",
        "metadata": {"name": name, "namespace": namespace}, "spec": spec,
    }))
    .unwrap()
}

/// The environment that holds what the example's inline `environment` holds.
fn environment_like(config: &Value) -> AgentEnvironment {
    object("shared", NS, &config["spec"]["environment"])
}

fn use_environment(config: &mut Value, name: &str) {
    set(config, "/spec/environment", json!({}));
    set(config, "/spec/environmentRef", json!({ "name": name }));
}

fn operator() -> Externals {
    Externals::default().with_default_image(DEFAULT_IMAGE)
}

#[test]
fn an_environment_reference_gives_what_the_inline_environment_gives() {
    // Images, resources, a work volume, a cache and audience tokens are in these.
    for name in ["chat", "coder", "a2a"] {
        let (_, config) = example(name);
        let inline = must_resolve_with(name, &operator(), |_, _| {});
        let externals = operator().with_environment(environment_like(&config));
        let by_reference = must_resolve_with(name, &externals, |_, c| use_environment(c, "shared"));
        assert_eq!(
            by_reference, inline,
            "{name}: the whole resolved agent is the inline one's"
        );
        assert_eq!(by_reference.digest, inline.digest, "{name}");
        // The dashboard writes `environment: {}`, another client leaves it out: the same.
        let omitted = must_resolve_with(name, &externals, |_, c| {
            remove(c, "/spec/environment");
            set(c, "/spec/environmentRef", json!({ "name": "shared" }));
        });
        assert_eq!(omitted, inline, "{name}: with no environment key");
    }
}

#[test]
fn an_environment_with_no_image_takes_the_operators_default_as_the_inline_form_does() {
    let (_, config) = example("coder");
    let mut spec = config["spec"]["environment"].clone();
    remove(&mut spec, "/image");
    let externals = operator().with_environment(object("shared", NS, &spec));
    let by_reference = must_resolve_with("coder", &externals, |_, c| use_environment(c, "shared"));
    let inline = must_resolve_with("coder", &operator(), |_, c| {
        remove(c, "/spec/environment/image");
    });
    assert_eq!(by_reference, inline);
}

#[test]
fn the_digest_follows_the_content_of_the_environment() {
    let (_, config) = example("coder");
    let digest_of = |spec: &Value| {
        must_resolve_with(
            "coder",
            &operator().with_environment(object("shared", NS, spec)),
            |_, c| use_environment(c, "shared"),
        )
        .digest
    };
    let base = digest_of(&config["spec"]["environment"]);
    let mut other = config["spec"]["environment"].clone();
    set(&mut other, "/terminationGracePeriodSeconds", json!(77));
    assert_ne!(
        base,
        digest_of(&other),
        "an edit of the object rolls the agent"
    );
}

#[test]
fn a_missing_object_another_namespace_both_forms_and_a_missing_kind_are_issues_that_name_the_object()
 {
    let (_, config) = example("coder");
    let spec = &config["spec"]["environment"];

    let issues = issues_with("coder", &operator(), |_, c| use_environment(c, "absent"));
    assert_issue(
        &issues,
        "spec.environmentRef",
        "AgentEnvironment \"absent\" was not found",
    );

    let elsewhere = operator().with_environment(object("shared", "other", spec));
    let issues = issues_with("coder", &elsewhere, |_, c| use_environment(c, "shared"));
    assert_issue(&issues, "spec.environmentRef", "is in namespace \"other\"");

    let here = operator().with_environment(object("shared", NS, spec));
    let issues = issues_with("coder", &here, |_, c| {
        set(c, "/spec/environmentRef", json!({ "name": "shared" }));
    });
    assert_issue(&issues, "spec.environmentRef", "exclusive");

    let issues = issues_with(
        "coder",
        &operator().with_kind_not_installed("AgentEnvironment"),
        |_, c| use_environment(c, "shared"),
    );
    assert_issue(&issues, "spec.environmentRef", "install the CRDs chart");
    // Only the reference is at fault: no second issue about an image the object would have given.
    assert!(
        issues
            .iter()
            .all(|i| !i.field.ends_with("environment.image")),
        "{issues:?}"
    );
}

#[test]
fn an_issue_about_the_referenced_fields_names_the_shared_object() {
    let (_, config) = example("coder");
    let mut spec = config["spec"]["environment"].clone();
    set(&mut spec, "/volumes/0/mountPath", json!("/tmp/../work"));
    let externals = operator().with_environment(object("shared", NS, &spec));
    let issues = issues_with("coder", &externals, |_, c| use_environment(c, "shared"));
    assert!(
        issues
            .iter()
            .any(|i| i.field.starts_with("AgentEnvironment shared spec.volumes[")),
        "{issues:?}"
    );
    assert!(
        issues
            .iter()
            .all(|i| !i.field.starts_with("AgentConfig spec.environment.")),
        "{issues:?}"
    );
}

fn token() -> Value {
    json!([{"name": "issuer", "audience": "pki.example", "expirationSeconds": 3600, "mountPath": "/var/run/pki"}])
}

#[test]
fn an_a2a_image_takes_a_plain_shared_environment_and_refuses_one_with_audience_tokens() {
    let plain = json!({ "resources": { "requests": { "cpu": "100m" } } });
    let externals = operator().with_environment(object("shared", NS, &plain));
    must_resolve_with("a2a", &externals, |_, c| use_environment(c, "shared"));

    let mut with_tokens = plain;
    set(&mut with_tokens, "/audienceTokens", token());
    let externals = operator().with_environment(object("shared", NS, &with_tokens));
    let issues = issues_with("a2a", &externals, |_, c| use_environment(c, "shared"));
    assert_issue(
        &issues,
        "AgentEnvironment shared spec.audienceTokens",
        "no audience token",
    );
}

#[test]
fn an_adam_agent_keeps_the_audience_tokens_of_its_environment() {
    must_resolve_with("chat", &operator(), |_, c| {
        set(c, "/spec/environment/audienceTokens", token());
    });
    let (_, config) = example("chat");
    let mut spec = config["spec"]["environment"].clone();
    set(&mut spec, "/audienceTokens", token());
    let externals = operator().with_environment(object("shared", NS, &spec));
    must_resolve_with("chat", &externals, |_, c| use_environment(c, "shared"));
}
