//! The document against the Rust types, member by member.
//!
//! The answer tests of the parent file only see what their session happens to fill, so a member that is set only by some
//! deployments (`maxAgentsPerOwner`) went undescribed. Here each type is filled whole, with struct literals that do not use
//! `..`, so a new field does not compile until it is given a value. The members it serialises are then held equal to the
//! members of its schema, at every depth the schema describes. A second, bare value of the same type checks what is required.
//!
//! An object schema with no `properties` is open on purpose (the custom resources' own members): the walk stops there.
//!
//! The answers built from private view types (`AgentSummary`, `AgentDetail`, `RevisionDetail`, the lists and their rows), and `Me`,
//! `SecretKeys`, `AgentEvent` and `Problem`, cannot be filled with a literal from here. They are real answers of a router
//! whose store is seeded so that every member is there: a new member that is always serialised shows up in one of them. A
//! member that is skipped when empty, and that no sample here fills, is only seen once the schema names it.

use std::collections::{BTreeMap, BTreeSet};

use aap_api::{
    AgentConfigStatus, AgentRevisionStatus, AgentServiceStatus, GitAuthor, ProbeStatus,
    RevisionHarness, RevisionResolved, RevisionSource, SecretEnv, SecretKeyRef, Security,
    SharedStatus,
};
use aap_forms::{
    A2aDefaults, A2aEnvForm, A2aPushForm, A2aSettings, AgentForm, AgentKindForm, AgentRouteForm,
    AgentView, BaseUrlForm, CardSigningForm, CoderDefaults, CoderDeployment, CoderSettings,
    Defaults, Deployment, EnvironmentForm, FolderDefaults, FolderSettings, FormError,
    GithubAppForm, HeaderForm, ModelChoice, ModelEndpointForm, OauthForm, PolicyForm,
    ReferencesForm, SecretPick, SecurityProfileForm, SessionsForm, ToolServerForm,
    ToolUniverseForm, UniverseServerForm, WhenForm,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use aap_platform_api::MAX_BODY_BYTES;
use aap_ports::testkit::{Foreign, event_seed, sample_revision};
use aap_ports::{AgentObjects, Kind};

use super::{checked_in, mistakes, schema_named};
use crate::common::*;

/// The walk of one schema beside every value that stands where it does. It does not enter a `$ref` to a schema of
/// `proven`: another test walks that one whole, from its type.
fn walk(
    doc: &Value,
    proven: &[&str],
    schema: &Value,
    values: &[&Value],
    at: &str,
    errors: &mut BTreeSet<String>,
) {
    if let Some(r) = schema.get("$ref").and_then(Value::as_str) {
        if proven.contains(&r.rsplit('/').next().unwrap()) {
            return;
        }
        let target = doc.pointer(r.strip_prefix('#').unwrap()).unwrap();
        return walk(doc, proven, target, values, at, errors);
    }
    let values: Vec<&Value> = values.iter().copied().filter(|v| !v.is_null()).collect();
    let properties = schema.get("properties").and_then(Value::as_object);
    let items = schema.get("items");
    let others = schema.get("additionalProperties").filter(|s| s.is_object());
    let branches = schema.get("oneOf").or_else(|| schema.get("anyOf"));
    let all = schema.get("allOf").filter(|_| properties.is_none());
    if values.is_empty() {
        if properties.is_some()
            || items.is_some()
            || others.is_some()
            || branches.is_some()
            || all.is_some()
        {
            errors.insert(format!("{at}: no sample fills it"));
        }
        return;
    }
    if let Some(all) = all.and_then(Value::as_array) {
        for s in all {
            walk(doc, proven, s, &values, at, errors);
        }
    }
    if let Some(branches) = branches.and_then(Value::as_array) {
        walk_branches(doc, proven, branches, &values, at, errors);
    }
    if let Some(properties) = properties {
        let serialised: BTreeSet<&String> = values
            .iter()
            .filter_map(|v| v.as_object())
            .flat_map(serde_json::Map::keys)
            .collect();
        for key in &serialised {
            if !properties.contains_key(*key) {
                errors.insert(format!("{at}.{key}: serialised, not in the schema"));
            }
        }
        for (key, sub) in properties {
            if serialised.contains(key) {
                let held: Vec<&Value> = values.iter().filter_map(|v| v.get(key)).collect();
                walk(doc, proven, sub, &held, &format!("{at}.{key}"), errors);
            } else {
                errors.insert(format!(
                    "{at}.{key}: in the schema, no sample serialises it"
                ));
            }
        }
    }
    if let Some(items) = items {
        let held: Vec<&Value> = values
            .iter()
            .filter_map(|v| v.as_array())
            .flatten()
            .collect();
        walk(doc, proven, items, &held, &format!("{at}[]"), errors);
    }
    if let Some(others) = others {
        let held: Vec<&Value> = values
            .iter()
            .filter_map(|v| v.as_object())
            .flat_map(serde_json::Map::values)
            .collect();
        walk(doc, proven, others, &held, &format!("{at}.*"), errors);
    }
}

/// Each value goes to the branch its constants allow and that knows most of its members. A branch with none is an error.
fn walk_branches(
    doc: &Value,
    proven: &[&str],
    branches: &[Value],
    values: &[&Value],
    at: &str,
    errors: &mut BTreeSet<String>,
) {
    // Each branch as written and as resolved: the walk goes on as written, so that a `proven` one is not entered.
    let (written, resolved): (Vec<&Value>, Vec<&Value>) = branches
        .iter()
        .map(|b| match b.get("$ref").and_then(Value::as_str) {
            Some(r) => (b, doc.pointer(r.strip_prefix('#').unwrap()).unwrap()),
            None => (b, b),
        })
        .filter(|(_, b)| b.get("type") != Some(&json!("null")))
        .unzip();
    let mut taken: Vec<Vec<&Value>> = vec![Vec::new(); resolved.len()];
    for value in values {
        let score = |branch: &Value| -> Option<usize> {
            let properties = branch.get("properties").and_then(Value::as_object)?;
            let map = value.as_object()?;
            let consts_hold = properties
                .iter()
                .all(|(k, s)| s.get("const").is_none_or(|c| map.get(k) == Some(c)));
            consts_hold.then(|| map.keys().filter(|k| properties.contains_key(*k)).count())
        };
        let best = (0..resolved.len()).max_by_key(|i| score(resolved[*i]));
        match best {
            Some(i) => taken[i].push(value),
            None => {
                errors.insert(format!("{at}: no branch for {value}"));
            }
        }
    }
    for (i, (branch, held)) in written.iter().zip(&taken).enumerate() {
        walk(doc, proven, branch, held, &format!("{at}<{i}>"), errors);
    }
}

/// The differences between `name`'s schema and these values: members (the `full` ones), then types and required members
/// (all of them).
fn differences(doc: &Value, name: &str, full: &[Value], bare: &[Value]) -> BTreeSet<String> {
    differences_but(doc, &[], name, full, bare)
}

/// [`differences`], not entering the schemas of `proven`.
fn differences_but(
    doc: &Value,
    proven: &[&str],
    name: &str,
    full: &[Value],
    bare: &[Value],
) -> BTreeSet<String> {
    let schema = schema_named(name);
    let mut errors = BTreeSet::new();
    let held: Vec<&Value> = full.iter().collect();
    walk(doc, proven, &schema, &held, name, &mut errors);
    for value in full.iter().chain(bare) {
        for mistake in mistakes(doc, &schema, value) {
            errors.insert(format!("{name} {mistake}"));
        }
    }
    errors
}

fn to_json(value: impl Serialize) -> Value {
    serde_json::to_value(value).unwrap()
}

/// A value of a type the schema leaves open, or of one this crate does not name.
fn from<T: DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap()
}

