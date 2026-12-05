//! The settings of adam that an `AgentConfig` says in typed fields (#72): `MAX_PARALLEL_TOOL_CALLS`, `SESSION_*`,
//! `MODEL_PROMPT_CACHE_KEY`, `MODEL_INPUT_MODALITIES`, `LANGUAGE_SERVERS`, and the sign-in of `model.auth: device`.
//! What each becomes, on which role, and what is refused. The parity with the chart is `parity.rs` (`coder-worker-settings`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use aap_domain::contract::env::{self, FILE_OWNED, OPERATOR_SET};
use aap_ports::{EnvValue, Workload};
use common::{assert_issue, issues, must_resolve, remove, set};
use serde_json::{Value, json};

fn value<'a>(w: &'a Workload, name: &str) -> Option<&'a EnvValue> {
    w.container
        .env
        .iter()
        .find(|e| e.name == name)
        .map(|e| &e.value)
}

fn lit(w: &Workload, name: &str) -> Option<String> {
    match value(w, name) {
        Some(EnvValue::Literal(v)) => Some(v.clone()),
        Some(other) => panic!("{name} is not a literal of {}: {other:?}", w.name),
        None => None,
    }
}

fn workload<'a>(r: &'a aap_domain::ResolvedAgent, name: &str) -> &'a Workload {
    r.runtime
        .workloads
        .iter()
        .find(|w| w.name == name)
        .unwrap_or_else(|| panic!("no workload {name}"))
}

fn adam_yaml(r: &aap_domain::ResolvedAgent) -> Option<&str> {
    r.runtime
        .file_sets
        .iter()
        .find_map(|f| f.files.get("adam.yaml"))
        .map(String::as_str)
}

fn split(s: &mut Value, _: &mut Value) {
    set(s, "/spec/scaling/topology", json!("split"));
}

const SETTINGS: [&str; 7] = [
    env::MAX_PARALLEL_TOOL_CALLS,
    env::SESSION_MAX_OPEN,
    env::SESSION_MAX_WORKING,
    env::SESSION_MAX_ROUNDS,
    env::SESSION_IDLE_DAYS,
    env::MODEL_PROMPT_CACHE_KEY,
    env::MODEL_INPUT_MODALITIES,
];

fn all_settings(c: &mut Value) {
    set(c, "/spec/harness/adam/maxParallelToolCalls", json!(6));
    set(
        c,
        "/spec/harness/adam/sessions",
        json!({ "maxOpen": 20, "maxWorking": 5, "maxRounds": 30, "idleDays": 14 }),
    );
    set(c, "/spec/model/promptCacheKey", json!("conversation"));
    set(c, "/spec/model/inputModalities", json!(["text", "image"]));
}

// ----------------------------------------------------------------------------------------------- what each becomes

#[test]
fn a_config_that_sets_none_of_them_sets_none_of_the_variables() {
    for example in ["coder", "chat"] {
        let r = must_resolve(example, |_, _| {});
        for w in &r.runtime.workloads {
            for name in SETTINGS.into_iter().chain([env::LANGUAGE_SERVERS]) {
                assert!(value(w, name).is_none(), "{example}: {name} is set");
            }
        }
    }
}

#[test]
fn each_setting_is_the_variable_adam_reads() {
    let r = must_resolve("coder", |_, c| {
        all_settings(c);
        set(c, "/spec/harness/adam/coder/languageServers", json!(false));
    });
    let w = workload(&r, "coder");
    for (name, expected) in [
        (env::MAX_PARALLEL_TOOL_CALLS, "6"),
        (env::SESSION_MAX_OPEN, "20"),
        (env::SESSION_MAX_WORKING, "5"),
        (env::SESSION_MAX_ROUNDS, "30"),
        (env::SESSION_IDLE_DAYS, "14"),
        (env::MODEL_PROMPT_CACHE_KEY, "conversation"),
        (env::MODEL_INPUT_MODALITIES, "text,image"),
        (env::LANGUAGE_SERVERS, "off"),
    ] {
        assert_eq!(lit(w, name).as_deref(), Some(expected), "{name}");
    }
    // `true` is `on`: it is written, not left to the default, so a person's `true` is what they read in the pod.
    let on = must_resolve("coder", |_, c| {
        set(c, "/spec/harness/adam/coder/languageServers", json!(true))
    });
    assert_eq!(
        lit(workload(&on, "coder"), env::LANGUAGE_SERVERS).as_deref(),
        Some("on")
    );
}

