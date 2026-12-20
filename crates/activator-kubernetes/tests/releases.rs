//! The release source against a fake API server: what it makes of `spec.release`, `status.channels` and `status.revisions`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use aap_activator_kubernetes::{KubernetesReleases, release_map};
use aap_ports::{ReleaseError, ReleaseSource, RuntimeId};
use serde_json::{Value, json};
use support::{Fake, agent};

fn id() -> RuntimeId {
    RuntimeId::new("team-a", "coder")
}

/// A released service the controller has resolved: `production` on r1, `staging` on r2, and r0 retired.
fn released() -> Value {
    let mut o = agent("team-a", "coder");
    o["spec"]["release"] = json!({
        "defaultChannel": "production",
        "channels": {
            "production": {"configRef": {"name": "a"}},
            "staging": {"configRef": {"name": "b"}},
        },
    });
    o["status"] = json!({
        "channels": {"production": "coder-r1", "staging": "coder-r2"},
        "revisions": [
            {"name": "coder-r2", "digest": "sha256:b", "phase": "Current"},
            {"name": "coder-r1", "digest": "sha256:a", "phase": "Current"},
            {"name": "coder-r0", "digest": "sha256:0", "phase": "Retired"},
        ],
    });
    o
}

fn service(v: &Value) -> aap_api::AgentService {
    serde_json::from_value(v.clone()).unwrap()
}

#[tokio::test]
async fn a_released_service_gives_the_map_its_status_describes() {
    let fake = Fake::new();
    fake.put(released());
    let source = KubernetesReleases::new(fake.client());
    let map = source.releases(&id()).await.unwrap().expect("a map");
    assert_eq!(map.select(None).unwrap().revision, "coder-r1");
    assert_eq!(map.select(Some("staging")).unwrap().revision, "coder-r2");
    assert_eq!(map.select(Some("coder-r1")).unwrap().revision, "coder-r1");
    assert!(
        map.select(Some("coder-r0")).is_err(),
        "a retired revision is not named"
    );
    assert!(map.select(Some("canary")).is_err());
}

#[tokio::test]
async fn a_channel_that_pins_a_revision_needs_no_config_to_be_read() {
    // AD-088: `revisionRef` names an `AgentRevision`. The map comes from the status alone, and no AgentConfig is read.
    let mut o = released();
    o["spec"]["release"]["channels"] = json!({
        "production": {"revisionRef": {"name": "coder-r1"}},
        "staging": {"configRef": {"name": "b"}},
    });
    let fake = Fake::new();
    fake.put(o.clone());
    let source = KubernetesReleases::new(fake.client());
    let map = source.releases(&id()).await.unwrap().expect("a map");
    assert_eq!(map.select(None).unwrap().revision, "coder-r1");
    assert_eq!(map.select(Some("staging")).unwrap().revision, "coder-r2");
    assert!(release_map(&service(&o)).unwrap().is_some());
}

#[tokio::test]
async fn a_service_without_spec_release_has_no_channels() {
    let fake = Fake::new();
    fake.put(agent("team-a", "coder"));
    let source = KubernetesReleases::new(fake.client());
    assert!(source.releases(&id()).await.unwrap().is_none());
}

#[tokio::test]
async fn a_service_the_api_does_not_know_has_no_channels() {
    let source = KubernetesReleases::new(Fake::new().client());
    assert!(source.releases(&id()).await.unwrap().is_none());
}

#[tokio::test]
async fn an_unresolved_release_is_unavailable_and_never_the_default() {
    let mut o = released();
    o["status"].as_object_mut().unwrap().remove("channels");
    assert!(matches!(
        release_map(&service(&o)),
        Err(ReleaseError::Unavailable(_))
    ));
    o["status"] = Value::Null;
    assert!(matches!(
        release_map(&service(&o)),
        Err(ReleaseError::Unavailable(_))
    ));
}

#[tokio::test]
async fn a_status_that_does_not_fit_the_spec_is_unavailable() {
    // The default channel is not in status.channels (the spec moved, the controller has not caught up).
    let mut o = released();
    o["spec"]["release"]["defaultChannel"] = json!("canary");
    assert!(release_map(&service(&o)).is_err());
    // A channel's target is not a live revision.
    let mut o = released();
    o["status"]["channels"]["staging"] = json!("coder-r9");
    assert!(release_map(&service(&o)).is_err());
}

#[tokio::test]
async fn an_api_server_that_fails_is_unavailable() {
    let fake = Fake::new();
    fake.put(released());
    fake.fail_get("team-a", "coder", 500);
    let source = KubernetesReleases::new(fake.client());
    assert!(matches!(
        source.releases(&id()).await,
        Err(ReleaseError::Unavailable(_))
    ));
}
