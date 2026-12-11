//! The release channels (AD-059, §10a, R2 and R3): what `resolve_release` makes of `examples/release.yaml`, the
//! numbers of revisions, and the workload each revision gets.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::{BTreeMap, BTreeSet};

use aap_api::{AgentConfig, AgentService, Epochs, RevisionPhase, RevisionStatus};
use aap_domain::{Externals, ReleaseIssue, ReleasePlan, resolve_release};
use aap_ports::OwnerHandle;
use common::{documents, repo_root, set};
use serde_json::Value;

/// The service and the configs of the release example, as JSON.
fn release_example() -> (Value, BTreeMap<String, Value>) {
    let mut service = None;
    let mut configs = BTreeMap::new();
    for d in documents(&repo_root().join("examples/release.yaml")) {
        match d["kind"].as_str() {
            Some("AgentService") => service = Some(d),
            Some("AgentConfig") => {
                configs.insert(d["metadata"]["name"].as_str().unwrap().to_owned(), d);
            }
            other => panic!("unexpected kind {other:?}"),
        }
    }
    (service.unwrap(), configs)
}

fn plan(
    service: &Value,
    configs: &BTreeMap<String, Value>,
    previous: &[RevisionStatus],
) -> Result<Option<ReleasePlan>, Vec<ReleaseIssue>> {
    let service: AgentService = serde_json::from_value(service.clone()).unwrap();
    let configs = configs
        .iter()
        .map(|(k, v)| {
            (
                k.clone(),
                serde_json::from_value::<AgentConfig>(v.clone()).unwrap(),
            )
        })
        .collect();
    resolve_release(
        &service,
        &configs,
        &Externals::default(),
        &OwnerHandle::new("owner-token"),
        previous,
    )
}

fn was(name: &str, digest: &str) -> RevisionStatus {
    RevisionStatus {
        name: name.to_owned(),
        digest: digest.to_owned(),
        epochs: Some(Epochs { min: 1, max: 1 }),
        phase: RevisionPhase::Draining,
        ready_replicas: 0,
        open_runs: BTreeMap::new(),
    }
}

#[test]
fn two_channels_on_two_configs_are_two_revisions_numbered_from_one() {
    let (service, configs) = release_example();
    let p = plan(&service, &configs, &[]).unwrap().unwrap();
    assert_eq!(p.default_channel, "production");
    assert_eq!(p.live.len(), 2);
    assert!(
        p.live
            .iter()
            .enumerate()
            .all(|(i, r)| r.number as usize == i + 1)
    );
    let production = p.revision_of("production").unwrap();
    let staging = p.revision_of("staging").unwrap();
    assert_ne!(production.digest, staging.digest);
    assert_eq!(p.default_revision().unwrap().name, production.name);
    assert!(production.name.starts_with("chat-r"));
    assert!(p.revision_of("nothing").is_none());
}

#[test]
fn the_plan_is_the_same_every_time() {
    let (service, configs) = release_example();
    assert_eq!(plan(&service, &configs, &[]), plan(&service, &configs, &[]));
}

#[test]
fn a_digest_keeps_its_number_and_a_new_one_takes_the_next_after_the_highest() {
    let (service, configs) = release_example();
    let first = plan(&service, &configs, &[]).unwrap().unwrap();
    let production = first.revision_of("production").unwrap().digest.clone();
    // Production ran as r7 before, and r9 was used by a digest no channel names now.
    let previous = [was("chat-r7", &production), was("chat-r9", "sha256:gone")];
    let p = plan(&service, &configs, &previous).unwrap().unwrap();
    assert_eq!(p.revision_of("production").unwrap().name, "chat-r7");
    assert_eq!(p.revision_of("staging").unwrap().name, "chat-r10");
}

#[test]
fn a_rollback_gets_its_old_number_back() {
    let (service, configs) = release_example();
    let first = plan(&service, &configs, &[]).unwrap().unwrap();
    let staging = first.revision_of("staging").unwrap().digest.clone();
    let production = first.revision_of("production").unwrap().digest.clone();
    // Both channels now point at the older config: one revision, the number it had.
    let mut moved = service.clone();
    set(
        &mut moved,
        "/spec/release/channels/staging/configRef/name",
        "chat-r47".into(),
    );
    let previous = [was("chat-r1", &production), was("chat-r2", &staging)];
    let p = plan(&moved, &configs, &previous).unwrap().unwrap();
    assert_eq!(p.live.len(), 1);
    assert_eq!(p.live[0].name, "chat-r1");
    assert_eq!(p.live[0].channels, ["production", "staging"]);
}

#[test]
fn a_service_without_channels_is_not_planned() {
    let (mut service, configs) = release_example();
    service.as_object_mut().unwrap()["spec"]
        .as_object_mut()
        .unwrap()
        .remove("release");
    assert_eq!(plan(&service, &configs, &[]), Ok(None));
}

#[test]
fn a_channel_that_does_not_resolve_blocks_the_release_and_names_itself() {
    let (service, mut configs) = release_example();
    configs.remove("chat-r51");
    let issues = plan(&service, &configs, &[]).unwrap_err();
    assert_eq!(
        issues,
        [ReleaseIssue::ConfigMissing {
            channel: "staging".into(),
            config: "chat-r51".into()
        }]
    );
    assert!(issues[0].to_string().contains("channels[staging]"));

    let (service, mut configs) = release_example();
    set(
        configs.get_mut("chat-r51").unwrap(),
        "/spec/model/model",
        "".into(),
    );
    let issues = plan(&service, &configs, &[]).unwrap_err();
    assert!(
        matches!(&issues[..], [ReleaseIssue::Unresolvable { channel, .. }] if channel == "staging")
    );
}

