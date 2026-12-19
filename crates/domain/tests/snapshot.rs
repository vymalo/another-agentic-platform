//! The snapshot of a revision (AD-088): what an `AgentRevision` records, and whether a recorded revision can be rebuilt.
//!
//! No behaviour golden is involved. The property is the one the design asks for: a snapshot resolved again, under the same
//! settings, gives the digest it recorded, for every example of the repository.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::BTreeMap;

use aap_api::{AgentConfig, AgentRevisionSpec, AgentService};
use aap_domain::{Externals, LiveRevision, Reproduced, reproduces, resolve_release};
use aap_ports::OwnerHandle;
use common::{example, set, shared_objects, typed};
use serde_json::json;

fn owner() -> OwnerHandle {
    OwnerHandle::new("owner-token")
}

/// An example as a released service with one channel, `stable`, on its own config.
fn released(name: &str, externals: &Externals) -> (AgentService, AgentConfig, LiveRevision) {
    let (mut service, config) = example(name);
    let config_name = config["metadata"]["name"].as_str().unwrap().to_owned();
    set(
        &mut service,
        "/spec/release",
        json!({ "defaultChannel": "stable", "channels": { "stable": { "configRef": { "name": config_name } } } }),
    );
    let (service, config) = typed(&service, &config);
    let configs = BTreeMap::from([(config_name, config.clone())]);
    let plan = resolve_release(&service, &configs, externals, &owner(), &[])
        .unwrap_or_else(|e| panic!("{name}: {e:?}"))
        .expect("a release");
    let live = plan.live[0].clone();
    (service, config, live)
}

fn snapshot(live: &LiveRevision) -> &AgentRevisionSpec {
    live.snapshot.as_deref().expect("a snapshot")
}

#[test]
fn a_snapshot_resolved_again_gives_the_digest_it_recorded_for_every_example() {
    for name in ["chat", "a2a", "coder", "coder-me"] {
        let externals = shared_objects(name).with_default_image("registry.example/agent:1");
        let (service, _, live) = released(name, &externals);
        let spec = snapshot(&live);
        assert_eq!(spec.resolved.digest, live.digest, "{name}");
        assert_eq!(
            reproduces(&service, spec, &externals, &owner()),
            Reproduced::Same,
            "{name}"
        );
    }
}

#[test]
fn a_snapshot_holds_the_references_read_and_needs_no_referent_to_be_rebuilt() {
    let mut externals = shared_objects("coder-me").with_default_image("registry.example/agent:1");
    for provider in externals.tool_providers.values_mut() {
        provider.spec.mcp.tools = vec!["search".to_owned()];
    }
    let (service, _, live) = released("coder-me", &externals);
    let spec = snapshot(&live);
    // What the objects gave beside the config is kept beside it: the provider's allow-list, and the model's profile file.
    assert_eq!(
        spec.resolved.provider_tools.get("websearch"),
        Some(&vec!["search".to_owned()])
    );
    assert!(
        spec.resolved
            .model_profiles
            .as_deref()
            .is_some_and(|p| p.contains("reasoning_effort")),
        "{:?}",
        spec.resolved.model_profiles
    );
    let model = &spec.config["model"];
    assert!(model.get("endpointRef").is_none(), "{model}");
    assert!(
        model["baseUrl"].is_object() || model["baseUrl"].is_string(),
        "{model}"
    );
    let tools = serde_json::to_string(&spec.config["tools"]).unwrap();
    assert!(!tools.contains("providerRef"), "{tools}");
    assert_eq!(
        spec.config["environment"]["image"]["ref"], "registry.example/agent:1",
        "the default image is written down, so a new default does not move the revision"
    );
    // Without the objects it was read from, and with another default image, the record resolves to the same digest.
    let later = Externals::default().with_default_image("registry.example/agent:2");
    assert_eq!(
        reproduces(&service, spec, &later, &owner()),
        Reproduced::Same
    );
}

#[test]
fn a_snapshot_names_the_service_the_number_the_source_and_the_digests() {
    let externals = Externals::default().with_default_image("registry.example/agent:1");
    let (_, config, live) = released("chat", &externals);
    let spec = snapshot(&live);
    assert_eq!(spec.service_ref.name, "chat");
    assert_eq!(spec.number, live.number);
    assert_eq!(live.name, format!("chat-r{}", spec.number));
    assert_eq!(
        spec.source.config_ref.name,
        config.metadata.name.clone().unwrap()
    );
    assert_eq!(spec.source.generation, config.metadata.generation);
    for digest in [
        &spec.resolved.environment_digest,
        &spec.resolved.tools_digest,
        &spec.resolved.security_digest,
    ] {
        assert!(
            digest.starts_with("sha256:") && digest.len() == 71,
            "{digest}"
        );
    }
    assert!(spec.resolved.image.is_some());
    // No Secret value is in it: a field names a Secret key, and the digests are of what was read.
    let text = serde_json::to_string(spec).unwrap();
    assert!(
        !text.contains("password") && !text.contains("BEGIN "),
        "{text}"
    );
}

#[test]
fn a_change_of_the_deployments_settings_is_a_fact_not_a_refusal() {
    let externals = Externals::default().with_default_image("registry.example/agent:1");
    let (service, _, live) = released("chat", &externals);
    let spec = snapshot(&live);
    let mut changed = externals.clone();
    changed.agent_runtime_class = Some("sandboxed".to_owned());
    match reproduces(&service, spec, &changed, &owner()) {
        Reproduced::Differs { now } => assert_ne!(now, spec.resolved.digest),
        other => panic!("expected a different digest, got {other:?}"),
    }
}

#[test]
fn a_record_that_is_not_an_agent_config_is_not_resolvable() {
    let externals = Externals::default().with_default_image("registry.example/agent:1");
    let (service, _, live) = released("chat", &externals);
    let mut spec = snapshot(&live).clone();
    spec.config = json!({ "harness": 7 });
    assert!(matches!(
        reproduces(&service, &spec, &externals, &owner()),
        Reproduced::NotResolvable(_)
    ));
    let mut spec = snapshot(&live).clone();
    spec.config["harness"]["type"] = json!("a2a");
    assert!(matches!(
        reproduces(&service, &spec, &externals, &owner()),
        Reproduced::NotResolvable(_)
    ));
}

#[test]
fn two_revisions_of_one_release_each_have_a_snapshot_with_its_own_number() {
    let (mut service, config) = example("chat");
    let mut second = config.clone();
    second["metadata"]["name"] = json!("chat-next");
    set(
        &mut second,
        "/spec/harness/adam/agent/folder/files/extra.md",
        json!("more"),
    );
    set(
        &mut service,
        "/spec/release",
        json!({ "defaultChannel": "production", "channels": {
            "production": { "configRef": { "name": config["metadata"]["name"] } },
            "staging": { "configRef": { "name": "chat-next" } } } }),
    );
    let (service, first) = typed(&service, &config);
    let second: AgentConfig = serde_json::from_value(second).unwrap();
    let externals = Externals::default().with_default_image("registry.example/agent:1");
    let configs = BTreeMap::from([
        (first.metadata.name.clone().unwrap(), first),
        ("chat-next".to_owned(), second),
    ]);
    let plan = resolve_release(&service, &configs, &externals, &owner(), &[])
        .unwrap()
        .unwrap();
    assert_eq!(plan.live.len(), 2);
    let numbers: Vec<u32> = plan.live.iter().map(|r| snapshot(r).number).collect();
    assert_eq!(numbers, [1, 2]);
    assert_ne!(
        snapshot(&plan.live[0]).resolved.digest,
        snapshot(&plan.live[1]).resolved.digest
    );
}