#[test]
fn a_setting_alone_is_alone() {
    let r = must_resolve("chat", |_, c| {
        set(c, "/spec/harness/adam/sessions", json!({ "idleDays": 3 }))
    });
    let w = workload(&r, "chat");
    assert_eq!(lit(w, env::SESSION_IDLE_DAYS).as_deref(), Some("3"));
    for name in [
        env::SESSION_MAX_OPEN,
        env::SESSION_MAX_WORKING,
        env::SESSION_MAX_ROUNDS,
    ] {
        assert!(value(w, name).is_none(), "{name}");
    }
}

#[test]
fn the_modalities_are_one_of_the_two_words_adam_documents_whatever_the_order_typed() {
    for (typed, written) in [
        (json!(["text"]), "text"),
        (json!(["text", "image"]), "text,image"),
        (json!(["image", "text"]), "text,image"),
    ] {
        let r = must_resolve("chat", |_, c| {
            set(c, "/spec/model/inputModalities", typed.clone())
        });
        assert_eq!(
            lit(workload(&r, "chat"), env::MODEL_INPUT_MODALITIES).as_deref(),
            Some(written)
        );
    }
    // the order a person typed does not roll the pods
    let a = must_resolve("chat", |_, c| {
        set(c, "/spec/model/inputModalities", json!(["image", "text"]))
    });
    let b = must_resolve("chat", |_, c| {
        set(c, "/spec/model/inputModalities", json!(["text", "image"]))
    });
    assert_eq!(a.digest, b.digest);
}

#[test]
fn the_limits_reach_every_role_and_the_model_settings_the_workers_alone() {
    let r = must_resolve("chat", |s, c| {
        split(s, c);
        all_settings(c);
    });
    let (worker, front) = (workload(&r, "chat"), workload(&r, "chat-front"));
    // `MAX_PARALLEL_TOOL_CALLS` and `SESSION_*` are read by every role: a control plane holds a person's start to them.
    for name in [
        env::MAX_PARALLEL_TOOL_CALLS,
        env::SESSION_MAX_OPEN,
        env::SESSION_MAX_WORKING,
        env::SESSION_MAX_ROUNDS,
        env::SESSION_IDLE_DAYS,
    ] {
        assert_eq!(
            lit(worker, name),
            lit(front, name),
            "{name} is the same on both"
        );
        assert!(lit(front, name).is_some(), "{name}");
    }
    // the model is the worker's alone: a control plane reads nothing of it
    for name in [env::MODEL_PROMPT_CACHE_KEY, env::MODEL_INPUT_MODALITIES] {
        assert!(lit(worker, name).is_some(), "{name}");
        assert!(value(front, name).is_none(), "{name} on the front");
    }
}

#[test]
fn language_servers_are_the_coders_alone_and_the_workers_of_it() {
    let r = must_resolve("coder", |s, c| {
        split(s, c);
        set(
            c,
            "/spec/harness/adam/coder/workspacePlacement",
            json!("isolated"),
        );
        set(c, "/spec/harness/adam/coder/languageServers", json!(true));
    });
    assert_eq!(
        lit(workload(&r, "coder"), env::LANGUAGE_SERVERS).as_deref(),
        Some("on")
    );
    assert!(value(workload(&r, "coder-front"), env::LANGUAGE_SERVERS).is_none());
}

#[test]
fn a_folder_agent_has_no_coder_block_so_no_language_servers() {
    let found = issues("chat", |_, c| {
        set(
            c,
            "/spec/harness/adam/coder",
            json!({ "languageServers": true, "github": { "token": { "secretRef": { "name": "s", "key": "k" } } } }),
        )
    });
    assert_issue(&found, "spec.harness.adam", "no coder block");
}

#[test]
fn a_changed_setting_is_a_new_digest() {
    let base = must_resolve("chat", |_, _| {});
    let with = must_resolve("chat", |_, c| all_settings(c));
    let other = must_resolve("chat", |_, c| {
        all_settings(c);
        set(c, "/spec/harness/adam/maxParallelToolCalls", json!(7));
    });
    assert_ne!(base.digest, with.digest);
    assert_ne!(with.digest, other.digest);
}

// ------------------------------------------------------------------------------------------------ the device sign-in

fn device(c: &mut Value) {
    set(c, "/spec/model/auth", json!("device"));
    remove(c, "/spec/model/apiKeySecretRef");
    set(
        c,
        "/spec/model/oauth",
        json!({ "issuer": "https://id.example.com", "clientId": "adam-tools" }),
    );
}

