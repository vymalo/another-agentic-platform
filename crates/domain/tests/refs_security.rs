//! `spec.securityRef`, read (AD-023, AD-089, owner decision 2026-12-19): an agent that names a `SecurityProfile` gets
//! exactly what an agent with the same four numbers written inline gets, the digest included. The rest is what is
//! refused: a profile that loosens an invariant, a missing one, and an image with no digest when the profile asks for one.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use aap_api::SecurityProfile;
use aap_domain::Externals;
use aap_domain::RunPodSettings;
use common::{
    assert_issue, chart_run_pod_settings, example, helm_merge, issues_with, must_resolve_with,
    remove, set,
};
use serde_json::{Value, json};

const NS: &str = "another-agentic-system";
const DEFAULT_IMAGE: &str = "ghcr.io/vymalo/another-adam-rs/coder:sha-9a1fd4e@sha256:c3c178b7d73599f40d53f798616e510346abd3300a622b09b2bc233109f12b44";

fn object(name: &str, namespace: &str, spec: &Value) -> SecurityProfile {
    serde_json::from_value(json!({
        "apiVersion": "agents.vymalo.com/v1alpha1", "kind": "SecurityProfile",
        "metadata": {"name": name, "namespace": namespace}, "spec": spec,
    }))
    .unwrap()
}

/// The profile spec that holds the numbers of the example's inline `security`.
fn spec_like(config: &Value, extra: Value) -> Value {
    let mut spec = config["spec"]["security"].clone();
    spec["title"] = json!("Shared");
    for (k, v) in extra.as_object().unwrap() {
        spec[k] = v.clone();
    }
    spec
}

fn use_profile(config: &mut Value, name: &str) {
    set(config, "/spec/security", json!({}));
    set(config, "/spec/securityRef", json!({ "name": name }));
}

fn operator() -> Externals {
    Externals::default().with_default_image(DEFAULT_IMAGE)
}

#[test]
fn a_security_reference_gives_what_the_inline_numbers_give() {
    for name in ["coder", "chat"] {
        let (_, config) = example(name);
        let mut config = config;
        // `chat` sets none: give it the numbers, so both forms have something to carry.
        if config["spec"]["security"].is_null() {
            set(
                &mut config,
                "/spec/security",
                json!({"runAsUser": 20001, "runAsGroup": 20002, "fsGroup": 20003, "fsGroupChangePolicy": "OnRootMismatch"}),
            );
        }
        let numbers = config["spec"]["security"].clone();
        let inline = must_resolve_with(name, &operator(), |_, c| {
            set(c, "/spec/security", numbers.clone())
        });
        let externals =
            operator().with_security_profile(object("shared", NS, &spec_like(&config, json!({}))));
        let by_reference = must_resolve_with(name, &externals, |_, c| use_profile(c, "shared"));
        assert_eq!(
            by_reference, inline,
            "{name}: the whole resolved agent is the inline one's"
        );
        assert_eq!(by_reference.digest, inline.digest, "{name}");
        let omitted = must_resolve_with(name, &externals, |_, c| {
            remove(c, "/spec/security");
            set(c, "/spec/securityRef", json!({ "name": "shared" }));
        });
        assert_eq!(omitted, inline, "{name}: with no security key");
    }
}

#[test]
fn a_profile_that_asks_for_a_digest_changes_nothing_a_pod_reads_when_the_images_are_pinned() {
    let (_, config) = example("coder");
    let plain =
        operator().with_security_profile(object("shared", NS, &spec_like(&config, json!({}))));
    let strict = operator().with_security_profile(object(
        "shared",
        NS,
        &spec_like(&config, json!({"images": {"requireDigest": true}})),
    ));
    let pinned = |c: &mut Value| set(c, "/spec/environment/image", json!({"ref": DEFAULT_IMAGE}));
    let a = must_resolve_with("coder", &plain, |_, c| {
        use_profile(c, "shared");
        pinned(c);
    });
    let b = must_resolve_with("coder", &strict, |_, c| {
        use_profile(c, "shared");
        pinned(c);
    });
    assert_eq!(a, b, "requireDigest is a rule, not a setting of the pod");
}

#[test]
fn require_digest_refuses_an_agent_image_with_no_digest_and_names_the_profile() {
    let (_, config) = example("coder");
    let strict = operator().with_security_profile(object(
        "shared",
        NS,
        &spec_like(&config, json!({"images": {"requireDigest": true}})),
    ));
    let issues = issues_with("coder", &strict, |_, c| {
        use_profile(c, "shared");
        set(
            c,
            "/spec/environment/image",
            json!({"ref": "registry.example/agent:1.2.3"}),
        );
    });
    assert_issue(
        &issues,
        "spec.environment.image.ref",
        "SecurityProfile \"shared\" requires an image digest",
    );
    // The operator's default image is pinned: a config with no image of its own passes.
    must_resolve_with("coder", &strict, |_, c| {
        use_profile(c, "shared");
        remove(c, "/spec/environment/image");
    });
    // The same unpinned image is fine with a profile that does not ask, and inline.
    let plain =
        operator().with_security_profile(object("shared", NS, &spec_like(&config, json!({}))));
    must_resolve_with("coder", &plain, |_, c| {
        use_profile(c, "shared");
        set(
            c,
            "/spec/environment/image",
            json!({"ref": "registry.example/agent:1.2.3"}),
        );
    });
}

