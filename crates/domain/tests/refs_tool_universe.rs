//! `spec.toolUniverseRef`, read (AD-089, owner decision 2026-12-19): an agent that names a `ToolUniverse` gets exactly what an
//! agent with the same tools written inline gets, the digest included. The universe is folded first and the providers
//! second, so a `providerRef` inside a universe is read as one of the config itself. The rest is what is refused.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use aap_api::{ToolProvider, ToolUniverse};
use aap_domain::Externals;
use common::{assert_issue, example, issues_with, must_resolve_with, set};
use serde_json::{Value, json};

const NS: &str = "another-agentic-system";
const DEFAULT_IMAGE: &str = "ghcr.io/vymalo/another-adam-rs/coder:sha-9a1fd4e@sha256:c3c178b7d73599f40d53f798616e510346abd3300a622b09b2bc233109f12b44";

fn provider(name: &str, tools: &Value) -> ToolProvider {
    serde_json::from_value(json!({
        "apiVersion": "agents.vymalo.com/v1alpha1", "kind": "ToolProvider",
        "metadata": {"name": name, "namespace": NS},
        "spec": {"title": name, "mcp": {"url": format!("https://{name}.example.invalid/mcp"), "tools": tools}},
    }))
    .unwrap()
}

fn universe(name: &str, namespace: &str, spec: &Value) -> ToolUniverse {
    serde_json::from_value(json!({
        "apiVersion": "agents.vymalo.com/v1alpha1", "kind": "ToolUniverse",
        "metadata": {"name": name, "namespace": namespace}, "spec": spec,
    }))
    .unwrap()
}

fn operator() -> Externals {
    Externals::default()
        .with_default_image(DEFAULT_IMAGE)
        .with_tool_provider(provider("websearch", &json!([])))
        .with_tool_provider(provider("context7", &json!([])))
}

fn github() -> Value {
    json!({"sidecar": true, "port": 8082, "host": ""})
}

fn by_ref(name: &str) -> impl FnOnce(&mut Value, &mut Value) + '_ {
    move |_, c| {
        set(c, "/spec/tools", json!({}));
        set(c, "/spec/toolUniverseRef", json!({ "name": name }));
    }
}

/// The inline form of the tools the universes below fold to.
fn inline(_: &mut Value, c: &mut Value) {
    set(
        c,
        "/spec/tools",
        json!({
            "githubMcp": github(),
            "mcpServers": {
                "websearch": {"providerRef": {"name": "websearch"}},
                "context7": {"providerRef": {"name": "context7"}},
            },
        }),
    );
}

#[test]
fn a_universe_reference_gives_what_the_inline_tools_give_with_the_providers_read_after_it() {
    let baseline = must_resolve_with("coder", &operator(), inline);

    let one = operator().with_tool_universe(universe(
        "all",
        NS,
        &json!({"githubMcp": github(), "mcpServers": {
            "websearch": {"providerRef": {"name": "websearch"}},
            "context7": {"providerRef": {"name": "context7"}},
        }}),
    ));
    let got = must_resolve_with("coder", &one, by_ref("all"));
    assert_eq!(got, baseline);
    assert_eq!(got.digest, baseline.digest);

    // A chain: the child adds a server and the GitHub one, the parent holds the other.
    let chain = operator()
        .with_tool_universe(universe(
            "base",
            NS,
            &json!({"mcpServers": {"websearch": {"providerRef": {"name": "websearch"}}}}),
        ))
        .with_tool_universe(universe(
            "child",
            NS,
            &json!({"extends": [{"name": "base"}], "githubMcp": github(), "mcpServers": {
                "context7": {"providerRef": {"name": "context7"}},
            }}),
        ));
    assert_eq!(
        must_resolve_with("coder", &chain, by_ref("child")),
        baseline
    );
}

#[test]
fn include_narrows_the_providers_own_tools_and_an_empty_result_is_refused() {
    let narrowed_inline = must_resolve_with(
        "coder",
        &Externals::default()
            .with_default_image(DEFAULT_IMAGE)
            .with_tool_provider(provider("websearch", &json!(["search"])))
            .with_tool_provider(provider("context7", &json!([]))),
        inline,
    );
    // The provider lists two tools; the universe keeps one: the same as a provider that lists that one.
    let wide = Externals::default()
        .with_default_image(DEFAULT_IMAGE)
        .with_tool_provider(provider("websearch", &json!(["search", "fetch"])))
        .with_tool_provider(provider("context7", &json!([])))
        .with_tool_universe(universe(
            "all",
            NS,
            &json!({"githubMcp": github(), "mcpServers": {
                "websearch": {"providerRef": {"name": "websearch"}, "include": ["search"]},
                "context7": {"providerRef": {"name": "context7"}},
            }}),
        ));
    assert_eq!(
        must_resolve_with("coder", &wide, by_ref("all")),
        narrowed_inline
    );

    // No tool of the provider is left: adam would read the empty list as every tool.
    let nothing = Externals::default()
        .with_default_image(DEFAULT_IMAGE)
        .with_tool_provider(provider("websearch", &json!(["search"])))
        .with_tool_provider(provider("context7", &json!([])))
        .with_tool_universe(universe(
            "all",
            NS,
            &json!({"mcpServers": {
                "websearch": {"providerRef": {"name": "websearch"}, "include": ["other"]},
                "context7": {"providerRef": {"name": "context7"}},
            }}),
        ));
    let issues = issues_with("coder", &nothing, by_ref("all"));
    assert_issue(&issues, "spec.toolUniverseRef", "no tool would be left");
}