#[test]
fn a_device_agent_holds_no_key_and_its_sign_in_is_keys_of_adam_yaml_never_variables() {
    let r = must_resolve("chat", |_, c| device(c));
    for w in &r.runtime.workloads {
        assert!(
            value(w, env::MODEL_API_KEY).is_none(),
            "no key for a device sign-in"
        );
        for name in [
            env::MODEL_AUTH,
            env::MODEL_OAUTH_ISSUER,
            env::MODEL_OAUTH_CLIENT_ID,
            env::MODEL_OAUTH_SCOPE,
        ] {
            assert!(value(w, name).is_none(), "{name} is a key of the file");
        }
    }
    let text = adam_yaml(&r).expect("an adam.yaml file set");
    assert!(
        text.ends_with(
            "model:\n  auth: device\n  oauth:\n    issuer: \"https://id.example.com\"\n    client_id: \"adam-tools\"\n"
        ),
        "{text}"
    );
    // with a scope and a wire, in the order adam documents them: auth, wire, oauth
    let r = must_resolve("chat", |_, c| {
        device(c);
        set(
            c,
            "/spec/model/oauth/scope",
            json!("offline_access models.read"),
        );
        set(c, "/spec/model/wire", json!("chat"));
    });
    let text = adam_yaml(&r).unwrap();
    assert!(
        text.ends_with(
            "model:\n  auth: device\n  wire: chat\n  oauth:\n    issuer: \"https://id.example.com\"\n    client_id: \"adam-tools\"\n    scope: \"offline_access models.read\"\n"
        ),
        "{text}"
    );
}

#[test]
fn nothing_in_a_device_agents_objects_is_a_secret() {
    let r = must_resolve("chat", |_, c| device(c));
    let text = adam_yaml(&r).unwrap().to_lowercase();
    // the file's own header says every secret stays a variable: the settings are what follows
    let text = text.split_once("model:").unwrap().1.to_owned();
    for word in ["secret", "password", "token", "private", "${"] {
        assert!(!text.contains(word), "adam.yaml has {word:?}: {text}");
    }
    // the only Secret references of the pods are the ledger's and the service's own token: never a model credential
    for w in &r.runtime.workloads {
        for e in &w.container.env {
            if matches!(e.value, EnvValue::Secret(_)) {
                assert!(
                    e.name == env::DATABASE_URL || e.name == env::A2A_BEARER_TOKENS,
                    "{} is a secret of the device agent",
                    e.name
                );
            }
        }
    }
}

