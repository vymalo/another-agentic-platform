//! `spec.authorization.policyRef`, read (AD-028, AD-091, owner decision 2026-12-19): a service that names an `AccessPolicy`
//! resolves to the agent the same service with `access.audience` written inline resolves to (the audience reaches no pod), and
//! a policy that cannot be read is an issue that names it.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use aap_api::AccessPolicy;
use aap_domain::Externals;
use common::{assert_issue, issues_with, must_resolve_with, remove, set};
use serde_json::{Value, json};

const NS: &str = "another-agentic-system";

fn policy(name: &str, namespace: &str) -> AccessPolicy {
    serde_json::from_value(json!({
        "apiVersion": "agents.vymalo.com/v1alpha1", "kind": "AccessPolicy",
        "metadata": {"name": name, "namespace": namespace},
        "spec": {"title": "Staff", "audience": ["agent.use:coder"]},
    }))
    .unwrap()
}

fn with_policy(name: &str) -> impl FnOnce(&mut Value, &mut Value) + '_ {
    move |s, _| {
        remove(s, "/spec/access/audience");
        set(
            s,
            "/spec/authorization",
            json!({"policyRef": {"name": name}}),
        );
    }
}

fn operator() -> Externals {
    Externals::default()
}

#[test]
fn a_service_with_a_policy_resolves_to_the_agent_the_inline_audience_gives() {
    let inline = must_resolve_with("coder", &operator(), |_, _| {});
    let externals = operator().with_access_policy(policy("staff", NS));
    let by_policy = must_resolve_with("coder", &externals, with_policy("staff"));
    assert_eq!(
        by_policy, inline,
        "the audience reaches no pod and no digest"
    );
}

#[test]
fn a_missing_policy_another_namespace_both_forms_a_bad_name_and_a_missing_kind_are_issues() {
    let issues = issues_with("coder", &operator(), with_policy("absent"));
    assert_issue(
        &issues,
        "spec.authorization.policyRef",
        "AccessPolicy \"absent\" was not found",
    );
    assert_issue(
        &issues,
        "spec.authorization.policyRef",
        "set spec.access.audience inline",
    );

    let elsewhere = operator().with_access_policy(policy("staff", "other"));
    let issues = issues_with("coder", &elsewhere, with_policy("staff"));
    assert_issue(
        &issues,
        "spec.authorization.policyRef",
        "is in namespace \"other\"",
    );

    let here = operator().with_access_policy(policy("staff", NS));
    let issues = issues_with("coder", &here, |s, _| {
        set(s, "/spec/access/audience", json!(["agent.use:coder"]));
        set(
            s,
            "/spec/authorization",
            json!({"policyRef": {"name": "staff"}}),
        );
    });
    assert_issue(
        &issues,
        "spec.authorization.policyRef",
        "exclusive with access.audience",
    );

    let issues = issues_with("coder", &operator(), with_policy("Not A Name"));
    assert_issue(
        &issues,
        "spec.authorization.policyRef.name",
        "is not the name of an object",
    );

    let issues = issues_with(
        "coder",
        &operator().with_kind_not_installed("AccessPolicy"),
        with_policy("staff"),
    );
    assert_issue(
        &issues,
        "spec.authorization.policyRef",
        "install the CRDs chart",
    );
}
