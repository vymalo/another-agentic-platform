//! The access tier ceiling of an agent folder (`harness.adam.maxAccessTier`), the uploads limit
//! (`harness.adam.uploadsInlineMaxBytes`) and the model profile a `ModelEndpoint` gives (`spec.reasoning.<alias>.wire`,
//! `MODEL_ALIASES_FILE`, adam-rs ADR 0063). What each becomes, on which role, and what is refused. The parity with the chart is
//! `parity.rs` (`coder-uploads`, `coder-model-profiles`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use aap_api::{AccessTierCap, ModelEndpoint};
use aap_domain::Externals;
use aap_domain::contract::{self, env};
use aap_ports::{EnvValue, Workload};
use common::{assert_issue, issues, issues_with, must_resolve, must_resolve_with, remove, set};
use serde_json::{Value, json};

fn lit(w: &Workload, name: &str) -> Option<String> {
    w.container
        .env
        .iter()
        .find(|e| e.name == name)
        .map(|e| match &e.value {
            EnvValue::Literal(v) => v.clone(),
            other => panic!("{name} is not a literal: {other:?}"),
        })
}

fn workload<'a>(r: &'a aap_domain::ResolvedAgent, name: &str) -> &'a Workload {
    r.runtime
        .workloads
        .iter()
        .find(|w| w.name == name)
        .unwrap_or_else(|| panic!("no workload {name}"))
}

fn split(s: &mut Value, _: &mut Value) {
    set(s, "/spec/scaling/topology", json!("split"));
}

// ---------------------------------------------------------------------------------------------------- the access tier

#[test]
fn a_folder_agent_with_no_tier_sets_no_variable_and_one_with_a_tier_sets_it_on_every_role() {
    let none = must_resolve("chat", |_, _| {});
    assert!(lit(workload(&none, "chat"), env::MAX_ACCESS_TIER).is_none());
    let r = must_resolve("chat", |s, c| {
        split(s, c);
        set(c, "/spec/harness/adam/maxAccessTier", json!("plan"));
    });
    for name in ["chat", "chat-front"] {
        assert_eq!(
            lit(workload(&r, name), env::MAX_ACCESS_TIER).as_deref(),
            Some("plan"),
            "{name}"
        );
    }
    // The default, said out loud, is written (a person's `auto` is what they read in the pod).
    let auto = must_resolve("chat", |_, c| {
        set(c, "/spec/harness/adam/maxAccessTier", json!("auto"))
    });
    assert_eq!(
        lit(workload(&auto, "chat"), env::MAX_ACCESS_TIER).as_deref(),
        Some("auto")
    );
}

#[test]
fn the_ceiling_of_the_operator_holds_a_folder_agent_as_it_holds_the_coder() {
    let ceiling = Externals::default().with_max_access_tier(AccessTierCap::Edits);
    let found = issues_with("chat", &ceiling, |_, c| {
        set(c, "/spec/harness/adam/maxAccessTier", json!("auto"))
    });
    assert_issue(
        &found,
        "spec.harness.adam.maxAccessTier",
        "above the ceiling",
    );
    // With no tier asked, a ceiling below `auto` is the tier of the pods.
    let r = must_resolve_with("chat", &ceiling, |_, _| {});
    assert_eq!(
        lit(workload(&r, "chat"), env::MAX_ACCESS_TIER).as_deref(),
        Some("edits")
    );
}

// -------------------------------------------------------------------------------------------------------------- uploads

#[test]
fn the_uploads_limit_is_the_variable_on_every_role_of_both_binaries_and_absent_when_unset() {
    for example in ["chat", "coder"] {
        let none = must_resolve(example, |_, _| {});
        for w in &none.runtime.workloads {
            assert!(lit(w, env::UPLOADS_INLINE_MAX_BYTES).is_none(), "{example}");
        }
    }
    let r = must_resolve("chat", |s, c| {
        split(s, c);
        set(
            c,
            "/spec/harness/adam/uploadsInlineMaxBytes",
            json!(1_048_576),
        );
    });
    for name in ["chat", "chat-front"] {
        assert_eq!(
            lit(workload(&r, name), env::UPLOADS_INLINE_MAX_BYTES).as_deref(),
            Some("1048576"),
            "{name}"
        );
    }
    let coder = must_resolve("coder", |_, c| {
        set(
            c,
            "/spec/harness/adam/uploadsInlineMaxBytes",
            json!(268_435_456),
        )
    });
    assert_eq!(
        lit(workload(&coder, "coder"), env::UPLOADS_INLINE_MAX_BYTES).as_deref(),
        Some("268435456")
    );
}

