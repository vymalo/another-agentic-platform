//! `requireApproval` (K12): the tools of an MCP server that wait for the person's yes, as the `APPROVAL_TOOLS` of a folder
//! agent. What a provider asks for always holds, an agent only adds to it, and an entry that would hold nothing back is
//! refused instead of looking as if it did.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use aap_api::{ToolProvider, ToolUniverse};
use aap_domain::{Externals, contract::env, validate_provider};
use aap_ports::EnvValue;
use common::{assert_issue, issues_with, must_resolve_with, resolved_with, set};
use serde_json::{Value, json};

const NS: &str = "another-agentic-system";

fn provider(tools: &Value, asks: &Value) -> ToolProvider {
    serde_json::from_value(json!({
        "apiVersion": "agents.vymalo.com/v1alpha1", "kind": "ToolProvider",
        "metadata": {"name": "crm", "namespace": NS},
        "spec": {"title": "CRM", "mcp": {
            "url": "https://crm.example.invalid/mcp", "tools": tools, "requireApproval": asks,
        }},
    }))
    .unwrap()
}

fn with(provider: ToolProvider) -> Externals {
    Externals::default().with_tool_provider(provider)
}

/// `chat` with the provider `crm`, and the agent's own list.
fn chat(own: Value) -> impl FnOnce(&mut Value, &mut Value) {
    move |_, c| {
        set(
            c,
            "/spec/tools/mcpServers",
            json!({"crm": {"providerRef": {"name": "crm"}, "requireApproval": own}}),
        );
    }
}

/// `APPROVAL_TOOLS` of the agent, `None` when it is not set.
fn asks(externals: &Externals, change: impl FnOnce(&mut Value, &mut Value)) -> Option<String> {
    let resolved = must_resolve_with("chat", externals, change);
    let agent = &resolved.runtime.workloads[0];
    let values: Vec<String> = agent
        .container
        .env
        .iter()
        .filter(|e| e.name == env::APPROVAL_TOOLS)
        .map(|e| match &e.value {
            EnvValue::Literal(v) => v.clone(),
            other => panic!("not a literal: {other:?}"),
        })
        .collect();
    assert!(values.len() <= 1, "{values:?}");
    values.into_iter().next()
}

#[test]
fn nothing_is_set_when_no_tool_asks() {
    assert_eq!(
        asks(&with(provider(&json!([]), &json!([]))), chat(json!([]))),
        None
    );
}

#[test]
fn the_providers_list_and_the_agents_both_hold_by_the_name_the_model_calls() {
    let crm = || with(provider(&json!([]), &json!(["send", "delete_*"])));
    assert_eq!(
        asks(&crm(), chat(json!([]))).unwrap(),
        "crm__delete_*,crm__send"
    );
    assert_eq!(
        asks(&crm(), chat(json!(["update", "send"]))).unwrap(),
        "crm__delete_*,crm__send,crm__update"
    );
    assert_eq!(
        asks(&with(provider(&json!([]), &json!([]))), chat(json!(["*"]))).unwrap(),
        "crm__*"
    );
}

#[test]
fn an_inline_server_asks_too() {
    let inline = |_: &mut Value, c: &mut Value| {
        set(
            c,
            "/spec/tools/mcpServers",
            json!({"mail": {"url": "https://mail.example.invalid/mcp", "requireApproval": ["send"]}}),
        );
    };
    assert_eq!(asks(&Externals::default(), inline).unwrap(), "mail__send");
}

/// adam refuses to start on a name that is none of its tools, so what `include` took away is not named.
#[test]
fn an_entry_for_a_tool_the_universe_leaves_out_is_not_written() {
    let universe: ToolUniverse = serde_json::from_value(json!({
        "apiVersion": "agents.vymalo.com/v1alpha1", "kind": "ToolUniverse",
        "metadata": {"name": "readers", "namespace": NS},
        "spec": {"mcpServers": {"crm": {"providerRef": {"name": "crm"}, "include": ["list", "send"]}}},
    }))
    .unwrap();
    let externals = with(provider(
        &json!(["list", "send", "delete"]),
        &json!(["send", "delete"]),
    ))
    .with_tool_universe(universe);
    let by_ref = |_: &mut Value, c: &mut Value| {
        set(c, "/spec/tools", json!({}));
        set(c, "/spec/toolUniverseRef", json!({"name": "readers"}));
    };
    assert_eq!(asks(&externals, by_ref).unwrap(), "crm__send");
}

#[test]
fn an_entry_that_holds_nothing_back_is_refused() {
    let listed = with(provider(&json!(["send"]), &json!([])));
    for typo in ["sned", "delete_*"] {
        let issues = issues_with("chat", &listed, chat(json!([typo])));
        assert_issue(
            &issues,
            "mcpServers[crm].requireApproval",
            "nothing would wait",
        );
    }
    let wrong = provider(&json!(["send"]), &json!(["sned"]));
    let issues = validate_provider(&wrong).unwrap_err();
    assert_issue(&issues, "spec.mcp.requireApproval[0]", "nothing would wait");
    let issues = issues_with("chat", &with(wrong), chat(json!([])));
    assert_issue(
        &issues,
        "ToolProvider crm spec.mcp.requireApproval",
        "nothing would wait",
    );
}

/// A comma would split into two names in `APPROVAL_TOOLS`, the second of any server.
#[test]
fn an_entry_adam_cannot_read_is_refused() {
    let crm = with(provider(&json!([]), &json!([])));
    for bad in ["", "a,b", "a*b", "**", "_x", "a b", "$(X)"] {
        let issues = issues_with("chat", &crm, chat(json!([bad])));
        assert_issue(
            &issues,
            "mcpServers[crm].requireApproval",
            "neither a tool's name",
        );
        assert!(
            validate_provider(&provider(&json!([]), &json!([bad]))).is_err(),
            "{bad:?}"
        );
    }
}

#[test]
fn the_coder_never_asks_so_it_refuses_a_server_that_does() {
    let crm = with(provider(&json!([]), &json!(["send"])));
    let issues = issues_with("coder", &crm, |_, c| {
        set(
            c,
            "/spec/tools/mcpServers",
            json!({"crm": {"providerRef": {"name": "crm"}}}),
        );
    });
    assert_issue(
        &issues,
        "mcpServers[crm].requireApproval",
        "the coder never asks",
    );
}

/// The environment beats the config, so the variable cannot be written by hand.
#[test]
fn extra_env_cannot_replace_the_list() {
    let refused = resolved_with("chat", &Externals::default(), |_, c| {
        set(c, "/spec/extraEnv/APPROVAL_TOOLS", json!("x"));
    });
    assert_issue(&refused.unwrap_err(), "extraEnv", "");
}

/// Each list holds 32 at most; the two together may hold more.
#[test]
fn a_list_is_bounded_and_the_two_together_are_not() {
    let names = |from: usize, n: usize| -> Value {
        (from..from + n)
            .map(|i| json!(format!("tool_{i}")))
            .collect()
    };
    let crm = |n| with(provider(&json!([]), &names(0, n)));
    let both = asks(&crm(32), chat(names(100, 32))).unwrap();
    assert_eq!(both.split(',').count(), 64);
    assert_issue(
        &issues_with("chat", &crm(32), chat(names(100, 33))),
        "mcpServers[crm].requireApproval",
        "at most 32",
    );
    assert_issue(
        &issues_with("chat", &crm(33), chat(json!([]))),
        "ToolProvider crm spec.mcp.requireApproval",
        "at most 32",
    );
    assert!(validate_provider(&provider(&json!([]), &names(0, 33))).is_err());
}