fn text(s: &str) -> String {
    s.to_owned()
}

fn pick() -> SecretPick {
    SecretPick::new("agent-secrets", "KEY")
}

fn key_ref() -> SecretKeyRef {
    SecretKeyRef {
        name: text("agent-secrets"),
        key: text("KEY"),
    }
}

fn map<V>(key: &str, value: V) -> BTreeMap<String, V> {
    BTreeMap::from([(text(key), value)])
}

fn security() -> Security {
    Security {
        run_as_user: Some(10001),
        run_as_group: Some(10001),
        fs_group: Some(10001),
        fs_group_change_policy: Some(from(json!("OnRootMismatch"))),
    }
}

fn git_author() -> GitAuthor {
    GitAuthor {
        name: text("bot"),
        email: text("bot@example.invalid"),
    }
}

fn secret_env() -> SecretEnv {
    SecretEnv {
        name: text("TOKEN"),
        secret_ref: key_ref(),
    }
}

fn volume() -> Value {
    json!({ "name": "work", "scope": "agent", "mountPath": "/work", "source": { "persistent": { "size": "1Gi" } } })
}

fn full_defaults() -> Defaults {
    Defaults {
        namespace: text(NS),
        offer_label: text("agents.vymalo.com/offer"),
        store: from(json!({ "sharedPostgres": {} })),
        a2a_bearer: key_ref(),
        allow_from: vec![from(json!({ "namespaceSelector": {} }))],
        security: security(),
        coder: CoderDefaults {
            git_author: Some(git_author()),
            allowed_repo_hosts: vec![text("github.com")],
            github_api_url: Some(text("https://api.github.com")),
            github_mcp: Some(from(json!({}))),
            work_volume: Some(from(volume())),
            resources: Some(Default::default()),
        },
        folder: FolderDefaults {
            resources: Some(Default::default()),
            extra_env: map("LOG", text("info")),
            secret_env: vec![secret_env()],
            files: map(".ca.pem", text("public")),
        },
        a2a: A2aDefaults {
            resources: Some(Default::default()),
        },
        allowed_image_registries: Some(vec![text("ghcr.io")]),
        run_pod_size_classes: vec![text("standard")],
        max_access_tier: from(json!("auto")),
        max_agents_per_owner: Some(3),
    }
}

