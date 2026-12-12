//! The coder is the `coder` profile of `adam-agent` (adam-rs ADR 0109, since v0.18): `binary: adam-agent` over `agent.embedded`
//! is the new spelling, `binary: adam-coder` its earlier name, and the operator runs both the same way.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use aap_domain::{ResolvedAgent, contract};
use common::{assert_issue, issues, must_resolve, remove, set};
use serde_json::{Value, json};

const BINARY: &str = "/spec/harness/adam/binary";

fn agent_env(r: &ResolvedAgent) -> Vec<(String, String)> {
    r.runtime
        .workloads
        .iter()
        .flat_map(|w| {
            w.container
                .env
                .iter()
                .map(|e| (e.name.clone(), format!("{:?}", e.value)))
        })
        .collect()
}

fn as_name(binary: &'static str) -> impl FnOnce(&mut Value, &mut Value) {
    move |_, c| set(c, BINARY, json!(binary))
}

#[test]
fn the_coder_runs_the_coder_profile_of_the_one_binary() {
    let r = must_resolve("coder", as_name("adam-agent"));
    for w in &r.runtime.workloads {
        // The image's own entrypoint (`tini -- adam-agent` since adam-rs v0.18), as the chart leaves it.
        assert!(w.container.command.is_empty(), "{}: no command", w.name);
        let first = w.container.env.first().expect("an environment");
        assert_eq!(first.name, contract::env::ADAM_PROFILE, "{}: first", w.name);
        assert_eq!(
            format!("{:?}", first.value),
            format!("{:?}", aap_ports::EnvValue::Literal("coder".to_owned())),
        );
    }
}

#[test]
fn the_earlier_name_adam_coder_is_accepted_and_runs_the_same() {
    let new = must_resolve("coder", as_name("adam-agent"));
    let old = must_resolve("coder", as_name("adam-coder"));
    assert_eq!(
        new.digest, old.digest,
        "one resource, two spellings, one pod"
    );
    assert_eq!(agent_env(&new), agent_env(&old));
}

#[test]
fn a_folder_agent_gets_no_profile() {
    let r = must_resolve("chat", |_, _| {});
    assert!(
        agent_env(&r)
            .iter()
            .all(|(n, _)| n != contract::env::ADAM_PROFILE),
        "the default profile, `chat`, is not written"
    );
    for w in &r.runtime.workloads {
        assert_eq!(w.container.command, ["tini", "--", "adam-agent"]);
    }
}

#[test]
fn adam_agent_over_the_embedded_agent_needs_the_coder_block() {
    let i = issues("coder", |_, c| {
        set(c, BINARY, json!("adam-agent"));
        remove(c, "/spec/harness/adam/coder");
    });
    assert_issue(
        &i,
        "spec.harness.adam",
        "needs agent.embedded and the coder block",
    );
}

#[test]
fn adam_agent_with_a_folder_and_a_coder_block_is_refused() {
    let i = issues("chat", |_, c| {
        set(
            c,
            "/spec/harness/adam/coder",
            json!({"github": {"token": {"secretRef": {"name": "gh", "key": "GITHUB_TOKEN"}}}}),
        );
    });
    assert_issue(
        &i,
        "spec.harness.adam",
        "needs agent.folder and no coder block",
    );
}

#[test]
fn the_coder_under_either_name_has_no_max_access_tier_of_its_own_at_adam() {
    for name in ["adam-agent", "adam-coder"] {
        let i = issues("coder", |s, c| {
            as_name(name)(s, c);
            set(c, "/spec/harness/adam/maxAccessTier", json!("edits"));
        });
        assert_issue(&i, "maxAccessTier", "maxAccessTier is for an agent folder");
    }
}
