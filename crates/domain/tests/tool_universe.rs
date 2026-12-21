//! `flatten` and `narrow` (AD-089): the composition of tool universes, on plain data. No cluster, no provider.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;

use aap_api::{ToolProvider, ToolUniverse, ToolUniverseSpec, Tools};
use aap_domain::{UniverseIssue, check_chain, flatten, narrow, unknown_includes};
use proptest::prelude::*;
use serde_json::{Value, json};

fn universe(name: &str, spec: Value) -> (String, ToolUniverse) {
    let spec: ToolUniverseSpec = serde_json::from_value(spec).expect("a spec");
    (name.to_owned(), ToolUniverse::new(name, spec))
}

fn set(universes: Vec<(String, ToolUniverse)>) -> BTreeMap<String, ToolUniverse> {
    universes.into_iter().collect()
}

fn extends(names: &[&str]) -> Value {
    Value::Array(names.iter().map(|n| json!({"name": n})).collect())
}

fn provider(name: &str) -> Value {
    json!({"providerRef": {"name": name}})
}

fn url(u: &str) -> Value {
    json!({"url": u})
}

fn server_names(tools: &Tools) -> Vec<&str> {
    tools.mcp_servers.keys().map(String::as_str).collect()
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

// ------------------------------------------------------------------------------ equality with the inline form

#[test]
fn a_universe_with_no_parent_is_the_inline_tools_it_holds() {
    let spec = json!({
        "githubMcp": {"sidecar": true, "port": 8090, "host": "ghe.example.invalid"},
        "mcpServers": {
            "search": {"providerRef": {"name": "search"}, "optional": true},
            "docs": {"url": "http://docs.example.invalid/mcp", "files": true,
                     "headers": {"Authorization": {"prefix": "Bearer ", "secretRef": {"name": "s", "key": "k"}}}}
        },
        "allowInsecureHttp": true
    });
    let inline: Tools = serde_json::from_value(json!({
        "githubMcp": {"sidecar": true, "port": 8090, "host": "ghe.example.invalid"},
        "mcpServers": {
            "search": {"providerRef": {"name": "search"}, "optional": true},
            "docs": {"url": "http://docs.example.invalid/mcp", "files": true,
                     "headers": {"Authorization": {"prefix": "Bearer ", "secretRef": {"name": "s", "key": "k"}}}}
        },
        "allowInsecureHttp": true
    }))
    .unwrap();
    let flat = flatten("only", &set(vec![universe("only", spec)])).unwrap();
    assert_eq!(flat.tools, inline);
    assert!(flat.includes.is_empty());
    assert_eq!(flat.read, ["only"]);
}

#[test]
fn an_empty_universe_is_empty_tools() {
    let flat = flatten("e", &set(vec![universe("e", json!({}))])).unwrap();
    assert_eq!(flat.tools, Tools::default());
}

// ------------------------------------------------------------------------------ composition

#[test]
fn parents_come_first_and_the_universe_itself_wins() {
    let all = set(vec![
        universe(
            "base",
            json!({"mcpServers": {"a": provider("base-a"), "b": provider("base-b")}}),
        ),
        universe(
            "top",
            json!({"extends": extends(&["base"]), "mcpServers": {"b": provider("top-b"), "c": provider("top-c")}}),
        ),
    ]);
    let flat = flatten("top", &all).unwrap();
    assert_eq!(server_names(&flat.tools), ["a", "b", "c"]);
    let b = &flat.tools.mcp_servers["b"];
    assert_eq!(b.provider_ref.as_ref().unwrap().name, "top-b");
    assert_eq!(flat.read, ["base", "top"]);
}

#[test]
fn a_later_parent_wins_over_an_earlier_one() {
    let all = set(vec![
        universe("one", json!({"mcpServers": {"s": provider("from-one")}})),
        universe("two", json!({"mcpServers": {"s": provider("from-two")}})),
        universe("top", json!({"extends": extends(&["one", "two"])})),
    ]);
    let s = &flatten("top", &all).unwrap().tools.mcp_servers["s"];
    assert_eq!(s.provider_ref.as_ref().unwrap().name, "from-two");
    // and the other order gives the other winner: order is the rule, not the names
    let all = set(vec![
        universe("one", json!({"mcpServers": {"s": provider("from-one")}})),
        universe("two", json!({"mcpServers": {"s": provider("from-two")}})),
        universe("top", json!({"extends": extends(&["two", "one"])})),
    ]);
    let s = &flatten("top", &all).unwrap().tools.mcp_servers["s"];
    assert_eq!(s.provider_ref.as_ref().unwrap().name, "from-one");
}

#[test]
fn a_replaced_server_is_replaced_whole_and_no_field_is_merged() {
    let all = set(vec![
        universe(
            "base",
            json!({"mcpServers": {"s": {
                "url": "http://old.example.invalid/mcp", "optional": true, "files": true,
                "when": {"keywords": ["issue"]},
                "headers": {"X-Old": {"secretRef": {"name": "old", "key": "k"}}}
            }}}),
        ),
        universe(
            "top",
            json!({"extends": extends(&["base"]), "mcpServers": {"s": url("http://new.example.invalid/mcp")}}),
        ),
    ]);
    let s = &flatten("top", &all).unwrap().tools.mcp_servers["s"];
    assert_eq!(s.url.as_deref(), Some("http://new.example.invalid/mcp"));
    assert!(
        s.headers.is_empty(),
        "no header of the replaced entry survives"
    );
    assert!(!s.optional && !s.files && s.when.is_none());
}

#[test]
fn the_chain_is_read_through_grandparents() {
    let all = set(vec![
        universe(
            "g",
            json!({"mcpServers": {"x": provider("g-x"), "y": provider("g-y")}}),
        ),
        universe(
            "p",
            json!({"extends": extends(&["g"]), "mcpServers": {"y": provider("p-y")}}),
        ),
        universe(
            "c",
            json!({"extends": extends(&["p"]), "mcpServers": {"z": provider("c-z")}}),
        ),
    ]);
    let flat = flatten("c", &all).unwrap();
    let providers: Vec<_> = flat
        .tools
        .mcp_servers
        .iter()
        .map(|(k, v)| (k.as_str(), v.provider_ref.as_ref().unwrap().name.as_str()))
        .collect();
    assert_eq!(providers, [("x", "g-x"), ("y", "p-y"), ("z", "c-z")]);
    assert_eq!(flat.read, ["g", "p", "c"]);
}

#[test]
fn a_diamond_is_not_a_cycle_and_reads_the_shared_parent_once() {
    let all = set(vec![
        universe("d", json!({"mcpServers": {"s": provider("d-s")}})),
        universe("b", json!({"extends": extends(&["d"])})),
        universe("c", json!({"extends": extends(&["d"])})),
        universe("a", json!({"extends": extends(&["b", "c"])})),
    ]);
    let flat = flatten("a", &all).unwrap();
    assert_eq!(server_names(&flat.tools), ["s"]);
    assert_eq!(flat.read, ["d", "b", "c", "a"]);
}

#[test]
fn the_github_sidecar_of_the_later_universe_wins_and_an_absent_one_leaves_it() {
    let all = set(vec![
        universe(
            "base",
            json!({"githubMcp": {"sidecar": true, "port": 8081}}),
        ),
        universe("quiet", json!({})),
        universe("top", json!({"extends": extends(&["base", "quiet"])})),
        universe(
            "own",
            json!({"extends": extends(&["base"]), "githubMcp": {"sidecar": false, "port": 8082}}),
        ),
    ]);
    assert_eq!(
        flatten("top", &all).unwrap().tools.github_mcp.unwrap().port,
        8081
    );
    let own = flatten("own", &all).unwrap().tools.github_mcp.unwrap();
    assert!(!own.sidecar);
    assert_eq!(own.port, 8082);
}

// ------------------------------------------------------------------------------ allowInsecureHttp

#[test]
fn allow_insecure_http_is_not_inherited() {
    let all = set(vec![
        universe("loose", json!({"allowInsecureHttp": true})),
        universe("top", json!({"extends": extends(&["loose"])})),
        universe("grand", json!({"extends": extends(&["top"])})),
    ]);
    assert!(
        flatten("loose", &all).unwrap().tools.allow_insecure_http,
        "the named universe's own value counts"
    );
    assert!(!flatten("top", &all).unwrap().tools.allow_insecure_http);
    assert!(!flatten("grand", &all).unwrap().tools.allow_insecure_http);
}

#[test]
fn a_child_may_set_allow_insecure_http_itself() {
    let all = set(vec![
        universe("strict", json!({})),
        universe(
            "top",
            json!({"extends": extends(&["strict"]), "allowInsecureHttp": true}),
        ),
    ]);
    assert!(flatten("top", &all).unwrap().tools.allow_insecure_http);
}

// ------------------------------------------------------------------------------ the limits

fn chain(len: usize) -> BTreeMap<String, ToolUniverse> {
    // u1 extends u2 extends ... u<len>
    set((1..=len)
        .map(|i| {
            let spec = if i < len {
                json!({"extends": extends(&[&format!("u{}", i + 1)])})
            } else {
                json!({"mcpServers": {"end": provider("end")}})
            };
            universe(&format!("u{i}"), spec)
        })
        .collect())
}

#[test]
fn a_chain_of_four_is_the_deepest_allowed() {
    let flat = flatten("u1", &chain(4)).unwrap();
    assert_eq!(server_names(&flat.tools), ["end"]);
    assert_eq!(flat.read, ["u4", "u3", "u2", "u1"]);
}

#[test]
fn a_chain_of_five_is_refused_with_its_path() {
    let err = flatten("u1", &chain(5)).unwrap_err();
    assert_eq!(
        err,
        UniverseIssue::TooDeep {
            path: strs(&["u1", "u2", "u3", "u4", "u5"])
        }
    );
    assert!(err.to_string().contains("u1 -> u2 -> u3 -> u4 -> u5"));
}

#[test]
fn naming_the_middle_of_a_long_chain_is_depth_counted_from_there() {
    assert!(flatten("u2", &chain(5)).is_ok());
}

/// `width` children of a root, each with one child of its own: `1 + 2 * width` universes, three deep.
fn spread(width: usize) -> BTreeMap<String, ToolUniverse> {
    let names: Vec<String> = (0..width).map(|i| format!("c{i}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut all = vec![universe("root", json!({"extends": extends(&refs)}))];
    for i in 0..width {
        all.push(universe(
            &format!("c{i}"),
            json!({"extends": extends(&[&format!("g{i}")])}),
        ));
        all.push(universe(&format!("g{i}"), json!({})));
    }
    set(all)
}

#[test]
fn sixteen_universes_are_allowed_and_seventeen_are_not() {
    // root + 7 children + 7 grandchildren = 15; add one more child with no child of its own = 16
    let mut sixteen = spread(7);
    sixteen.extend([universe("extra", json!({}))]);
    let mut spec = sixteen["root"].spec.clone();
    spec.extends.push(aap_api::UniverseRef {
        name: "extra".into(),
    });
    sixteen.insert("root".into(), ToolUniverse::new("root", spec));
    assert_eq!(flatten("root", &sixteen).unwrap().read.len(), 16);

    // root + 8 children + 8 grandchildren = 17
    assert_eq!(
        flatten("root", &spread(8)).unwrap_err(),
        UniverseIssue::TooMany
    );
}

// ------------------------------------------------------------------------------ the refusals

#[test]
fn a_cycle_is_refused_and_named() {
    let all = set(vec![
        universe("a", json!({"extends": extends(&["b"])})),
        universe("b", json!({"extends": extends(&["c"])})),
        universe("c", json!({"extends": extends(&["a"])})),
    ]);
    for start in ["a", "b", "c"] {
        let err = flatten(start, &all).unwrap_err();
        let UniverseIssue::Cycle { path } = &err else {
            panic!("{err:?}")
        };
        assert_eq!(
            path.first(),
            path.last(),
            "the path ends where the loop closes"
        );
        assert_eq!(path.len(), 4);
        assert!(err.to_string().contains(" -> "));
    }
}

#[test]
fn a_universe_that_extends_itself_is_a_cycle() {
    let all = set(vec![universe("a", json!({"extends": extends(&["a"])}))]);
    assert_eq!(
        flatten("a", &all).unwrap_err(),
        UniverseIssue::Cycle {
            path: strs(&["a", "a"])
        }
    );
}

#[test]
fn a_cycle_below_the_named_universe_is_still_refused() {
    let all = set(vec![
        universe("top", json!({"extends": extends(&["a"])})),
        universe("a", json!({"extends": extends(&["b"])})),
        universe("b", json!({"extends": extends(&["a"])})),
    ]);
    assert_eq!(
        flatten("top", &all).unwrap_err(),
        UniverseIssue::Cycle {
            path: strs(&["top", "a", "b", "a"])
        }
    );
}

#[test]
fn an_unknown_universe_names_who_listed_it() {
    let all = set(vec![universe(
        "top",
        json!({"extends": extends(&["ghost"])}),
    )]);
    assert_eq!(
        flatten("top", &all).unwrap_err(),
        UniverseIssue::NotFound {
            name: "ghost".into(),
            named_by: Some("top".into())
        }
    );
    assert_eq!(
        flatten("nobody", &all).unwrap_err(),
        UniverseIssue::NotFound {
            name: "nobody".into(),
            named_by: None
        }
    );
}

// ------------------------------------------------------------------------------ include

#[test]
fn the_include_of_the_winning_entry_is_carried_and_a_replaced_one_is_dropped() {
    let all = set(vec![
        universe(
            "base",
            json!({"mcpServers": {
                "gh": {"providerRef": {"name": "github"}, "include": ["get_issue", "list_issues"]},
                "kept": {"providerRef": {"name": "k"}, "include": ["one"]}
            }}),
        ),
        universe(
            "top",
            json!({"extends": extends(&["base"]), "mcpServers": {
                "gh": {"providerRef": {"name": "github"}, "include": ["create_pull_request"]}
            }}),
        ),
        universe(
            "plain",
            json!({"extends": extends(&["base"]), "mcpServers": {
                "gh": {"providerRef": {"name": "github"}}
            }}),
        ),
    ]);
    let flat = flatten("top", &all).unwrap();
    assert_eq!(flat.includes["gh"], ["create_pull_request"]);
    assert_eq!(flat.includes["kept"], ["one"]);
    // an entry with no include narrows nothing, even when its parent's did
    let flat = flatten("plain", &all).unwrap();
    assert!(!flat.includes.contains_key("gh"));
    assert!(flat.includes.contains_key("kept"));
}

#[test]
fn include_is_not_part_of_the_inline_server() {
    let all = set(vec![universe(
        "u",
        json!({"mcpServers": {"gh": {"providerRef": {"name": "github"}, "include": ["a"]}}}),
    )]);
    let flat = flatten("u", &all).unwrap();
    let inline: Tools =
        serde_json::from_value(json!({"mcpServers": {"gh": {"providerRef": {"name": "github"}}}}))
            .unwrap();
    assert_eq!(flat.tools, inline);
}

#[test]
fn narrow_without_an_include_leaves_the_provider_alone() {
    assert_eq!(
        narrow("s", &strs(&["a", "b"]), &[]).unwrap().tools,
        ["a", "b"]
    );
    assert!(
        narrow("s", &[], &[]).unwrap().tools.is_empty(),
        "every tool stays every tool"
    );
}

#[test]
fn narrow_intersects_in_the_providers_order() {
    let n = narrow("s", &strs(&["a", "b", "c", "d"]), &strs(&["d", "b"])).unwrap();
    assert_eq!(n.tools, ["b", "d"]);
    assert!(n.unknown.is_empty());
}

#[test]
fn narrow_reports_a_name_the_provider_does_not_list_and_still_serves_the_rest() {
    let n = narrow("s", &strs(&["a", "b"]), &strs(&["b", "zzz", "yyy", "zzz"])).unwrap();
    assert_eq!(n.tools, ["b"]);
    assert_eq!(n.unknown, ["yyy", "zzz"]);
}

#[test]
fn narrow_with_an_all_tools_provider_makes_the_include_the_allow_list() {
    let n = narrow("s", &[], &strs(&["x", "y", "x"])).unwrap();
    assert_eq!(n.tools, ["x", "y"]);
    assert!(n.unknown.is_empty());
}

#[test]
fn narrow_never_returns_an_empty_list_that_would_mean_every_tool() {
    let err = narrow("gh", &strs(&["a", "b"]), &strs(&["nope"])).unwrap_err();
    assert_eq!(
        err,
        UniverseIssue::NothingLeft {
            server: "gh".into()
        }
    );
    assert!(err.to_string().contains("mcpServers.gh"));
}

// ------------------------------------------------------------------------------ a property

fn name_strategy() -> impl Strategy<Value = String> {
    "[a-c]".prop_map(String::from)
}

proptest! {
    /// For a chain of universes (no branching), the flattened servers are the overlay of the entries from the deepest
    /// parent to the named universe: the model a reader of the rules would write.
    #[test]
    fn a_chain_flattens_to_the_overlay_of_its_entries(
        layers in proptest::collection::vec(
            proptest::collection::btree_map(name_strategy(), "[a-z]{1,6}", 0..4),
            1..=4,
        )
    ) {
        // layers[0] is the named universe, layers[last] the deepest parent
        let n = layers.len();
        let mut all = Vec::new();
        for (i, layer) in layers.iter().enumerate() {
            let servers: serde_json::Map<String, Value> = layer
                .iter()
                .map(|(k, p)| (k.clone(), provider(p)))
                .collect();
            let mut spec = json!({"mcpServers": servers});
            if i + 1 < n {
                spec["extends"] = extends(&[&format!("l{}", i + 1)]);
            }
            all.push(universe(&format!("l{i}"), spec));
        }
        let flat = flatten("l0", &set(all)).unwrap();
        let mut model: BTreeMap<String, String> = BTreeMap::new();
        for layer in layers.iter().rev() {
            for (k, p) in layer {
                model.insert(k.clone(), p.clone());
            }
        }
        let got: BTreeMap<String, String> = flat
            .tools
            .mcp_servers
            .iter()
            .map(|(k, v)| (k.clone(), v.provider_ref.as_ref().unwrap().name.clone()))
            .collect();
        prop_assert_eq!(got, model);
        prop_assert!(!flat.tools.allow_insecure_http);
    }
}

// ------------------------------------------------------------------------------ what a universe reports of itself

fn one(name: &str, spec: Value) -> ToolUniverse {
    universe(name, spec).1
}

#[test]
fn check_chain_names_a_missing_parent() {
    let me = one("child", json!({"extends": extends(&["gone"])}));
    let err = check_chain(&me, &BTreeMap::new()).unwrap_err();
    assert_eq!(
        err,
        UniverseIssue::NotFound {
            name: "gone".into(),
            named_by: Some("child".into())
        }
    );
}

#[test]
fn check_chain_does_not_find_a_parent_that_the_namespace_does_not_hold() {
    // The map is the universe's own namespace: a parent of another namespace is simply not in it.
    let me = one("child", json!({"extends": extends(&["elsewhere"])}));
    assert!(matches!(
        check_chain(&me, &BTreeMap::new()),
        Err(UniverseIssue::NotFound { .. })
    ));
}

#[test]
fn check_chain_names_a_loop() {
    let a = one("a", json!({"extends": extends(&["b"])}));
    let b = one("b", json!({"extends": extends(&["a"])}));
    let others = set(vec![("b".into(), b)]);
    let err = check_chain(&a, &others).unwrap_err();
    assert_eq!(
        err,
        UniverseIssue::Cycle {
            path: strs(&["a", "b", "a"])
        }
    );
}

#[test]
fn check_chain_names_a_chain_over_the_depth_limit() {
    let all = chain(5);
    let me = all["u1"].clone();
    assert!(matches!(
        check_chain(&me, &all),
        Err(UniverseIssue::TooDeep { .. })
    ));
}

#[test]
fn check_chain_reads_the_universe_as_given_not_as_stored() {
    let stored = one("a", json!({"extends": extends(&["b"])}));
    let edited = one("a", json!({}));
    let others = set(vec![("a".into(), stored)]);
    assert!(check_chain(&edited, &others).is_ok());
}

fn listed(name: &str, tools: &[&str]) -> ToolProvider {
    serde_json::from_value(json!({
        "apiVersion": "agents.vymalo.com/v1alpha1", "kind": "ToolProvider",
        "metadata": {"name": name},
        "spec": {"title": name, "mcp": {"url": "https://tools.example.invalid/mcp", "tools": tools}},
    }))
    .unwrap()
}

fn flat_with_include(include: &[&str]) -> aap_domain::Flattened {
    let u = one(
        "u",
        json!({"mcpServers": {"search": {"providerRef": {"name": "search"}, "include": include}}}),
    );
    flatten("u", &set(vec![("u".into(), u)])).unwrap()
}

#[test]
fn unknown_includes_lists_the_names_the_provider_does_not_list() {
    let flat = flat_with_include(&["web", "gone", "also-gone", "gone"]);
    let providers = BTreeMap::from([("search".to_owned(), listed("search", &["web", "docs"]))]);
    assert_eq!(
        unknown_includes(&flat, &providers),
        BTreeMap::from([("search".to_owned(), strs(&["also-gone", "gone"]))])
    );
}

#[test]
fn unknown_includes_is_empty_when_every_name_is_listed() {
    let flat = flat_with_include(&["web"]);
    let providers = BTreeMap::from([("search".to_owned(), listed("search", &["web", "docs"]))]);
    assert!(unknown_includes(&flat, &providers).is_empty());
}

#[test]
fn unknown_includes_says_nothing_of_a_provider_that_lists_every_tool_or_is_not_read() {
    let flat = flat_with_include(&["web"]);
    let every = BTreeMap::from([("search".to_owned(), listed("search", &[]))]);
    assert!(unknown_includes(&flat, &every).is_empty());
    assert!(unknown_includes(&flat, &BTreeMap::new()).is_empty());
}