#[test]
fn an_uploads_limit_outside_adams_bounds_is_refused_naming_the_field() {
    for n in [0_i64, -1, 268_435_457] {
        let found = issues("chat", |_, c| {
            set(c, "/spec/harness/adam/uploadsInlineMaxBytes", json!(n))
        });
        assert_issue(
            &found,
            "spec.harness.adam.uploadsInlineMaxBytes",
            "1 to 268435456",
        );
    }
}

#[test]
fn extra_env_may_name_neither_variable() {
    for name in [
        env::UPLOADS_INLINE_MAX_BYTES,
        env::MODEL_ALIASES_FILE,
        env::MAX_ACCESS_TIER,
    ] {
        assert!(env::OPERATOR_SET.contains(&name), "{name}");
    }
}

// ----------------------------------------------------------------------------------------------------- model profiles

fn gateway(config: &Value, reasoning: Value) -> ModelEndpoint {
    serde_json::from_value(json!({
        "apiVersion": "agents.vymalo.com/v1alpha1", "kind": "ModelEndpoint",
        "metadata": {"name": "gateway", "namespace": "another-agentic-system"},
        "spec": {
            "title": "Gateway",
            "baseUrl": config["spec"]["model"]["baseUrl"],
            "apiKeySecretRef": config["spec"]["model"]["apiKeySecretRef"],
            "reasoning": reasoning,
        },
    }))
    .unwrap()
}

fn by_endpoint(c: &mut Value) {
    remove(c, "/spec/model/baseUrl");
    remove(c, "/spec/model/apiKeySecretRef");
    set(c, "/spec/model/endpointRef", json!({ "name": "gateway" }));
}

fn externals(reasoning: Value) -> Externals {
    let (_, config) = common::example("chat");
    Externals::default().with_model_endpoint(gateway(&config, reasoning))
}

fn profile_file(r: &aap_domain::ResolvedAgent) -> Option<Value> {
    r.runtime
        .file_sets
        .iter()
        .find_map(|f| f.files.get(contract::MODEL_PROFILES_FILE_NAME))
        .map(|t| serde_json::from_str(t).unwrap())
}

#[test]
fn a_wire_makes_a_profile_file_the_agent_reads_and_the_agents_level_is_its_own() {
    let ext = externals(
        json!({ "chat-model": { "efforts": ["high", "low", "none"], "wire": "reasoning_effort" } }),
    );
    let r = must_resolve_with("chat", &ext, |_, c| {
        by_endpoint(c);
        set(c, "/spec/model/reasoningEffort", json!("low"));
    });
    assert_eq!(
        profile_file(&r).unwrap(),
        json!({ "profiles": { "chat-model": {
            "reasoningEfforts": ["none", "low", "high"],
            "reasoningWire": "reasoning_effort",
            "reasoningEffort": "low",
        } } })
    );
    let w = workload(&r, "chat");
    assert_eq!(
        lit(w, env::MODEL_ALIASES_FILE).as_deref(),
        Some("/etc/adam/model-profiles.json")
    );
    let mount = w
        .container
        .mounts
        .iter()
        .find(|m| m.path == contract::MODEL_PROFILES_FILE)
        .expect("the file is mounted");
    assert!(mount.read_only);
    assert_eq!(mount.sub_path.as_deref(), Some("model-profiles.json"));
    // No level picked: the profile lists the levels and picks none.
    let free = must_resolve_with("chat", &ext, |_, c| by_endpoint(c));
    let file = profile_file(&free).unwrap();
    assert!(
        file["profiles"]["chat-model"]
            .get("reasoningEffort")
            .is_none()
    );
}

#[test]
fn the_profile_reaches_the_workers_of_split_and_never_the_front() {
    let ext =
        externals(json!({ "chat-model": { "efforts": ["low"], "wire": "reasoning_object" } }));
    let r = must_resolve_with("chat", &ext, |s, c| {
        split(s, c);
        by_endpoint(c);
    });
    assert!(lit(workload(&r, "chat"), env::MODEL_ALIASES_FILE).is_some());
    let front = workload(&r, "chat-front");
    assert!(lit(front, env::MODEL_ALIASES_FILE).is_none());
    assert!(
        front
            .volumes
            .iter()
            .all(|v| v.name != contract::MODEL_PROFILES_VOLUME)
    );
}

#[test]
fn levels_with_no_wire_and_an_inline_model_write_no_profile() {
    let levels = externals(json!({ "chat-model": { "efforts": ["low"] } }));
    let r = must_resolve_with("chat", &levels, |_, c| by_endpoint(c));
    assert!(profile_file(&r).is_none());
    assert!(lit(workload(&r, "chat"), env::MODEL_ALIASES_FILE).is_none());
    let inline = must_resolve("chat", |_, _| {});
    assert!(profile_file(&inline).is_none());
}