#[test]
fn a_default_channel_that_is_no_channel_is_refused() {
    let (mut service, configs) = release_example();
    set(
        &mut service,
        "/spec/release/defaultChannel",
        "canary".into(),
    );
    let issues = plan(&service, &configs, &[]).unwrap_err();
    assert_eq!(
        issues,
        [ReleaseIssue::DefaultChannelMissing {
            channel: "canary".into()
        }]
    );
}

#[test]
fn a_previous_name_that_is_not_ours_blocks_instead_of_reusing_a_number() {
    let (service, configs) = release_example();
    let issues = plan(&service, &configs, &[was("chat-latest", "sha256:x")]).unwrap_err();
    assert_eq!(
        issues,
        [ReleaseIssue::PreviousNameMalformed {
            name: "chat-latest".into()
        }]
    );
}

#[test]
fn the_numbers_run_out_instead_of_wrapping() {
    let (service, configs) = release_example();
    let previous = [was(&format!("chat-r{}", u32::MAX), "sha256:old")];
    assert_eq!(
        plan(&service, &configs, &previous),
        Err(vec![ReleaseIssue::NumbersExhausted])
    );
}

#[test]
fn fresh_numbers_follow_the_channel_names_not_the_digests() {
    let (mut service, configs) = release_example();
    let first = plan(&service, &configs, &[]).unwrap().unwrap();
    // Give `production` the config whose digest sorts last, so digest order and channel-name order disagree.
    if first.revision_of("production").unwrap().digest
        < first.revision_of("staging").unwrap().digest
    {
        set(
            &mut service,
            "/spec/release/channels/production/configRef/name",
            "chat-r51".into(),
        );
        set(
            &mut service,
            "/spec/release/channels/staging/configRef/name",
            "chat-r47".into(),
        );
    }
    let p = plan(&service, &configs, &[]).unwrap().unwrap();
    assert!(p.revision_of("production").unwrap().digest > p.revision_of("staging").unwrap().digest);
    assert_eq!(p.revision_of("production").unwrap().name, "chat-r1");
    assert_eq!(p.revision_of("staging").unwrap().name, "chat-r2");
}

#[test]
fn each_revision_gets_a_workload_of_its_own_on_the_one_store_of_the_service() {
    let (service, configs) = release_example();
    let p = plan(&service, &configs, &[]).unwrap().unwrap();
    assert_eq!(p.live.len(), 2);
    let mut names = BTreeSet::new();
    for r in &p.live {
        let w = &r.workload;
        // The objects are the revision's: the id, every workload and file set carry its name.
        assert_eq!(w.id.name(), r.name);
        assert!(
            w.runtime
                .workloads
                .iter()
                .all(|x| x.name.starts_with(&r.name))
        );
        assert!(
            w.runtime
                .file_sets
                .iter()
                .all(|x| x.name.starts_with(&r.name))
        );
        assert!(w.public_url.contains(&r.name), "{}", w.public_url);
        // The ledger is the service's, and the same for every revision.
        assert_eq!(w.store_id.name(), "chat");
        assert_eq!(w.store, r.agent.store);
        // The pods are stamped with the workload's digest, which is not the revision's.
        assert_eq!(w.runtime.digest, w.digest);
        assert_ne!(w.digest, r.digest);
        for x in &w.runtime.workloads {
            assert!(names.insert(x.name.clone()), "{} is named twice", x.name);
        }
    }
    // Resolved as a service of its own name, a revision's workload is `resolve`'s answer for that name.
    let again = plan(&service, &configs, &[]).unwrap().unwrap();
    assert_eq!(p, again);
}

/// The release example with the service named `name`.
fn named(name: &str) -> Result<Option<ReleasePlan>, Vec<ReleaseIssue>> {
    let (mut service, configs) = release_example();
    set(&mut service, "/metadata/name", name.into());
    plan(&service, &configs, &[])
}

#[test]
fn a_long_valid_name_is_refused_for_its_revisions_never_left_unresolvable() {
    // 52 characters is a valid name for a service without channels.
    let name = "a".repeat(52);
    let issues = named(&name).expect_err("no room for `-r<n>`");
    assert_eq!(issues, [ReleaseIssue::NameTooLong { name }]);
    assert!(
        issues[0].to_string().contains("at most 40"),
        "{}",
        issues[0]
    );
}

#[test]
fn the_longest_name_that_works_fits_the_highest_revision_number() {
    let name = "a".repeat(40);
    assert!(named(&name).unwrap().is_some());
    // Revision `<name>-r4294967295` is 52 characters, the longest a service name may be.
    let (mut service, configs) = release_example();
    set(&mut service, "/metadata/name", name.clone().into());
    let previous = [was(&format!("{name}-r{}", u32::MAX - 2), "sha256:old")];
    let p = plan(&service, &configs, &previous).unwrap().unwrap();
    assert!(
        p.live.iter().any(|r| r.name.len() == 52),
        "{:?}",
        p.live.iter().map(|r| &r.name).collect::<Vec<_>>()
    );
}

#[test]
fn one_character_over_the_longest_name_is_refused() {
    let name = "a".repeat(41);
    assert_eq!(
        named(&name).unwrap_err(),
        [ReleaseIssue::NameTooLong { name }]
    );
}