fn bare_defaults() -> Defaults {
    Defaults {
        namespace: text(NS),
        offer_label: text("agents.vymalo.com/offer"),
        store: from(json!({ "sharedPostgres": {} })),
        a2a_bearer: key_ref(),
        allow_from: Vec::new(),
        security: Security::default(),
        coder: CoderDefaults::default(),
        folder: FolderDefaults::default(),
        a2a: A2aDefaults::default(),
        allowed_image_registries: None,
        run_pod_size_classes: Vec::new(),
        max_access_tier: Default::default(),
        max_agents_per_owner: None,
    }
}

/// The real answer of `GET /v1/info`, not only the `Defaults` inside it.
async fn info_of(defaults: Defaults) -> Value {
    let api = Api::over(
        aap_ports::memory::MemoryObjects::in_namespace(NS),
        aap_ports::memory::MemoryAuthenticator::new(),
        defaults,
        aap_platform_api::CorsOrigins::none(),
    );
    let admin = api.admin();
    let r = api.get("/v1/info").token(&admin).send().await;
    assert_eq!(r.code(), 200);
    r.json()
}

fn deployments() -> (Deployment, Deployment) {
    let full = Deployment {
        store: from(json!({ "postgres": { "shared": {} } })),
        a2a_bearer: Some(key_ref()),
        allow_from: vec![from(json!({ "namespaceSelector": {} }))],
        security: security(),
        resources: Some(Default::default()),
        volumes: vec![from(volume())],
        github_mcp: Some(from(json!({}))),
        coder: CoderDeployment {
            git_author: Some(git_author()),
            allowed_repo_hosts: vec![text("github.com")],
            github_api_url: Some(text("https://api.github.com")),
        },
        extra_env: map("LOG", text("info")),
        secret_env: vec![secret_env()],
        folder_files: map(".ca.pem", text("public")),
    };
    let bare = Deployment {
        store: from(json!({ "postgres": { "shared": {} } })),
        a2a_bearer: None,
        allow_from: Vec::new(),
        security: Security::default(),
        resources: None,
        volumes: Vec::new(),
        github_mcp: None,
        coder: CoderDeployment::default(),
        extra_env: BTreeMap::new(),
        secret_env: Vec::new(),
        folder_files: BTreeMap::new(),
    };
    (full, bare)
}

fn coder(references: ReferencesForm) -> AgentKindForm {
    AgentKindForm::Coder(CoderSettings {
        github: GithubAppForm {
            app_id: text("Iv1.example"),
            private_key: pick(),
            owners: vec![text("example")],
        },
        create_repo_owners: vec![text("example")],
        workers: Some(2),
        pr_draft: Some(true),
        opencode_model: Some(text("coding-model")),
        max_access_tier: Some(from(json!("auto"))),
        language_servers: Some(true),
        run_pod_size_class: Some(text("standard")),
        references: Some(references),
    })
}