#[test]
fn a_free_text_sign_in_is_written_as_quoted_strings() {
    let r = must_resolve("chat", |_, c| {
        device(c);
        set(c, "/spec/model/oauth/clientId", json!("a:b#c\"d\\e"));
    });
    let text = adam_yaml(&r).unwrap();
    assert!(text.contains(r#"    client_id: "a:b#c\"d\\e""#), "{text}");
}

#[test]
fn a_loopback_issuer_may_be_plain_http_and_another_may_not() {
    for issuer in ["http://127.0.0.1:8080", "http://localhost:9000/realms/x"] {
        must_resolve("chat", |_, c| {
            device(c);
            set(c, "/spec/model/oauth/issuer", json!(issuer));
        });
    }
    for (issuer, why) in [
        (
            "http://id.example.com",
            "plain http is for a loopback address only",
        ),
        ("id.example.com", "not an http or https URL"),
        ("https://user:pw@id.example.com", "user name or password"),
    ] {
        let found = issues("chat", |_, c| {
            device(c);
            set(c, "/spec/model/oauth/issuer", json!(issuer));
        });
        assert_issue(&found, "spec.model.oauth.issuer", why);
        // the refusal never quotes a password
        assert!(
            found.iter().all(|i| !i.message.contains("pw@")),
            "{found:?}"
        );
    }
}

#[test]
fn the_mode_and_its_sign_in_must_agree() {
    let found = issues("chat", |_, c| set(c, "/spec/model/auth", json!("device")));
    assert_issue(
        &found,
        "spec.model.oauth",
        "needs the issuer and the public client",
    );
    assert_issue(
        &found,
        "spec.model.apiKeySecretRef",
        "a key beside model.auth device",
    );
    let found = issues("chat", |_, c| {
        set(
            c,
            "/spec/model/oauth",
            json!({ "issuer": "https://id.example.com", "clientId": "x" }),
        )
    });
    assert_issue(&found, "spec.model.oauth", "goes with model.auth device");
    let found = issues("chat", |_, c| {
        device(c);
        set(
            c,
            "/spec/model/apiKeySecretRef",
            json!({ "name": "s", "key": "k" }),
        );
    });
    assert_issue(
        &found,
        "spec.model.apiKeySecretRef",
        "a key beside model.auth device",
    );
    for (field, change) in [
        ("clientId", json!("has a space")),
        ("clientId", json!("")),
        ("scope", json!("two  spaces")),
        ("scope", json!("")),
    ] {
        let found = issues("chat", |_, c| {
            device(c);
            set(c, &format!("/spec/model/oauth/{field}"), change.clone());
        });
        assert_issue(&found, &format!("spec.model.oauth.{field}"), "");
    }
}

// ------------------------------------------------------------------------------------------------------- refusals

#[test]
fn a_value_adam_would_exit_78_on_is_refused_with_its_field() {
    for (pointer, bad) in [
        ("/spec/harness/adam/maxParallelToolCalls", json!(0)),
        ("/spec/harness/adam/maxParallelToolCalls", json!(33)),
        ("/spec/harness/adam/sessions/maxOpen", json!(101)),
        ("/spec/harness/adam/sessions/maxOpen", json!(0)),
        ("/spec/harness/adam/sessions/maxWorking", json!(33)),
        ("/spec/harness/adam/sessions/maxRounds", json!(1)),
        ("/spec/harness/adam/sessions/maxRounds", json!(201)),
        ("/spec/harness/adam/sessions/idleDays", json!(0)),
        ("/spec/harness/adam/sessions/idleDays", json!(366)),
    ] {
        let found = issues("chat", |_, c| set(c, pointer, bad.clone()));
        let field = pointer.trim_start_matches('/').replace('/', ".");
        assert_issue(&found, &field, "a whole number from");
    }
}

#[test]
fn working_sessions_may_not_exceed_open_ones() {
    let found = issues("chat", |_, c| {
        set(
            c,
            "/spec/harness/adam/sessions",
            json!({ "maxOpen": 3, "maxWorking": 4 }),
        )
    });
    assert_issue(&found, "sessions.maxWorking", "more than maxOpen (3)");
    // `maxOpen` unset is adam's 16
    let found = issues("chat", |_, c| {
        set(
            c,
            "/spec/harness/adam/sessions",
            json!({ "maxWorking": 17 }),
        )
    });
    assert_issue(&found, "sessions.maxWorking", "maxOpen (16, its default)");
    must_resolve("chat", |_, c| {
        set(
            c,
            "/spec/harness/adam/sessions",
            json!({ "maxWorking": 16 }),
        )
    });
    // a bound that is wrong is its own issue and not also a conflict
    let found = issues("chat", |_, c| {
        set(
            c,
            "/spec/harness/adam/sessions",
            json!({ "maxOpen": 200, "maxWorking": 150 }),
        )
    });
    assert!(
        found
            .iter()
            .all(|i| !i.message.contains("more than maxOpen")),
        "{found:?}"
    );
}

#[test]
fn the_modalities_name_text_once_each() {
    let found = issues("chat", |_, c| {
        set(c, "/spec/model/inputModalities", json!(["image"]))
    });
    assert_issue(&found, "spec.model.inputModalities", "includes text");
    let found = issues("chat", |_, c| {
        set(c, "/spec/model/inputModalities", json!(["text", "text"]))
    });
    assert_issue(
        &found,
        "spec.model.inputModalities",
        "names a modality twice",
    );
}

#[test]
fn extra_env_may_not_set_what_a_field_does() {
    for name in SETTINGS.into_iter().chain([env::LANGUAGE_SERVERS]).chain([
        env::MODEL_OAUTH_ISSUER,
        env::MODEL_OAUTH_CLIENT_ID,
        env::MODEL_OAUTH_SCOPE,
    ]) {
        let found = issues("coder", |_, c| {
            set(c, &format!("/spec/extraEnv/{name}"), json!("1"))
        });
        assert_issue(&found, &format!("spec.extraEnv.{name}"), "");
    }
}

#[test]
fn the_contract_lists_what_it_sets_and_what_the_file_owns() {
    for name in SETTINGS.into_iter().chain([env::LANGUAGE_SERVERS]) {
        assert!(OPERATOR_SET.contains(&name), "{name}");
        assert!(!FILE_OWNED.contains(&name), "{name}");
    }
    for name in [
        env::MODEL_OAUTH_ISSUER,
        env::MODEL_OAUTH_CLIENT_ID,
        env::MODEL_OAUTH_SCOPE,
    ] {
        assert!(FILE_OWNED.contains(&name), "{name}");
        assert!(
            !OPERATOR_SET.contains(&name),
            "{name}: the operator sets it in the file"
        );
    }
}
