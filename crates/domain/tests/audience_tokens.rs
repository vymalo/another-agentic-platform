//! `spec.environment.audienceTokens`: the projected service-account token of the agent's own account, for an audience of the deployment's
//! PKI (AD-063), which an agent presents to the issuer that gives it a leaf (adam-rs ADR 0109).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use aap_ports::VolumeSource;
use common::{assert_issue, issues, must_resolve, set};
use serde_json::json;

fn token() -> serde_json::Value {
    json!([{"name": "issuer", "audience": "another-idp", "expirationSeconds": 600, "mountPath": "/var/run/secrets/another/issuer"}])
}

#[test]
fn a_token_is_a_projected_volume_of_the_agent_container_and_the_pod_runs_as_the_configs_account() {
    let r = must_resolve("chat", |_, config| {
        set(config, "/spec/environment/audienceTokens", token());
    });
    let w = &r.runtime.workloads[0];
    assert_eq!(w.service_account.as_deref(), Some("chat"));
    let volume = w
        .volumes
        .iter()
        .find(|v| v.name == "issuer")
        .expect("the volume");
    let VolumeSource::AudienceToken(t) = &volume.source else {
        panic!("not an audience token: {:?}", volume.source);
    };
    assert_eq!(
        (t.audience.as_str(), t.expiration_secs),
        ("another-idp", 600)
    );
    let mount = w
        .container
        .mounts
        .iter()
        .find(|m| m.volume == "issuer")
        .expect("the agent container mounts it");
    assert_eq!(mount.path, "/var/run/secrets/another/issuer");
    assert!(mount.read_only);
    assert!(
        w.sidecars
            .iter()
            .all(|c| c.mounts.iter().all(|m| m.volume != "issuer"))
    );
}

#[test]
fn with_no_token_the_pod_runs_as_no_account() {
    let r = must_resolve("chat", |_, _| {});
    assert_eq!(r.runtime.workloads[0].service_account, None);
}

#[test]
fn a_bad_token_is_refused_with_the_field() {
    let bad = |change: serde_json::Value| {
        issues("chat", move |_, config| {
            let mut t = token();
            for (k, v) in change.as_object().unwrap() {
                t[0][k] = v.clone();
            }
            set(config, "/spec/environment/audienceTokens", t);
        })
    };
    assert_issue(
        &bad(json!({"expirationSeconds": 60})),
        "expirationSeconds",
        "600 to 86400",
    );
    assert_issue(
        &bad(json!({"expirationSeconds": 90000})),
        "expirationSeconds",
        "600 to 86400",
    );
    assert_issue(&bad(json!({"audience": " x"})), "audience", "white space");
    assert_issue(
        &bad(json!({"mountPath": "relative"})),
        "mountPath",
        "absolute path",
    );
    assert_issue(
        &bad(json!({"mountPath": "/etc/adam/agent/x"})),
        "mountPath",
        "overlaps",
    );
    assert_issue(
        &bad(json!({"name": "Bad_Name"})),
        "audienceTokens",
        "DNS label",
    );
}
