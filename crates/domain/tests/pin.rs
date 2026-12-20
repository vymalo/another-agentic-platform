//! A release channel that pins a revision (AD-088): `revisionRef` is rebuilt from the snapshot alone.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::BTreeMap;

use aap_api::{AgentConfig, AgentRevisionSpec, AgentService};
use aap_domain::{Externals, ReleaseIssue, ReleasePlan, resolve_release_pinned};
use aap_ports::OwnerHandle;
use common::{example, set, typed};
use serde_json::{Value, json};

fn owner() -> OwnerHandle {
    OwnerHandle::new("owner-token")
}

fn externals() -> Externals {
    Externals::default().with_default_image("registry.example/agent:1")
}

/// The `chat` example as a service with the given channels, and its config.
fn service_with(channels: &Value) -> (AgentService, AgentConfig) {
    let (mut service, config) = example("chat");
    set(
        &mut service,
        "/spec/release",
        json!({ "defaultChannel": "production", "channels": channels }),
    );
    typed(&service, &config)
}

fn config_name(config: &AgentConfig) -> String {
    config.metadata.name.clone().unwrap()
}

/// The snapshot of the first revision of a service whose one channel names `config`.
fn first_snapshot() -> (AgentConfig, AgentRevisionSpec, ReleasePlan) {
    let (probe, config) = service_with(&json!({}));
    drop(probe);
    let (service, config) =
        service_with(&json!({ "production": { "configRef": { "name": config_name(&config) } } }));
    let configs = BTreeMap::from([(config_name(&config), config.clone())]);
    let plan = resolve_release_pinned(
        &service,
        &configs,
        &BTreeMap::new(),
        &externals(),
        &owner(),
        &[],
    )
    .unwrap()
    .unwrap();
    let spec = plan.live[0].snapshot.as_deref().unwrap().clone();
    (config, spec, plan)
}

#[test]
fn a_pinned_revision_is_rebuilt_from_its_record_with_no_config_to_hand() {
    let (_, spec, first) = first_snapshot();
    let (service, _) =
        service_with(&json!({ "production": { "revisionRef": { "name": "chat-r1" } } }));
    let snapshots = BTreeMap::from([("chat-r1".to_owned(), spec)]);
    let plan = resolve_release_pinned(
        &service,
        &BTreeMap::new(),
        &snapshots,
        &externals(),
        &owner(),
        &[],
    )
    .unwrap()
    .unwrap();
    assert_eq!(plan.live.len(), 1);
    let (was, now) = (&first.live[0], &plan.live[0]);
    assert_eq!(now.name, "chat-r1");
    assert_eq!(now.digest, was.digest, "the same revision, the same digest");
    assert_eq!(now.workload.digest, was.workload.digest);
    assert_eq!(now.channels, ["production"]);
}

#[test]
fn a_rollback_runs_the_old_record_while_the_config_has_moved_on() {
    let (config, spec, first) = first_snapshot();
    // The config changed since, and the new revision runs it; production goes back to the record.
    let mut edited = serde_json::to_value(&config).unwrap();
    set(
        &mut edited,
        "/spec/harness/adam/agent/folder/files/extra.md",
        json!("more"),
    );
    let edited: AgentConfig = serde_json::from_value(edited).unwrap();
    let (service, _) = service_with(&json!({
        "production": { "revisionRef": { "name": "chat-r1" } },
        "staging": { "configRef": { "name": config_name(&edited) } },
    }));
    let configs = BTreeMap::from([(config_name(&edited), edited)]);
    let snapshots = BTreeMap::from([("chat-r1".to_owned(), spec)]);
    let plan = resolve_release_pinned(&service, &configs, &snapshots, &externals(), &owner(), &[])
        .unwrap()
        .unwrap();
    assert_eq!(plan.live.len(), 2);
    let production = plan.revision_of("production").unwrap();
    let staging = plan.revision_of("staging").unwrap();
    assert_eq!(production.digest, first.live[0].digest);
    assert_ne!(staging.digest, production.digest);
}

#[test]
fn a_pin_that_cannot_be_read_is_said_for_its_channel() {
    let (_, spec, _) = first_snapshot();
    let (service, _) = service_with(&json!({
        "production": { "revisionRef": { "name": "chat-r1" } },
        "a": { "revisionRef": { "name": "chat-r9" } },
        "b": { "revisionRef": { "name": "other-r1" } },
        "c": {},
    }));
    let snapshots = BTreeMap::from([("chat-r1".to_owned(), spec.clone())]);
    let issues = resolve_release_pinned(
        &service,
        &BTreeMap::new(),
        &snapshots,
        &externals(),
        &owner(),
        &[],
    )
    .unwrap_err();
    assert!(issues.contains(&ReleaseIssue::RevisionMissing {
        channel: "a".into(),
        revision: "chat-r9".into()
    }));
    assert!(issues.contains(&ReleaseIssue::RevisionOfAnother {
        channel: "b".into(),
        revision: "other-r1".into()
    }));
    assert!(issues.contains(&ReleaseIssue::TargetNotOne {
        channel: "c".into()
    }));
    assert_eq!(issues.len(), 3, "{issues:?}");

    // A record of another service, under a name that looks right, is refused too.
    let mut other = spec;
    other.service_ref.name = "elsewhere".to_owned();
    let (service, _) =
        service_with(&json!({ "production": { "revisionRef": { "name": "chat-r1" } } }));
    let snapshots = BTreeMap::from([("chat-r1".to_owned(), other)]);
    let issues = resolve_release_pinned(
        &service,
        &BTreeMap::new(),
        &snapshots,
        &externals(),
        &owner(),
        &[],
    )
    .unwrap_err();
    assert!(
        matches!(issues[0], ReleaseIssue::RevisionOfAnother { .. }),
        "{issues:?}"
    );
}