fn full_agent(agent: AgentKindForm) -> AgentForm {
    AgentForm {
        name: text("chat"),
        title: text("Chat"),
        description: Some(text("Talks")),
        tags: vec![text("chat")],
        owner: Some(text("someone")),
        account: Some(text("account-1")),
        suspend: true,
        model: Some(ModelChoice {
            endpoint: text("gateway"),
            model: text("chat-model"),
            extra_body: Some(map("seed", json!(1))),
            echo_reasoning: Some(from(json!("reasoning"))),
            auth: Some(from(json!("device"))),
            wire: Some(from(json!("chat"))),
            context_window: Some(1000),
            reasoning_effort: Some(from(json!("low"))),
            oauth: Some(OauthForm {
                issuer: text("https://issuer.example.invalid"),
                client_id: text("agent"),
                scope: Some(text("offline_access")),
            }),
            input_modalities: Some(vec![from(json!("text"))]),
            prompt_cache_key: Some(from(json!("off"))),
        }),
        tool_servers: BTreeSet::from([text("search")]),
        allow_insecure_http: true,
        image: Some(text("ghcr.io/example/agent:1")),
        environment: Some(text("pods")),
        security_profile: Some(text("strict")),
        tool_universe: Some(text("review")),
        policy: Some(text("engineering")),
        audience: Some(vec![text("*")]),
        max_parallel_tool_calls: Some(2),
        sessions: Some(SessionsForm {
            max_open: Some(2),
            max_working: Some(1),
            max_rounds: Some(2),
            idle_days: Some(1),
        }),
        a2a_push: Some(A2aPushForm {
            allowed_urls: vec![text("hooks.example.com")],
            give_up_after_secs: Some(60),
            request_timeout_secs: Some(10),
        }),
        a2a_card_signing: Some(CardSigningForm {
            key: pick(),
            key_id: Some(text("k1")),
            jku: Some(text("https://keys.example.invalid/jwks")),
        }),
        uploads_inline_max_bytes: Some(1024),
        idle_timeout: Some(text("10m")),
        agent,
    }
}

fn agent_forms() -> (Vec<Value>, Vec<Value>) {
    let folder = AgentKindForm::Folder(FolderSettings {
        files: map("instructions.md", text("hello")),
        max_access_tier: Some(from(json!("auto"))),
    });
    let a2a = AgentKindForm::A2a(A2aSettings {
        image: text("ghcr.io/example/a2a:1"),
        port: 8080,
        card_path: text("/card"),
        health_path: text("/healthz"),
        env: vec![
            A2aEnvForm {
                name: text("PLAIN"),
                value: Some(text("v")),
                secret: None,
            },
            A2aEnvForm {
                name: text("SECRET"),
                value: None,
                secret: Some(pick()),
            },
        ],
    });
    let full = vec![
        to_json(full_agent(coder(ReferencesForm::ConfigMap {
            name: text("refs"),
            key: text("refs.json"),
        }))),
        to_json(full_agent(coder(ReferencesForm::Secret { secret: pick() }))),
        to_json(full_agent(folder)),
        to_json(full_agent(a2a)),
    ];
    let bare = vec![to_json(AgentForm {
        name: text("chat"),
        title: text("Chat"),
        description: None,
        tags: Vec::new(),
        owner: None,
        account: None,
        suspend: false,
        model: None,
        tool_servers: BTreeSet::new(),
        allow_insecure_http: false,
        image: None,
        environment: None,
        security_profile: None,
        tool_universe: None,
        policy: None,
        audience: None,
        max_parallel_tool_calls: None,
        sessions: None,
        a2a_push: None,
        a2a_card_signing: None,
        uploads_inline_max_bytes: None,
        idle_timeout: None,
        agent: AgentKindForm::Folder(FolderSettings {
            files: map("instructions.md", text("hello")),
            max_access_tier: None,
        }),
    })];
    (full, bare)
}

fn model_endpoints() -> (Vec<Value>, Vec<Value>) {
    let full = |base_url| {
        to_json(ModelEndpointForm {
            name: text("gateway"),
            title: text("Gateway"),
            base_url,
            api_key: Some(pick()),
            models: vec![text("chat-model")],
            reasoning: map("chat-model", vec![from(json!("low"))]),
            reasoning_wires: map("chat-model", from(json!("thinking_budget"))),
            reasoning_budgets: map("chat-model", BTreeMap::from([(from(json!("low")), 100)])),
        })
    };
    let bare = to_json(ModelEndpointForm {
        name: text("gateway"),
        title: text("Gateway"),
        base_url: BaseUrlForm::Secret(pick()),
        api_key: None,
        models: Vec::new(),
        reasoning: BTreeMap::new(),
        reasoning_wires: BTreeMap::new(),
        reasoning_budgets: BTreeMap::new(),
    });
    (
        vec![
            full(BaseUrlForm::Value(text(
                "https://gateway.example.invalid/v1",
            ))),
            full(BaseUrlForm::Secret(pick())),
        ],
        vec![bare],
    )
}

fn when() -> WhenForm {
    WhenForm {
        keywords: vec![text("search")],
    }
}