#[test]
fn a_thinking_budget_profile_carries_its_budgets_and_a_change_is_a_new_digest() {
    let reasoning = |n: u32| {
        json!({ "chat-model": {
            "efforts": ["low", "high"], "wire": "thinking_budget",
            "budgets": { "low": 1024, "high": n },
        } })
    };
    let a = must_resolve_with("chat", &externals(reasoning(8192)), |_, c| by_endpoint(c));
    assert_eq!(
        profile_file(&a).unwrap()["profiles"]["chat-model"]["reasoningBudgets"],
        json!({ "low": 1024, "high": 8192 })
    );
    let b = must_resolve_with("chat", &externals(reasoning(16384)), |_, c| by_endpoint(c));
    assert_ne!(a.digest, b.digest, "a new budget is a rollout");
    let set_of = |r: &aap_domain::ResolvedAgent| {
        r.runtime
            .file_sets
            .iter()
            .find(|f| f.files.contains_key(contract::MODEL_PROFILES_FILE_NAME))
            .map(|f| (f.name.clone(), f.immutable))
            .unwrap()
    };
    assert_ne!(set_of(&a).0, set_of(&b).0, "content-named");
    assert!(set_of(&a).1);
}

#[test]
fn an_agents_level_needs_a_wire_on_the_endpoint() {
    let ext = externals(json!({ "chat-model": { "efforts": ["low"] } }));
    let found = issues_with("chat", &ext, |_, c| {
        by_endpoint(c);
        set(c, "/spec/model/reasoningEffort", json!("low"));
    });
    assert_issue(&found, "spec.model.reasoningEffort", "no wire");
}

#[test]
fn adams_rules_for_a_profile_are_the_endpoints() {
    let cases = [
        (
            json!({ "m": { "efforts": [], "wire": "reasoning_effort" } }),
            "m].wire",
            "at least one level",
        ),
        (
            json!({ "m": { "efforts": ["none", "low"], "wire": "thinking_budget", "budgets": { "low": 5 } } }),
            "m].efforts",
            "no disabled form",
        ),
        (
            json!({ "m": { "efforts": ["low", "high"], "wire": "thinking_budget", "budgets": { "low": 5 } } }),
            "m].budgets",
            "high is a level but has no budget",
        ),
        (
            json!({ "m": { "efforts": ["low"], "wire": "thinking_budget", "budgets": { "low": 5, "max": 9 } } }),
            "m].budgets",
            "max is not one of the levels",
        ),
        (
            json!({ "m": { "efforts": ["low"], "wire": "reasoning_effort", "budgets": { "low": 5 } } }),
            "m].budgets",
            "need the thinking_budget wire",
        ),
    ];
    for (reasoning, field, message) in cases {
        let (_, config) = common::example("chat");
        let object = gateway(&config, reasoning);
        let found = aap_domain::validate_endpoint(&object).expect_err(message);
        assert_issue(&found, field, message);
    }
}

#[test]
fn model_aliases_file_is_the_agents_own_variable_until_the_operator_writes_a_profile() {
    // No wire on the endpoint (or no endpoint): the operator writes no file, so the agent's own file is its own to name.
    let r = must_resolve("chat", |_, c| {
        set(
            c,
            "/spec/extraEnv/MODEL_ALIASES_FILE",
            json!("/etc/adam/agent/model-profiles.json"),
        )
    });
    let w = &workload(&r, "chat").container;
    let named: Vec<_> = w
        .env
        .iter()
        .filter(|e| e.name == env::MODEL_ALIASES_FILE)
        .collect();
    assert_eq!(named.len(), 1, "{named:?}");
    assert!(
        matches!(&named[0].value, EnvValue::Literal(v) if v == "/etc/adam/agent/model-profiles.json"),
        "{named:?}"
    );
    // With a wire the operator owns it, and a second writer is refused.
    let ext = externals(
        json!({ "chat-model": { "efforts": ["high", "low", "none"], "wire": "reasoning_effort" } }),
    );
    let found = issues_with("chat", &ext, |_, c| {
        by_endpoint(c);
        set(
            c,
            "/spec/extraEnv/MODEL_ALIASES_FILE",
            json!("/etc/adam/agent/model-profiles.json"),
        );
    });
    assert_issue(
        &found,
        "spec.extraEnv.MODEL_ALIASES_FILE",
        "the operator sets this variable itself",
    );
}