#[test]
fn a_missing_profile_another_namespace_both_forms_a_loosened_profile_and_a_missing_kind_are_issues()
{
    let (_, config) = example("coder");
    let ok = spec_like(&config, json!({}));

    let issues = issues_with("coder", &operator(), |_, c| use_profile(c, "Not A Name"));
    assert_issue(
        &issues,
        "spec.securityRef.name",
        "is not the name of an object",
    );

    let issues = issues_with("coder", &operator(), |_, c| use_profile(c, "absent"));
    assert_issue(
        &issues,
        "spec.securityRef",
        "SecurityProfile \"absent\" was not found",
    );

    let elsewhere = operator().with_security_profile(object("shared", "other", &ok));
    let issues = issues_with("coder", &elsewhere, |_, c| use_profile(c, "shared"));
    assert_issue(&issues, "spec.securityRef", "is in namespace \"other\"");

    let here = operator().with_security_profile(object("shared", NS, &ok));
    let issues = issues_with("coder", &here, |_, c| {
        set(c, "/spec/securityRef", json!({ "name": "shared" }));
    });
    assert_issue(&issues, "spec.securityRef", "exclusive");

    let loosened = operator().with_security_profile(object(
        "shared",
        NS,
        &spec_like(&config, json!({"privileged": true})),
    ));
    let issues = issues_with("coder", &loosened, |_, c| use_profile(c, "shared"));
    assert_issue(&issues, "spec.securityRef", "privileged");

    let issues = issues_with(
        "coder",
        &operator().with_kind_not_installed("SecurityProfile"),
        |_, c| use_profile(c, "shared"),
    );
    assert_issue(&issues, "spec.securityRef", "install the CRDs chart");
}

#[test]
fn the_digest_follows_the_numbers_of_the_profile() {
    let (_, config) = example("coder");
    let digest_of = |extra: Value| {
        must_resolve_with(
            "coder",
            &operator().with_security_profile(object("shared", NS, &spec_like(&config, extra))),
            |_, c| use_profile(c, "shared"),
        )
        .digest
    };
    let base = digest_of(json!({}));
    assert_ne!(
        base,
        digest_of(json!({"runAsUser": 31337})),
        "an edit of the numbers rolls the agent"
    );
    assert_eq!(
        base,
        digest_of(json!({"title": "A new title"})),
        "the title reaches no pod"
    );
}

#[test]
fn require_digest_covers_the_run_pods_workspace_image_and_the_sidecars_that_run_the_agents() {
    let (_, config) = example("coder");
    let strict = |settings: RunPodSettings| {
        operator()
            .with_run_pods(settings)
            .with_security_profile(object(
                "shared",
                NS,
                &spec_like(&config, json!({"images": {"requireDigest": true}})),
            ))
    };
    let settings_with = |image: Value| {
        let mut v = chart_run_pod_settings();
        helm_merge(&mut v, &json!({ "image": image }));
        serde_json::from_value::<RunPodSettings>(v).unwrap()
    };
    let pods = |c: &mut Value| {
        use_profile(c, "shared");
        set(c, "/spec/environment/image", json!({"ref": DEFAULT_IMAGE}));
        set(
            c,
            "/spec/harness/adam/coder/runPods",
            json!({"sizeClass": "standard"}),
        );
    };
    let unpinned = strict(settings_with(json!({"digest": ""})));
    let issues = issues_with("coder", &unpinned, |_, c| pods(c));
    assert_issue(&issues, "operator runPods.image", "the run pod image");
    assert!(
        issues.iter().all(|i| !i.message.contains("the agent")),
        "the agent image is pinned: {issues:?}"
    );
    let pinned = strict(settings_with(json!({
        "digest": "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
    })));
    must_resolve_with("coder", &pinned, |_, c| pods(c));
    // The git sandbox runs the agent's image: one issue for the image, with both roles.
    let issues = issues_with("coder", &pinned, |_, c| {
        pods(c);
        set(
            c,
            "/spec/environment/image",
            json!({"ref": "registry.example/agent:1.2.3"}),
        );
    });
    assert_issue(
        &issues,
        "spec.environment.image.ref",
        "the agent and git sandbox sidecar and GitHub MCP sidecar image",
    );
}