fn tool_servers() -> (Vec<Value>, Vec<Value>) {
    let full = to_json(ToolServerForm {
        name: text("search"),
        title: text("Search"),
        url: text("https://search.example.invalid/mcp"),
        headers: map(
            "Authorization",
            HeaderForm {
                prefix: Some(text("Bearer ")),
                secret: pick(),
            },
        ),
        tools: vec![text("find")],
        optional: true,
        when: Some(when()),
        files: true,
        require_approval: vec![text("find")],
    });
    let bare = to_json(ToolServerForm {
        name: text("search"),
        title: text("Search"),
        url: text("https://search.example.invalid/mcp"),
        headers: BTreeMap::new(),
        tools: Vec::new(),
        optional: false,
        when: None,
        files: false,
        require_approval: Vec::new(),
    });
    (vec![full], vec![bare])
}

fn environments() -> (Vec<Value>, Vec<Value>) {
    let full = to_json(EnvironmentForm {
        name: text("pods"),
        image: Some(from(json!({ "ref": "ghcr.io/example/agent:1" }))),
        resources: Some(Default::default()),
        cache: Some(from(json!({ "existingClaim": "cache" }))),
        volumes: vec![from(volume())],
        termination_grace_period_seconds: Some(1),
        audience_tokens: vec![from(
            json!({ "name": "t", "audience": "a", "expirationSeconds": 600, "mountPath": "/t" }),
        )],
    });
    let bare = to_json(EnvironmentForm {
        name: text("pods"),
        image: None,
        resources: None,
        cache: None,
        volumes: Vec::new(),
        termination_grace_period_seconds: None,
        audience_tokens: Vec::new(),
    });
    (vec![full], vec![bare])
}

fn security_profiles() -> (Vec<Value>, Vec<Value>) {
    let full = to_json(SecurityProfileForm {
        name: text("strict"),
        title: text("Strict"),
        run_as_user: Some(1),
        run_as_group: Some(1),
        fs_group: Some(1),
        fs_group_change_policy: Some(from(json!("Always"))),
        run_as_non_root: Some(true),
        capabilities: Some(from(json!({ "drop": ["ALL"], "add": [] }))),
        privileged: Some(false),
        host_network: Some(false),
        host_pid: Some(false),
        filesystem: Some(from(json!({ "allowHostPath": false }))),
        networking: Some(from(json!({ "defaultEgress": "allow" }))),
        images: Some(from(json!({ "requireDigest": true }))),
    });
    let bare = to_json(SecurityProfileForm {
        name: text("strict"),
        title: text("Strict"),
        run_as_user: None,
        run_as_group: None,
        fs_group: None,
        fs_group_change_policy: None,
        run_as_non_root: None,
        capabilities: None,
        privileged: None,
        host_network: None,
        host_pid: None,
        filesystem: None,
        networking: None,
        images: None,
    });
    (vec![full], vec![bare])
}

fn tool_universes() -> (Vec<Value>, Vec<Value>) {
    let full = to_json(ToolUniverseForm {
        name: text("review"),
        extends: vec![text("base")],
        github_mcp: Some(from(json!({}))),
        mcp_servers: map(
            "github",
            UniverseServerForm {
                provider: Some(text("github")),
                url: Some(text("https://mcp.example.invalid")),
                optional: true,
                when: Some(when()),
                files: true,
                include: vec![text("issue_read")],
                require_approval: vec![text("issue_*")],
            },
        ),
        allow_insecure_http: true,
    });
    let bare = to_json(ToolUniverseForm {
        name: text("review"),
        extends: Vec::new(),
        github_mcp: None,
        mcp_servers: BTreeMap::new(),
        allow_insecure_http: false,
    });
    (vec![full], vec![bare])
}

