//! The registry publishes the audience of an agent the same way whether the agent states it or names an
//! `AccessPolicy` (AD-091). The registry reads a `DirectoryEntry`, so the two sources meet here: a policy's
//! values are the entry's `audience`, and a policy that cannot be read is an empty one (administrators only).

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use aap_registry::build;
use serde_json::{Value, json};
use support::{audienced, entry};

fn audience_in(body: &[u8]) -> Option<Value> {
    let doc: Value = serde_json::from_slice(body).unwrap();
    doc["linkset"][0]["item"][0].get("audience").cloned()
}

#[test]
fn an_audience_from_a_policy_gives_the_bytes_of_the_same_audience_stated_inline() {
    // Both sources reach the registry as the entry's values, in the order each states them.
    let from_inline = build(
        &[audienced(
            "ns",
            "coder",
            &["agent.use:reviewer", "agent.use:coder"],
        )],
        None,
    )
    .unwrap();
    let from_policy = build(
        &[audienced(
            "ns",
            "coder",
            &["agent.use:coder", "agent.use:reviewer", "agent.use:coder"],
        )],
        None,
    )
    .unwrap();
    assert_eq!(from_inline.body, from_policy.body);
    assert_eq!(from_inline.etag, from_policy.etag);
    assert_eq!(
        audience_in(&from_policy.body),
        Some(json!(["agent.use:coder", "agent.use:reviewer"]))
    );
}

#[test]
fn a_missing_policy_lists_the_agent_with_no_audience_for_administrators_only() {
    // The controller gives such an agent an empty audience. It is listed, and nothing widens it.
    let built = build(&[audienced("ns", "coder", &[])], None).unwrap();
    assert_eq!(audience_in(&built.body), None);
    assert_eq!(
        built.body,
        build(&[entry("ns", "coder")], None).unwrap().body
    );
    assert!(built.audience_withheld.is_empty());
}