#[test]
fn the_digest_follows_the_content_of_a_universe_and_any_it_extends() {
    let digest_of = |optional: bool| {
        let externals = operator()
            .with_tool_universe(universe(
                "base",
                NS,
                &json!({"mcpServers": {"websearch": {"providerRef": {"name": "websearch"}, "optional": optional}}}),
            ))
            .with_tool_universe(universe("child", NS, &json!({"extends": [{"name": "base"}]})));
        must_resolve_with("coder", &externals, by_ref("child")).digest
    };
    assert_ne!(
        digest_of(false),
        digest_of(true),
        "an edit of a parent rolls the agent"
    );
}

#[test]
fn a_missing_universe_a_missing_parent_a_loop_another_namespace_both_forms_and_a_missing_kind_are_issues()
 {
    let issues = issues_with("coder", &operator(), by_ref("Not A Name"));
    assert_issue(
        &issues,
        "spec.toolUniverseRef.name",
        "is not the name of an object",
    );

    let issues = issues_with("coder", &operator(), by_ref("absent"));
    assert_issue(
        &issues,
        "spec.toolUniverseRef",
        "ToolUniverse \"absent\" was not found",
    );

    let orphan = operator().with_tool_universe(universe(
        "child",
        NS,
        &json!({"extends": [{"name": "gone"}]}),
    ));
    let issues = issues_with("coder", &orphan, by_ref("child"));
    assert_issue(&issues, "spec.toolUniverseRef", "\"gone\" was not found");

    let looped = operator()
        .with_tool_universe(universe("a", NS, &json!({"extends": [{"name": "b"}]})))
        .with_tool_universe(universe("b", NS, &json!({"extends": [{"name": "a"}]})));
    assert_issue(
        &issues_with("coder", &looped, by_ref("a")),
        "spec.toolUniverseRef",
        "in a loop",
    );

    let elsewhere = operator().with_tool_universe(universe("all", "other", &json!({})));
    assert_issue(
        &issues_with("coder", &elsewhere, by_ref("all")),
        "spec.toolUniverseRef",
        "is in namespace \"other\"",
    );

    // A parent of another namespace is refused too.
    let mixed = operator()
        .with_tool_universe(universe("base", "other", &json!({})))
        .with_tool_universe(universe(
            "child",
            NS,
            &json!({"extends": [{"name": "base"}]}),
        ));
    assert_issue(
        &issues_with("coder", &mixed, by_ref("child")),
        "spec.toolUniverseRef",
        "is in namespace \"other\"",
    );

    let here = operator().with_tool_universe(universe("all", NS, &json!({})));
    let issues = issues_with("coder", &here, |_, c| {
        set(c, "/spec/toolUniverseRef", json!({"name": "all"}));
    });
    assert_issue(&issues, "spec.toolUniverseRef", "exclusive");

    let issues = issues_with(
        "coder",
        &operator().with_kind_not_installed("ToolUniverse"),
        by_ref("all"),
    );
    assert_issue(&issues, "spec.toolUniverseRef", "install the CRDs chart");
    let _ = example("coder");
}

#[test]
fn an_issue_about_a_server_of_the_universe_names_the_universe() {
    let externals = operator().with_tool_universe(universe(
        "all",
        NS,
        &json!({"mcpServers": {"Bad Name": {"url": "https://x.example.invalid/mcp"}}}),
    ));
    let issues = issues_with("coder", &externals, by_ref("all"));
    assert!(
        issues.iter().any(|i| i
            .field
            .starts_with("ToolUniverse all spec.mcpServers[Bad Name]")),
        "{issues:?}"
    );
}

#[test]
fn an_issue_about_a_server_a_parent_wrote_names_the_parent() {
    let externals = operator()
        .with_tool_universe(universe(
            "b",
            NS,
            &json!({"mcpServers": {"Bad Name": {"url": "https://x.example.invalid/mcp"}}}),
        ))
        .with_tool_universe(universe("a", NS, &json!({"extends": [{"name": "b"}]})));
    let issues = issues_with("coder", &externals, by_ref("a"));
    assert!(
        issues.iter().any(|i| i
            .field
            .starts_with("ToolUniverse b spec.mcpServers[Bad Name]")),
        "{issues:?}"
    );
    assert!(
        issues
            .iter()
            .all(|i| !i.field.starts_with("ToolUniverse a spec.mcpServers")),
        "{issues:?}"
    );
}