fn policies_and_routes() -> [(&'static str, Value, Value); 2] {
    let policy = |audience| PolicyForm {
        name: text("engineering"),
        title: text("Engineering"),
        audience,
    };
    let route = |hostnames, tls_secret| AgentRouteForm {
        name: text("public"),
        agent: text("coder"),
        hostnames,
        provider: text("external"),
        public: false,
        tls_secret,
    };
    [
        (
            "PolicyForm",
            to_json(policy(vec![text("*")])),
            to_json(policy(Vec::new())),
        ),
        (
            "AgentRouteForm",
            to_json(route(
                vec![text("coder.agents.example.com")],
                Some(text("tls")),
            )),
            to_json(route(vec![text("coder.agents.example.com")], None)),
        ),
    ]
}

fn condition() -> Value {
    json!({ "type": "Ready", "status": "True", "reason": "Ready", "message": "ready",
            "lastTransitionTime": "2026-11-14T10:00:00Z", "observedGeneration": 1 })
}

/// The statuses and records the API passes through or writes as `aap-api`'s types.
fn statuses() -> Vec<(&'static str, Value, Value)> {
    let service = to_json(AgentServiceStatus {
        observed_generation: Some(1),
        state: Some(from(json!("Ready"))),
        config: Some(from(json!({ "name": "chat" }))),
        runtime: Some(from(json!({ "provider": "deployment", "phase": "Ready" }))),
        endpoints: Some(from(json!({}))),
        sleep: Some(from(json!({ "since": "2026-11-14T10:00:00Z" }))),
        revisions: vec![from(
            json!({ "name": "chat-r1", "digest": "sha256:00", "phase": "Current" }),
        )],
        channels: map("stable", text("chat-r1")),
        routes: vec![text("public")],
        conditions: vec![from(condition())],
    });
    let shared = to_json(SharedStatus {
        observed_generation: Some(1),
        used_by: vec![text("chat")],
        used_by_more: 1,
        conditions: vec![from(condition())],
        probe: Some(ProbeStatus {
            tools: vec![text("find")],
            tools_more: 1,
            incomplete: true,
        }),
    });
    let digest = text(&format!("sha256:{}", "c".repeat(64)));
    let resolved = |full: bool| RevisionResolved {
        digest: digest.clone(),
        harness: RevisionHarness {
            kind: from(json!("adam-rs")),
            binary: full.then(|| from(json!("adam-agent"))),
        },
        image: full.then(|| text("ghcr.io/example/agent:1")),
        provider_tools: if full {
            map("search", vec![text("find")])
        } else {
            BTreeMap::new()
        },
        model_profiles: full.then(|| text("{}")),
        environment_digest: digest.clone(),
        tools_digest: digest.clone(),
        security_digest: digest.clone(),
    };
    let source = |generation| RevisionSource {
        config_ref: from(json!({ "name": "chat" })),
        generation,
    };
    vec![
        ("ServiceStatus", service, json!({})),
        (
            "ConfigStatus",
            to_json(AgentConfigStatus {
                observed_generation: Some(1),
                conditions: vec![from(condition())],
            }),
            to_json(AgentConfigStatus::default()),
        ),
        (
            "RevisionStatus",
            to_json(AgentRevisionStatus {
                conditions: vec![from(condition())],
            }),
            to_json(AgentRevisionStatus::default()),
        ),
        ("SharedStatus", shared, to_json(SharedStatus::default())),
        (
            "RevisionResolved",
            to_json(resolved(true)),
            to_json(resolved(false)),
        ),
        (
            "RevisionSource",
            to_json(source(Some(1))),
            to_json(source(None)),
        ),
    ]
}

#[tokio::test]
async fn every_member_serialised_is_described_and_every_member_described_is_serialised() {
    let doc = checked_in();
    let mut found = BTreeSet::new();
    let mut hold = |name: &str, full: &[Value], bare: &[Value]| {
        found.extend(differences(&doc, name, full, bare));
    };

    let info = info_of(full_defaults()).await;
    hold("Info", &[info], &[info_of(bare_defaults()).await]);

    let (full, bare) = deployments();
    hold("Deployment", &[to_json(&full)], &[to_json(&bare)]);
    let form = |agent: &Value, deployment| {
        to_json(AgentView {
            form: from(agent.clone()),
            deployment,
        })
    };
    let (agents, bare_agents) = agent_forms();
    let views: Vec<Value> = agents.iter().map(|a| form(a, full.clone())).collect();
    hold("AgentView", &views, &[form(&bare_agents[0], bare)]);
    hold("AgentForm", &agents, &bare_agents);

    for (name, (full, bare)) in [
        ("ModelEndpointForm", model_endpoints()),
        ("ToolServerForm", tool_servers()),
        ("EnvironmentForm", environments()),
        ("SecurityProfileForm", security_profiles()),
        ("ToolUniverseForm", tool_universes()),
    ] {
        hold(name, &full, &bare);
    }
    for (name, full, bare) in policies_and_routes().into_iter().chain(statuses()) {
        hold(name, &[full], &[bare]);
    }

    let error = to_json(FormError {
        field: text("name"),
        message: text("is taken"),
    });
    hold("FormError", &[error], &[]);
    let unrepresentable = to_json(aap_forms::Unrepresentable {
        object: aap_ports::Kind::AgentConfig,
        path: text("spec"),
        reason: text("is not a form"),
    });
    hold("Unrepresentable", &[unrepresentable], &[]);
    let offered = |key| aap_ports::OfferedSecret {
        secret: text("agent-secrets"),
        key,
        external_secret: text("agent-secrets-es"),
    };
    hold(
        "OfferedSecret",
        &[to_json(offered(Some(text("KEY"))))],
        &[to_json(offered(None))],
    );

    assert!(
        found.is_empty(),
        "the document and the types differ: {found:#?}"
    );
}

/// The schemas the test above walks whole, each from its Rust type.
const PROVEN: &[&str] = &[
    "AgentView",
    "AgentRouteForm",
    "ConfigStatus",
    "EnvironmentForm",
    "FormError",
    "ModelEndpointForm",
    "OfferedSecret",
    "PolicyForm",
    "RevisionResolved",
    "RevisionSource",
    "RevisionStatus",
    "SecurityProfileForm",
    "ServiceStatus",
    "SharedStatus",
    "ToolServerForm",
    "ToolUniverseForm",
    "Unrepresentable",
];

/// The body of a `200`.
async fn read(api: &Api, token: &str, path: &str) -> Value {
    let r = api.get(path).token(token).send().await;
    assert_eq!(r.code(), 200, "{path}: {}", r.text());
    r.json()
}

/// `answers`, and the items of the list `member` of each.
fn rows(answers: &[Value], member: &str) -> Vec<Value> {
    answers
        .iter()
        .flat_map(|a| a[member].as_array().unwrap().clone())
        .collect()
}

/// The seven shared collections: the path, the list's schema, its member, and the kind of its objects.
const SHARED_LISTS: [(&str, &str, &str, Kind); 7] = [
    ("/v1/models", "ModelList", "models", Kind::ModelEndpoint),
    (
        "/v1/tool-servers",
        "ToolServerList",
        "toolServers",
        Kind::ToolProvider,
    ),
    (
        "/v1/environments",
        "EnvironmentList",
        "environments",
        Kind::AgentEnvironment,
    ),
    (
        "/v1/security-profiles",
        "SecurityProfileList",
        "securityProfiles",
        Kind::SecurityProfile,
    ),
    (
        "/v1/tool-universes",
        "ToolUniverseList",
        "toolUniverses",
        Kind::ToolUniverse,
    ),
    ("/v1/policies", "PolicyList", "policies", Kind::AccessPolicy),
    ("/v1/routes", "RouteList", "routes", Kind::AgentRoute),
];

#[tokio::test]
async fn every_member_of_an_answer_built_from_a_view_is_described_and_serialised() {
    let doc = checked_in();
    let mut found = BTreeSet::new();
    let mut hold = |name: &str, full: &[Value], bare: &[Value]| {
        found.extend(differences_but(&doc, PROVEN, name, full, bare));
    };
    let (api, admin) = Api::seeded().await;
    let empty = Api::new();
    let nobody = empty.token("nobody", &[]);

    // ---- an agent with everything its row can hold, and one with no config, which no form says.
    let mut chat = folder_body("chat");
    chat["description"] = json!("Talks");
    let r = api
        .put("/v1/agents/chat")
        .token(&admin)
        .create()
        .json(&chat)
        .send()
        .await;
    assert_eq!(r.code(), 201, "{}", r.text());
    api.objects.set_status(
        Kind::AgentService,
        "chat",
        json!({ "observedGeneration": 1, "state": "Ready", "config": { "name": "chat", "digest": "sha256:00" },
                "conditions": [condition()] }),
    );
    api.objects.set_status(
        Kind::AgentConfig,
        "chat",
        json!({ "observedGeneration": 1, "conditions": [condition()] }),
    );
    api.objects.seed_foreign(
        Kind::AgentService,
        "lost",
        json!({ "configRef": { "name": "lost" } }),
        Foreign::Unlabelled,
    );
    let list = read(&api, &admin, "/v1/agents").await;
    let full_detail = read(&api, &admin, "/v1/agents/chat").await;
    let lost_detail = read(&api, &admin, "/v1/agents/lost").await;
    let summaries = rows(std::slice::from_ref(&list), "agents");
    hold(
        "AgentList",
        &[list],
        &[read(&empty, &empty.admin(), "/v1/agents").await],
    );
    hold("AgentSummary", &summaries, &[]);
    hold("AgentDetail", &[full_detail, lost_detail], &[]);

    // ---- revisions: one the operator judged, and one that says no more than which it is.
    api.objects.seed_foreign(
        Kind::AgentRevision,
        "chat-r1",
        sample_revision("chat", 1),
        Foreign::Unlabelled,
    );
    api.objects.set_status(
        Kind::AgentRevision,
        "chat-r1",
        json!({ "conditions": [condition()] }),
    );
    api.objects.seed_foreign(
        Kind::AgentRevision,
        "chat-r2",
        json!({ "serviceRef": { "name": "chat" }, "number": 2 }),
        Foreign::Unlabelled,
    );
    hold(
        "RevisionList",
        &[read(&api, &admin, "/v1/agents/chat/revisions").await],
        &[],
    );
    hold(
        "RevisionDetail",
        &[read(&api, &admin, "/v1/agents/chat/revisions/chat-r1").await],
        &[read(&api, &admin, "/v1/agents/chat/revisions/chat-r2").await],
    );

    // ---- each shared collection: an object with a status, and one with none that no form says.
    for (path, name, member, kind) in SHARED_LISTS {
        let first = read(&api, &admin, path).await[member][0]["name"]
            .as_str()
            .unwrap()
            .to_owned();
        api.objects.set_status(
            kind,
            &first,
            json!({ "usedBy": ["chat"], "conditions": [condition()] }),
        );
        api.objects
            .seed_foreign(kind, "odd", json!({ "odd": true }), Foreign::Unlabelled);
        let bare = read(&empty, &empty.admin(), path).await;
        hold(name, &[read(&api, &admin, path).await], &[bare]);
    }

    // ---- who asks, the keys, and the events.
    hold(
        "Me",
        &[read(&api, &admin, "/v1/me").await],
        &[read(&empty, &nobody, "/v1/me").await],
    );
    api.objects.offer_any_key("everything", "everything-es");
    hold(
        "SecretKeys",
        &[read(&api, &admin, "/v1/secret-keys").await],
        &[read(&empty, &empty.admin(), "/v1/secret-keys").await],
    );
    let quiet = read(&api, &admin, "/v1/agents/chat/events").await;
    api.objects
        .seed_event("chat", &event_seed("Deployment", "chat", 1));
    let events = read(&api, &admin, "/v1/agents/chat/events").await;
    let each = rows(std::slice::from_ref(&events), "events");
    hold("AgentEvents", &[events], &[quiet]);
    hold("AgentEvent", &each, &[]);

    // ---- a problem with each of the members a problem can have, and one with none.
    let mut untitled = folder_body("chat");
    untitled["title"] = json!("");
    let invalid = api
        .put("/v1/agents/new")
        .token(&admin)
        .create()
        .json(&untitled)
        .send()
        .await;
    let forbidden = api
        .get("/v1/agents")
        .token(&api.token("none", &[]))
        .send()
        .await;
    let too_large = api
        .get("/v1/agents")
        .token(&admin)
        .raw(&vec![0; MAX_BODY_BYTES + 1], Some("application/cbor"))
        .send()
        .await;
    let tag = api
        .get("/v1/models/gateway")
        .token(&admin)
        .send()
        .await
        .etag();
    let referenced = api
        .delete("/v1/models/gateway")
        .token(&admin)
        .replace(&tag)
        .send()
        .await;
    // A tunable of the coder that no form carries: saving a form over it would lose it.
    let r = api
        .put("/v1/agents/coder")
        .token(&admin)
        .create()
        .json(&coder_body("coder"))
        .send()
        .await;
    assert_eq!(r.code(), 201, "{}", r.text());
    let mut config = api
        .objects
        .get_agent("coder")
        .await
        .unwrap()
        .unwrap()
        .config
        .unwrap()
        .spec;
    config["harness"]["adam"]["coder"]["maxCheckCycles"] = json!(7);
    api.objects.seed_orphan_config("coder", &config);
    let tag = api
        .get("/v1/agents/coder")
        .token(&admin)
        .send()
        .await
        .etag();
    let yaml_only = api
        .put("/v1/agents/coder")
        .token(&admin)
        .replace(&tag)
        .json(&coder_body("coder"))
        .send()
        .await;
    let missing = api.get("/v1/agents/nope").token(&admin).send().await;
    let problem = |status: u16, r: crate::common::Reply| {
        assert_eq!(r.code(), status, "{}", r.text());
        r.json()
    };
    hold(
        "Problem",
        &[
            problem(422, invalid),
            problem(403, forbidden),
            problem(413, too_large),
            problem(409, referenced),
            problem(409, yaml_only),
        ],
        &[problem(404, missing)],
    );

    assert!(
        found.is_empty(),
        "the document and the answers differ: {found:#?}"
    );
}

#[test]
fn the_member_walk_can_fail() {
    let doc = checked_in();
    let event = json!({ "name": "n", "extra": 1 });
    let found = differences(&doc, "FormError", &[event], &[]);
    for expected in [
        "FormError.extra: serialised, not in the schema",
        "FormError.field: in the schema, no sample serialises it",
    ] {
        assert!(found.contains(expected), "{expected}: {found:#?}");
    }
}
