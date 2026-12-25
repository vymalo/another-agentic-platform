//! Forms, defaults and stores for the tests of `aap-forms`: examples, and the strategies of the property tests.
#![allow(dead_code)] // each test file uses part of it

use std::collections::{BTreeMap, BTreeSet};

use aap_api::{
    Cnpg, CnpgStorage, GitAuthor, GithubMcp, PersistentVolume, SecretKeyRef, Security, Volume,
    VolumeScope, VolumeSource,
};
use aap_forms::{
    A2aEnvForm, A2aPushForm, A2aSettings, AgentForm, AgentKind, AgentKindForm, BaseUrlForm,
    CardSigningForm, CoderDefaults, CoderDeployment, CoderSettings, Defaults, Deployment,
    FolderDefaults, FolderSettings, GithubAppForm, HeaderForm, ModelChoice, ModelEndpointForm,
    OauthForm, OfferedKeys, Resources, SecretPick, SessionsForm, StoreDefault, ToolServerForm,
};
use aap_ports::{
    Agent, Kind, MANAGED_BY_DASHBOARD, MANAGED_BY_LABEL, OfferedSecret, ResourceVersion, Stored,
};
use k8s_openapi::api::core::v1::ResourceRequirements;
use k8s_openapi::api::networking::v1::NetworkPolicyPeer;
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelector;
use proptest::prelude::*;
use serde_json::{Value, json};

/// The configuration of every property test: a failure is shown, not written to a file of the repository.
pub fn config(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

pub const NS: &str = "another-agentic-system";

/// A string no form, default or default may let reach an object as a value.
pub const SENTINEL: &str = "aap-forms-sentinel-secret-value-5c1f";

pub fn repo_root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

// ------------------------------------------------------------ the defaults

pub fn orchestrator_peer() -> NetworkPolicyPeer {
    NetworkPolicyPeer {
        namespace_selector: Some(LabelSelector {
            match_labels: Some(BTreeMap::from([(
                "kubernetes.io/metadata.name".to_owned(),
                NS.to_owned(),
            )])),
            match_expressions: None,
        }),
        ip_block: None,
        pod_selector: None,
    }
}

pub fn work_volume() -> Volume {
    Volume {
        name: "work".to_owned(),
        scope: VolumeScope::Agent,
        mount_path: "/work".to_owned(),
        source: VolumeSource {
            persistent: PersistentVolume {
                size: Quantity("20Gi".to_owned()),
                storage_class: Some("longhorn".to_owned()),
                per_replica: true,
            },
        },
    }
}

pub fn requests(cpu: &str, memory: &str) -> ResourceRequirements {
    ResourceRequirements {
        requests: Some(BTreeMap::from([
            ("cpu".to_owned(), Quantity(cpu.to_owned())),
            ("memory".to_owned(), Quantity(memory.to_owned())),
        ])),
        ..ResourceRequirements::default()
    }
}

/// The Platform API's defaults, as home-os would set them.
pub fn defaults() -> Defaults {
    Defaults {
        namespace: NS.to_owned(),
        offer_label: aap_ports::OFFER_LABEL.to_owned(),
        store: StoreDefault::Cnpg(Cnpg {
            instances: 1,
            storage: CnpgStorage {
                size: Quantity("5Gi".to_owned()),
                storage_class: None,
            },
            resources: None,
            wal_storage: None,
            postgresql: None,
        }),
        a2a_bearer: SecretKeyRef {
            name: "agent-a2a".to_owned(),
            key: "AGENT_REGISTRY_AGENT_TOKEN".to_owned(),
        },
        allow_from: vec![orchestrator_peer()],
        security: Security {
            run_as_user: Some(10001),
            run_as_group: Some(10001),
            fs_group: Some(10001),
            fs_group_change_policy: None,
        },
        coder: CoderDefaults {
            git_author: Some(GitAuthor {
                name: "bored-giant-panda[bot]".to_owned(),
                email: "337696346+bored-giant-panda[bot]@users.noreply.github.com".to_owned(),
            }),
            allowed_repo_hosts: vec!["github.com".to_owned()],
            github_api_url: Some("https://api.github.com".to_owned()),
            github_mcp: Some(GithubMcp {
                sidecar: true,
                port: 8082,
                host: None,
            }),
            work_volume: Some(work_volume()),
            resources: Some(requests("500m", "1Gi")),
        },
        folder: FolderDefaults {
            resources: Some(requests("100m", "256Mi")),
            ..FolderDefaults::default()
        },
        a2a: aap_forms::A2aDefaults {
            resources: Some(requests("100m", "256Mi")),
        },
        allowed_image_registries: None,
        run_pod_size_classes: RUN_POD_CLASSES.iter().map(|c| (*c).to_owned()).collect(),
        max_access_tier: aap_api::AccessTierCap::Auto,
        max_agents_per_owner: None,
    }
}

/// The size classes the sample deployment offers.
pub const TIERS: [aap_api::AccessTierCap; 4] = [
    aap_api::AccessTierCap::Plan,
    aap_api::AccessTierCap::Edits,
    aap_api::AccessTierCap::Auto,
    aap_api::AccessTierCap::Bypass,
];

pub const RUN_POD_CLASSES: [&str; 2] = ["standard", "large"];

// ---------------------------------------------------------------- the forms

pub fn coder_form(name: &str) -> AgentForm {
    AgentForm {
        name: name.to_owned(),
        title: "Coder (me)".to_owned(),
        description: Some("Coding task to verified pull request.".to_owned()),
        tags: vec!["coding".to_owned(), "git".to_owned()],
        owner: None,
        account: None,
        suspend: false,
        model: Some(ModelChoice {
            endpoint: "gateway".to_owned(),
            model: "coding-model".to_owned(),
            extra_body: None,
            echo_reasoning: None,
            context_window: None,
            auth: None,
            wire: None,
            reasoning_effort: None,
            oauth: None,
            input_modalities: None,
            prompt_cache_key: None,
        }),
        tool_servers: ["websearch".to_owned()].into(),
        allow_insecure_http: true,
        image: None,
        environment: None,
        security_profile: None,
        tool_universe: None,
        policy: None,
        audience: Some(vec![format!("agent.use:{name}")]),
        max_parallel_tool_calls: None,
        sessions: None,
        a2a_push: None,
        a2a_card_signing: None,
        uploads_inline_max_bytes: None,
        idle_timeout: None,
        agent: AgentKindForm::Coder(CoderSettings {
            github: GithubAppForm {
                app_id: "Iv1.example".to_owned(),
                private_key: SecretPick::new("github-app", "private-key.pem"),
                owners: vec!["stephane-segning".to_owned()],
            },
            create_repo_owners: Vec::new(),
            workers: Some(2),
            pr_draft: Some(true),
            opencode_model: Some("coding-model".to_owned()),
            language_servers: None,
            max_access_tier: None,
            run_pod_size_class: None,
            references: None,
        }),
    }
}

pub fn folder_form(name: &str) -> AgentForm {
    AgentForm {
        name: name.to_owned(),
        title: "Chat".to_owned(),
        description: None,
        tags: vec!["chat".to_owned()],
        owner: None,
        account: None,
        suspend: false,
        model: Some(ModelChoice {
            endpoint: "gateway".to_owned(),
            model: "chat-model".to_owned(),
            extra_body: None,
            echo_reasoning: None,
            context_window: None,
            auth: None,
            wire: None,
            reasoning_effort: None,
            oauth: None,
            input_modalities: None,
            prompt_cache_key: None,
        }),
        tool_servers: BTreeSet::new(),
        allow_insecure_http: false,
        image: None,
        environment: None,
        security_profile: None,
        tool_universe: None,
        policy: None,
        audience: Some(vec!["*".to_owned()]),
        max_parallel_tool_calls: None,
        sessions: None,
        a2a_push: None,
        a2a_card_signing: None,
        uploads_inline_max_bytes: None,
        idle_timeout: None,
        agent: AgentKindForm::Folder(FolderSettings {
            max_access_tier: None,
            files: BTreeMap::from([
                (
                    "instructions.md".to_owned(),
                    "---\nname: chat\n---\nYour name is Chat.\n".to_owned(),
                ),
                ("skills/review/SKILL.md".to_owned(), "# Review\n".to_owned()),
            ]),
        }),
    }
}

/// An image that serves A2A itself (K11b, AD-054): its own image, no model, and the two ways to give it a
/// variable.
pub fn a2a_form(name: &str) -> AgentForm {
    AgentForm {
        name: name.to_owned(),
        title: "A2A".to_owned(),
        description: Some("An image that serves A2A itself.".to_owned()),
        tags: vec!["a2a".to_owned()],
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
        audience: Some(vec![format!("agent.use:{name}")]),
        max_parallel_tool_calls: None,
        sessions: None,
        a2a_push: None,
        a2a_card_signing: None,
        uploads_inline_max_bytes: None,
        idle_timeout: None,
        agent: AgentKindForm::A2a(A2aSettings {
            image: "registry.invalid/a2a:sha-1234567".to_owned(),
            port: aap_api::A2A_PORT,
            card_path: aap_api::A2A_CARD_PATH.to_owned(),
            health_path: aap_api::A2A_HEALTH_PATH.to_owned(),
            env: vec![
                A2aEnvForm {
                    name: "LOG_LEVEL".to_owned(),
                    value: Some("info".to_owned()),
                    secret: None,
                },
                A2aEnvForm {
                    name: "API_TOKEN".to_owned(),
                    value: None,
                    secret: Some(SecretPick::new("a2a-secrets", "API_TOKEN")),
                },
            ],
        }),
    }
}

pub fn model_form(name: &str) -> ModelEndpointForm {
    ModelEndpointForm {
        name: name.to_owned(),
        title: "Gateway".to_owned(),
        base_url: BaseUrlForm::Secret(SecretPick::new("agent-models", "GATEWAY_BASE_URL")),
        api_key: Some(SecretPick::new("agent-models", "GATEWAY_API_KEY")),
        models: vec!["coding-model".to_owned(), "chat-model".to_owned()],
        reasoning: BTreeMap::from([(
            "coding-model".to_owned(),
            vec![
                aap_api::ReasoningEffort::None,
                aap_api::ReasoningEffort::Low,
            ],
        )]),
        // The wire makes the alias a profile, which an agent's `reasoningEffort` needs (ADR 0063).
        reasoning_wires: BTreeMap::from([(
            "coding-model".to_owned(),
            aap_api::ReasoningWire::ReasoningEffort,
        )]),
        reasoning_budgets: BTreeMap::new(),
    }
}

pub fn tool_form(name: &str) -> ToolServerForm {
    ToolServerForm {
        name: name.to_owned(),
        title: "Web search".to_owned(),
        url: "http://another-agentic-websearch.another-agentic-system.svc:8080/mcp".to_owned(),
        headers: BTreeMap::from([(
            "Authorization".to_owned(),
            HeaderForm {
                prefix: Some("Bearer ".to_owned()),
                secret: SecretPick::new("agent-tools", "SEARCH_MCP_TOKEN"),
            },
        )]),
        tools: Vec::new(),
        optional: true,
        when: None,
        files: false,
        require_approval: Vec::new(),
    }
}

/// Every key the example forms name.
pub fn offered() -> OfferedKeys {
    OfferedKeys::from_offered(
        aap_ports::OFFER_LABEL,
        &[
            offer("github-app", "private-key.pem"),
            offer("agent-models", "GATEWAY_BASE_URL"),
            offer("agent-models", "GATEWAY_API_KEY"),
            offer("agent-tools", "SEARCH_MCP_TOKEN"),
            offer("a2a-secrets", "API_TOKEN"),
        ],
    )
}

/// A Secret made with `dataFrom`: no key is listed.
pub fn offer_any_key(secret: &str) -> OfferedSecret {
    OfferedSecret {
        secret: secret.to_owned(),
        key: None,
        external_secret: format!("{secret}-es"),
    }
}

pub fn offer(secret: &str, key: &str) -> OfferedSecret {
    OfferedSecret {
        secret: secret.to_owned(),
        key: Some(key.to_owned()),
        external_secret: format!("{secret}-es"),
    }
}

// ------------------------------------------------------------- the stores

/// An object as a store would hold it, made of a spec.
pub fn stored(kind: Kind, name: &str, spec: Value, dashboard: bool) -> Stored {
    let mut labels = BTreeMap::new();
    if dashboard {
        labels.insert(MANAGED_BY_LABEL.to_owned(), MANAGED_BY_DASHBOARD.to_owned());
    }
    Stored {
        uid: "uid-1".into(),
        kind,
        namespace: NS.to_owned(),
        name: name.to_owned(),
        version: ResourceVersion::new("7"),
        generation: 1,
        labels,
        annotations: BTreeMap::new(),
        spec,
        status: None,
        deleting: false,
    }
}

/// The agent a store would hold for `resources`.
pub fn agent_of(resources: &Resources, dashboard: bool) -> Agent {
    let draft = resources.draft();
    Agent {
        service: stored(Kind::AgentService, &draft.name, draft.service, dashboard),
        config: Some(stored(
            Kind::AgentConfig,
            &draft.name,
            draft.config,
            dashboard,
        )),
    }
}

/// An agent read from the YAML of `examples/<file>.yaml`: its `AgentService` and `AgentConfig`.
pub fn example_agent(file: &str, dashboard: bool) -> Agent {
    let path = repo_root().join("examples").join(file);
    let text = std::fs::read_to_string(&path).unwrap();
    let mut service = None;
    let mut config = None;
    for doc in serde_yaml::Deserializer::from_str(&text) {
        let value: Value = serde::Deserialize::deserialize(doc).unwrap();
        let name = value["metadata"]["name"].as_str().unwrap().to_owned();
        match value["kind"].as_str() {
            Some("AgentService") => {
                service = Some(stored(
                    Kind::AgentService,
                    &name,
                    value["spec"].clone(),
                    dashboard,
                ));
            }
            Some("AgentConfig") => {
                config = Some(stored(
                    Kind::AgentConfig,
                    &name,
                    value["spec"].clone(),
                    dashboard,
                ));
            }
            _ => {}
        }
    }
    Agent {
        service: service.unwrap(),
        config,
    }
}

// ------------------------------------------------------------- strategies

fn ident() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9]{0,8}(-[a-z0-9]{1,4}){0,2}"
}

/// What a person can type where a field takes any text, that is not blank: printable ASCII, letters and digits of
/// other scripts, a line break, and the words and shapes that a YAML 1.1 reader reads as a boolean, a null, a number
/// or a date (`yes`, `~`, `12:30`, `2026-10-16`), or that YAML itself reads as a comment, a key or a list.
const SPECIAL: &[&str] = &[
    "yes",
    "No",
    "on",
    "OFF",
    "y",
    "N",
    "null",
    "~",
    "true",
    "12:30",
    "1_000",
    "1,000",
    "2026-10-16",
    "0x1f",
    "1e3",
    "-.5",
    "<<",
    "=",
    "a: b",
    "# not a comment",
    "- not a list",
    "[1, 2]",
    "{a: 1}",
    "\"quoted\"",
    "it's",
    "back\\slash",
    "tab\there",
    "Ünïcödé",
    "日本語のタイトル",
    "emoji 🙂 ok",
    "two\nlines",
    "trailing newline\n",
    "windows\r\nlines",
    "\u{2028}separator",
];

fn special() -> impl Strategy<Value = String> {
    prop::sample::select(SPECIAL).prop_map(str::to_owned)
}

fn text() -> impl Strategy<Value = String> {
    prop_oneof![
        6 => "[A-Za-z0-9][ -~]{0,20}",
        2 => "[\\p{L}\\p{N}][\\p{L}\\p{N} ]{0,10}",
        2 => special(),
    ]
}

/// Free text that may have lines and any character: a description, the content of a file.
fn multiline(max: usize) -> impl Strategy<Value = String> {
    prop_oneof![
        4 => prop::string::string_regex(&format!("[ -~]{{0,{max}}}")).unwrap(),
        2 => "\\PC{0,20}",
        2 => "[a-z ]{0,10}(\n[a-z #:-]{0,10}){0,3}\n?",
        2 => special(),
    ]
}

fn alias() -> impl Strategy<Value = String> {
    prop_oneof![
        8 => "[a-z][a-z0-9.-]{0,14}",
        2 => special().prop_filter("an alias has text", |s| !s.trim().is_empty()),
    ]
}

fn pick() -> impl Strategy<Value = SecretPick> {
    (ident(), "[A-Za-z][A-Za-z0-9_.-]{0,12}").prop_map(|(s, k)| SecretPick::new(s, k))
}

/// An audience value: visible ASCII, 1 to 64 characters, and so also the words YAML reads as another type.
fn audience_value() -> impl Strategy<Value = String> {
    prop_oneof![
        8 => "[a-z][a-z.:-]{0,20}",
        2 => prop::sample::select(vec!["yes", "off", "~", "null", "12:30", "2026-10-16", "a:b", "#x", "\"q\"", "it's", "-", "1e3"])
            .prop_map(str::to_owned),
    ]
}

pub fn arb_audience() -> impl Strategy<Value = Option<Vec<String>>> {
    prop_oneof![
        Just(None),
        Just(Some(Vec::new())),
        Just(Some(vec!["*".to_owned()])),
        prop::collection::vec(audience_value(), 1..4).prop_map(Some),
    ]
}

fn arb_coder_settings() -> impl Strategy<Value = CoderSettings> {
    (
        prop_oneof![8 => "[A-Za-z0-9.]{1,12}", 2 => alias()],
        pick(),
        prop::collection::btree_set("[A-Za-z0-9][A-Za-z0-9-]{0,10}", 1..4),
        prop::collection::vec(any::<bool>(), 3),
        prop::option::of(1i32..=16),
        prop::option::of(any::<bool>()),
        prop::option::of(alias()),
        prop::option::of(prop::sample::select(&TIERS[..])),
        prop::option::of(prop::sample::select(&RUN_POD_CLASSES[..]).prop_map(str::to_owned)),
        prop::option::of(any::<bool>()),
        prop::option::of(prop_oneof![
            ("[a-z][a-z0-9-]{0,10}", "[A-Za-z0-9][A-Za-z0-9._-]{0,10}")
                .prop_map(|(name, key)| aap_forms::ReferencesForm::ConfigMap { name, key }),
            pick().prop_map(|secret| aap_forms::ReferencesForm::Secret { secret }),
        ]),
    )
        .prop_map(
            |(
                app_id,
                key,
                owners,
                subset,
                workers,
                pr_draft,
                opencode_model,
                max_access_tier,
                run_pod_size_class,
                language_servers,
                references,
            )| {
                let owners: Vec<String> = owners.into_iter().collect();
                let create_repo_owners = owners
                    .iter()
                    .zip(subset.iter().cycle())
                    .filter(|(_, keep)| **keep)
                    .map(|(o, _)| o.clone())
                    .collect();
                CoderSettings {
                    github: GithubAppForm {
                        app_id,
                        private_key: key,
                        owners,
                    },
                    create_repo_owners,
                    workers,
                    pr_draft,
                    opencode_model,
                    language_servers,
                    max_access_tier,
                    run_pod_size_class,
                    references,
                }
            },
        )
}

fn arb_folder_settings() -> impl Strategy<Value = FolderSettings> {
    prop::collection::btree_map("[a-z]{1,6}(/[a-z]{1,6}){0,2}\\.md", multiline(30), 0..4).prop_map(
        |mut files| {
            files.insert(
                "instructions.md".to_owned(),
                "---\nname: x\n---\nHi\n".to_owned(),
            );
            FolderSettings {
                files,
                max_access_tier: None,
            }
        },
    )
}

fn arb_a2a_env() -> impl Strategy<Value = Vec<A2aEnvForm>> {
    prop::collection::vec(
        (
            "[A-Z][A-Z0-9_]{0,9}",
            prop_oneof![2 => multiline(10).prop_map(Some), 1 => Just(None)],
            pick(),
        ),
        0..3,
    )
    .prop_map(|entries| {
        // A name once: a variable of the same name twice is a form validation refuses.
        let mut seen = BTreeSet::new();
        entries
            .into_iter()
            .filter(|(name, _, _)| seen.insert(name.clone()))
            .map(|(name, value, secret)| A2aEnvForm {
                name,
                secret: value.is_none().then_some(secret),
                value,
            })
            .collect()
    })
}

fn arb_a2a_settings() -> impl Strategy<Value = A2aSettings> {
    (
        "[a-z]{3,8}\\.invalid/[a-z]{3,8}:[a-z0-9]{1,6}",
        1i32..=65535,
        "/[a-z][a-z0-9/._-]{0,12}",
        "/[a-z][a-z0-9/._-]{0,12}",
        arb_a2a_env(),
    )
        .prop_map(|(image, port, card_path, health_path, env)| A2aSettings {
            image,
            port,
            card_path,
            health_path,
            env,
        })
}

/// The model's extra body: members a gateway or a model needs. A form is not a validity claim (a
/// forbidden member is a validation test of its own), so any name and a few JSON shapes do.
fn arb_extra_body() -> impl Strategy<Value = Option<BTreeMap<String, Value>>> {
    prop::option::of(prop::collection::btree_map(
        "[a-z][a-z0-9_]{0,15}",
        prop_oneof![
            any::<i64>().prop_map(Value::from),
            "[a-z ]{0,8}".prop_map(Value::from),
            any::<bool>().prop_map(Value::from),
        ],
        0..3,
    ))
}

fn arb_echo_reasoning() -> impl Strategy<Value = Option<aap_api::EchoReasoning>> {
    prop::option::of(prop_oneof![
        Just(aap_api::EchoReasoning::ReasoningContent),
        Just(aap_api::EchoReasoning::Reasoning),
    ])
}

fn arb_wire() -> impl Strategy<Value = Option<aap_api::ModelWire>> {
    prop::option::of(prop_oneof![
        Just(aap_api::ModelWire::Responses),
        Just(aap_api::ModelWire::Chat),
    ])
}

fn arb_context_window() -> impl Strategy<Value = Option<u64>> {
    prop::option::of(1u64..=1_000_000)
}

fn arb_reasoning_effort() -> impl Strategy<Value = aap_api::ReasoningEffort> {
    prop_oneof![
        Just(aap_api::ReasoningEffort::None),
        Just(aap_api::ReasoningEffort::Minimal),
        Just(aap_api::ReasoningEffort::Low),
        Just(aap_api::ReasoningEffort::Medium),
        Just(aap_api::ReasoningEffort::High),
        Just(aap_api::ReasoningEffort::Xhigh),
        Just(aap_api::ReasoningEffort::Max),
    ]
}

/// The settings an adam-rs agent has beyond the model and the kind (#72, #75): the worker limits, the sign-in of `device`, what the model
/// reads, the prompt cache key, push notifications and the card's signature. Each is `None` half of the time.
#[derive(Clone, Debug)]
pub struct Extras {
    max_parallel: Option<i32>,
    sessions: Option<SessionsForm>,
    oauth: Option<OauthForm>,
    modalities: Option<Vec<aap_api::InputModality>>,
    cache_key: Option<aap_api::PromptCacheKey>,
    push: Option<A2aPushForm>,
    signing: Option<CardSigningForm>,
    idle_timeout: Option<String>,
}

fn arb_extras() -> impl Strategy<Value = Extras> {
    let sessions = prop::option::of(
        (
            prop::option::of(16i32..=100),
            prop::option::of(1i32..=16),
            prop::option::of(2i32..=200),
            prop::option::of(1i32..=365),
        )
            .prop_map(
                |(max_open, max_working, max_rounds, idle_days)| SessionsForm {
                    max_open,
                    max_working,
                    max_rounds,
                    idle_days,
                },
            ),
    );
    let oauth = prop::option::of(
        (
            prop_oneof![
                Just("https://id.example.com".to_owned()),
                "https://[a-z]{1,8}\\.example\\.org(/[a-z]{1,6})?",
                Just("http://127.0.0.1:8080".to_owned()),
            ],
            "[A-Za-z0-9._-]{1,16}",
            prop::option::of("[a-z_]{1,10}( [a-z_]{1,10}){0,2}"),
        )
            .prop_map(|(issuer, client_id, scope)| OauthForm {
                issuer,
                client_id,
                scope,
            }),
    );
    let modalities = prop::option::of(prop_oneof![
        Just(vec![aap_api::InputModality::Text]),
        Just(vec![
            aap_api::InputModality::Text,
            aap_api::InputModality::Image
        ]),
        Just(vec![
            aap_api::InputModality::Image,
            aap_api::InputModality::Text
        ]),
    ]);
    let cache_key = prop::option::of(prop_oneof![
        Just(aap_api::PromptCacheKey::Off),
        Just(aap_api::PromptCacheKey::Conversation),
    ]);
    let push = prop::option::of(
        (
            prop::collection::vec(
                prop_oneof![
                    "https://[a-z]{1,8}\\.example\\.com/[a-z]{1,6}/",
                    "[a-z]{1,8}\\.example\\.com(:[0-9]{4})?",
                    "\\*\\.[a-z]{1,8}\\.example\\.com",
                ],
                1..4,
            ),
            prop::option::of(1i64..=604_800),
            prop::option::of(1i32..=120),
        )
            .prop_map(|(allowed_urls, give_up_after_secs, request_timeout_secs)| {
                A2aPushForm {
                    allowed_urls,
                    give_up_after_secs,
                    request_timeout_secs,
                }
            }),
    );
    let signing = prop::option::of(
        (
            pick(),
            prop::option::of("[A-Za-z0-9._-]{1,24}"),
            prop::option::of("https://[a-z]{1,8}\\.example\\.com/\\.well-known/jwks\\.json"),
        )
            .prop_map(|(key, key_id, jku)| CardSigningForm { key, key_id, jku }),
    );
    let idle_timeout = prop::option::of(prop_oneof![
        (60u32..=86_400).prop_map(|n| format!("{n}s")),
        (1u32..=1_440).prop_map(|n| format!("{n}m")),
        (1u32..=24).prop_map(|n| format!("{n}h")),
    ]);
    (
        prop::option::of(1i32..=32),
        sessions,
        oauth,
        modalities,
        cache_key,
        push,
        signing,
        idle_timeout,
    )
        .prop_map(
            |(
                max_parallel,
                sessions,
                oauth,
                modalities,
                cache_key,
                push,
                signing,
                idle_timeout,
            )| Extras {
                max_parallel,
                sessions,
                oauth,
                modalities,
                cache_key,
                push,
                signing,
                idle_timeout,
            },
        )
}

pub fn arb_agent_form() -> impl Strategy<Value = AgentForm> {
    let agent = prop_oneof![
        arb_coder_settings().prop_map(AgentKindForm::Coder),
        arb_folder_settings().prop_map(AgentKindForm::Folder),
        arb_a2a_settings().prop_map(AgentKindForm::A2a),
    ];
    (
        (ident(), text(), prop::option::of(multiline(60))),
        (
            prop::collection::btree_set("[a-z][a-z0-9]{0,6}(-[a-z0-9]{1,3}){0,2}", 0..4),
            any::<bool>(),
            prop::option::of("[a-z0-9._:/-]{1,128}"),
        ),
        (
            ident(),
            alias(),
            arb_extra_body(),
            arb_echo_reasoning(),
            arb_context_window(),
            arb_wire(),
            prop::collection::btree_set(ident(), 0..3),
            any::<bool>(),
        ),
        (
            prop::option::of("[a-z]{3,8}\\.io/[a-z]{3,8}:[a-z0-9]{1,6}"),
            arb_audience(),
        ),
        agent,
        arb_extras(),
    )
        .prop_map(
            |(
                (name, title, description),
                (tags, suspend, account),
                (
                    endpoint,
                    model,
                    extra_body,
                    echo_reasoning,
                    context_window,
                    wire,
                    tool_servers,
                    insecure,
                ),
                (image, audience),
                agent,
                extras,
            )| {
                // An A2A image gets no model and no tools from the platform (AD-054): its forms here are
                // valid by construction, as the others are, and a form that carries them anyway is a test
                // of its own (`round_trip`: a form a validation refuses is still a form).
                let a2a = matches!(agent, AgentKindForm::A2a(_));
                AgentForm {
                    name,
                    title,
                    description,
                    tags: tags.into_iter().collect(),
                    owner: None,
                    account,
                    suspend,
                    model: (!a2a).then_some(ModelChoice {
                        endpoint,
                        model,
                        extra_body,
                        echo_reasoning,
                        wire,
                        context_window,
                        reasoning_effort: None,
                        // `device` goes with its sign-in and no other mode does: valid by construction.
                        auth: extras.oauth.as_ref().map(|_| aap_api::ModelAuth::Device),
                        oauth: extras.oauth,
                        input_modalities: extras.modalities,
                        prompt_cache_key: extras.cache_key,
                    }),
                    tool_servers: if a2a { BTreeSet::new() } else { tool_servers },
                    allow_insecure_http: !a2a && insecure,
                    image: if a2a { None } else { image },
                    environment: None,
                    security_profile: None,
                    tool_universe: None,
                    policy: None,
                    audience,
                    max_parallel_tool_calls: if a2a { None } else { extras.max_parallel },
                    sessions: if a2a { None } else { extras.sessions },
                    a2a_push: if a2a { None } else { extras.push },
                    a2a_card_signing: if a2a { None } else { extras.signing },
                    uploads_inline_max_bytes: None,
                    idle_timeout: None,
                    agent,
                }
            },
        )
}

fn arb_quantity() -> impl Strategy<Value = Quantity> {
    "[1-9][0-9]{0,2}(Mi|Gi|m)".prop_map(Quantity)
}

fn arb_resources() -> impl Strategy<Value = Option<ResourceRequirements>> {
    prop::option::of((arb_quantity(), arb_quantity(), any::<bool>()).prop_map(
        |(cpu, memory, limit)| ResourceRequirements {
            requests: Some(BTreeMap::from([
                ("cpu".to_owned(), cpu),
                ("memory".to_owned(), memory.clone()),
            ])),
            limits: limit.then(|| BTreeMap::from([("memory".to_owned(), memory)])),
            claims: None,
        },
    ))
}

fn arb_peer() -> impl Strategy<Value = NetworkPolicyPeer> {
    ("[a-z]{1,8}", "[a-z]{1,8}").prop_map(|(k, v)| NetworkPolicyPeer {
        namespace_selector: Some(LabelSelector {
            match_labels: Some(BTreeMap::from([(k, v)])),
            match_expressions: None,
        }),
        ip_block: None,
        pod_selector: None,
    })
}

fn arb_store() -> impl Strategy<Value = aap_api::Store> {
    prop_oneof![
        (ident(), "[a-z]{1,6}").prop_map(|(name, key)| aap_api::Store {
            postgres: aap_api::PostgresStore {
                secret_ref: Some(SecretKeyRef { name, key }),
                cnpg: None,
                shared: None,
                cnpg_ref: None,
            },
        }),
        Just(aap_api::Store {
            postgres: aap_api::PostgresStore {
                secret_ref: None,
                cnpg: None,
                shared: Some(aap_api::SharedPostgres {}),
                cnpg_ref: None,
            },
        }),
        // `cnpgRef`: the operator makes the database, or a given one is named with the Secret key of its connection string.
        (ident(), prop::option::of((ident(), ident(), "[a-z]{1,6}"))).prop_map(
            |(cluster, given)| aap_api::Store {
                postgres: aap_api::PostgresStore {
                    secret_ref: None,
                    cnpg: None,
                    shared: None,
                    cnpg_ref: Some(aap_api::CnpgRef {
                        cluster,
                        database: given.as_ref().map(|(d, _, _)| d.clone()),
                        secret_ref: given.map(|(_, name, key)| SecretKeyRef { name, key }),
                    }),
                },
            }
        ),
        (1i32..4, arb_quantity(), prop::option::of("[a-z]{1,8}")).prop_map(
            |(instances, size, storage_class)| {
                aap_api::Store {
                    postgres: aap_api::PostgresStore {
                        secret_ref: None,
                        cnpg: Some(Cnpg {
                            instances,
                            storage: CnpgStorage {
                                size,
                                storage_class,
                            },
                            resources: None,
                            wal_storage: None,
                            postgresql: None,
                        }),
                        shared: None,
                        cnpg_ref: None,
                    },
                }
            }
        ),
    ]
}

fn arb_volume() -> impl Strategy<Value = Volume> {
    (
        ident(),
        "(/[a-z]{1,6}){1,2}",
        arb_quantity(),
        prop::option::of("[a-z]{1,8}"),
        any::<bool>(),
    )
        .prop_map(
            |(name, mount_path, size, storage_class, per_replica)| Volume {
                name,
                scope: VolumeScope::Agent,
                mount_path,
                source: VolumeSource {
                    persistent: PersistentVolume {
                        size,
                        storage_class,
                        per_replica,
                    },
                },
            },
        )
}

pub fn arb_deployment(kind: AgentKind) -> impl Strategy<Value = Deployment> {
    let coder = match kind {
        AgentKind::Coder => (
            prop::option::of(
                ("[A-Za-z ]{1,10}", "[a-z]{1,6}@[a-z]{1,6}\\.invalid")
                    .prop_map(|(name, email)| GitAuthor { name, email }),
            ),
            prop::collection::vec("[a-z]{1,8}\\.com", 0..3),
            prop::option::of("https://[a-z]{1,8}\\.invalid"),
        )
            .prop_map(
                |(git_author, allowed_repo_hosts, github_api_url)| CoderDeployment {
                    git_author,
                    allowed_repo_hosts,
                    github_api_url,
                },
            )
            .boxed(),
        AgentKind::Folder | AgentKind::A2a => Just(CoderDeployment::default()).boxed(),
    };
    // A folder agent's deployment part also holds the folder defaults' variables and files; the other kinds' never do.
    let folder_part = match kind {
        AgentKind::Folder => (
            prop::collection::btree_map("[A-Z][A-Z_]{0,8}", "[a-z0-9]{0,8}", 0..3),
            prop::collection::btree_map("S[A-Z_]{0,8}", (ident(), "[a-z]{1,6}"), 0..2),
            prop::collection::btree_map("\\.[a-z]{1,8}\\.pem", "[A-Za-z0-9\\n]{0,32}", 0..2),
        )
            .prop_map(|(extra_env, secret, folder_files)| {
                let secret_env = secret
                    .into_iter()
                    .map(|(name, (secret, key))| aap_api::SecretEnv {
                        name,
                        secret_ref: SecretKeyRef { name: secret, key },
                    })
                    .collect::<Vec<_>>();
                (extra_env, secret_env, folder_files)
            })
            .boxed(),
        AgentKind::Coder | AgentKind::A2a => {
            Just((BTreeMap::new(), Vec::new(), BTreeMap::new())).boxed()
        }
    };
    (
        arb_store(),
        prop::option::of(
            (ident(), "[A-Z_]{1,10}").prop_map(|(name, key)| SecretKeyRef { name, key }),
        ),
        prop::collection::vec(arb_peer(), 0..3),
        (prop::option::of(1i64..20000), prop::option::of(1i64..20000)),
        arb_resources(),
        prop::collection::vec(arb_volume(), 0..2),
        prop::option::of(
            (any::<bool>(), 1i32..65535).prop_map(|(sidecar, port)| GithubMcp {
                sidecar,
                port,
                host: None,
            }),
        ),
        coder,
        folder_part,
    )
        .prop_map(
            move |(
                store,
                a2a_bearer,
                allow_from,
                (run_as_user, fs_group),
                resources,
                volumes,
                github_mcp,
                coder,
                (extra_env, secret_env, folder_files),
            )| {
                // An A2A image gets no work volume and no tools from the platform (AD-054): its deployment
                // part holds neither.
                let (volumes, github_mcp) = match kind {
                    AgentKind::A2a => (Vec::new(), None),
                    _ => (volumes, github_mcp),
                };
                Deployment {
                    store,
                    a2a_bearer,
                    allow_from,
                    security: Security {
                        run_as_user,
                        run_as_group: None,
                        fs_group,
                        fs_group_change_policy: None,
                    },
                    resources,
                    volumes,
                    github_mcp,
                    coder,
                    extra_env,
                    secret_env,
                    folder_files,
                }
            },
        )
}

/// A form and a deployment that fit each other (a folder agent has no coder block).
pub fn arb_agent() -> impl Strategy<Value = (AgentForm, Deployment)> {
    // Boxed at each layer: the value trees are large, and a test thread's stack is small in a debug build.
    (arb_agent_form().boxed(), arb_shared().boxed())
        .prop_flat_map(|(form, shared)| {
            let form = share(form, shared);
            let kind = form.kind();
            (Just(form), arb_deployment(kind).boxed())
        })
        // As the dashboard holds it: nothing of the deployment's beside a reference.
        .prop_map(|(form, deployment)| {
            let deployment = deployment.without_referenced(&form);
            (form, deployment)
        })
        .boxed()
}

/// The names of the shared environment, security profile, tool universe and policy an agent may use.
pub type Shared = [Option<String>; 4];

fn arb_shared() -> impl Strategy<Value = Shared> {
    let name = || prop::option::weighted(0.25, ident());
    (name(), name(), name(), name()).prop_map(|(a, b, c, d)| [a, b, c, d])
}

/// `form` with the references of `shared`, the inline form of each left out, as a valid form says them.
pub fn share(mut form: AgentForm, shared: Shared) -> AgentForm {
    let [environment, security_profile, tool_universe, policy] = shared;
    if environment.is_some() {
        form.image = None;
        form.environment = environment;
    }
    form.security_profile = security_profile;
    if tool_universe.is_some() && form.kind() != AgentKind::A2a {
        form.tool_servers.clear();
        form.allow_insecure_http = false;
        form.tool_universe = tool_universe;
    }
    if policy.is_some() {
        form.audience = None;
        form.policy = policy;
    }
    form
}

pub fn arb_model_form() -> impl Strategy<Value = ModelEndpointForm> {
    (
        ident(),
        text(),
        prop_oneof![
            "https://[a-z]{1,8}\\.invalid/v1".prop_map(BaseUrlForm::Value),
            pick().prop_map(BaseUrlForm::Secret),
        ],
        prop::option::of(pick()),
        prop::collection::vec(alias(), 0..4),
        prop::collection::btree_map(
            alias(),
            prop::collection::vec(arb_reasoning_effort(), 0..3),
            0..2,
        ),
    )
        .prop_map(
            |(name, title, base_url, api_key, models, reasoning)| ModelEndpointForm {
                name,
                title,
                base_url,
                api_key,
                models,
                reasoning,
                reasoning_wires: BTreeMap::new(),
                reasoning_budgets: BTreeMap::new(),
            },
        )
}

pub fn arb_tool_form() -> impl Strategy<Value = ToolServerForm> {
    (
        ident(),
        text(),
        "https?://[a-z]{1,8}\\.invalid(:[0-9]{2,4})?/mcp",
        prop::collection::btree_map(
            "[A-Za-z][A-Za-z0-9-]{0,10}",
            (prop::option::of("[A-Za-z ]{0,8}"), pick())
                .prop_map(|(prefix, secret)| HeaderForm { prefix, secret }),
            0..3,
        ),
        prop::collection::vec("[a-z][a-z0-9_-]{0,10}", 0..4),
        any::<bool>(),
        prop::option::of(prop::collection::vec("[a-z]{1,8}", 1..4)),
        any::<bool>(),
        prop::collection::vec("[a-z]{1,8}[*]?", 0..3),
    )
        .prop_map(
            |(name, title, url, headers, tools, optional, when, files, require_approval)| {
                ToolServerForm {
                    name,
                    title,
                    url,
                    headers,
                    tools,
                    optional,
                    when: when.map(|keywords| aap_forms::WhenForm { keywords }),
                    files,
                    require_approval,
                }
            },
        )
}

// ------------------------------------------------------------------ JSON

/// Every string leaf of a JSON value (not the member names).
pub fn string_leaves(value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::String(s) => {
            out.insert(s.clone());
        }
        Value::Array(a) => a.iter().for_each(|v| string_leaves(v, out)),
        Value::Object(m) => m.values().for_each(|v| string_leaves(v, out)),
        _ => {}
    }
}

/// Set the value at a JSON pointer (the parent must exist).
pub fn set(doc: &mut Value, pointer: &str, value: Value) {
    let (parent, last) = pointer.rsplit_once('/').unwrap();
    let parent = if parent.is_empty() {
        doc
    } else {
        doc.pointer_mut(parent).unwrap()
    };
    match parent {
        Value::Object(m) => {
            m.insert(last.to_owned(), value);
        }
        other => panic!("{pointer}: the parent is {other}"),
    }
}

pub fn remove(doc: &mut Value, pointer: &str) {
    let (parent, last) = pointer.rsplit_once('/').unwrap();
    let parent = if parent.is_empty() {
        Some(doc)
    } else {
        doc.pointer_mut(parent)
    };
    if let Some(Value::Object(m)) = parent {
        m.remove(last);
    }
}

pub fn j<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap()
}

pub fn example_json_of_a_coder_form() -> Value {
    json!({
        "name": "coder-me",
        "title": "Coder (me)",
        "description": "Coding task to verified pull request.",
        "tags": ["coding", "git"],
        "suspend": false,
        "model": { "endpoint": "gateway", "model": "coding-model" },
        "toolServers": ["websearch"],
        "allowInsecureHttp": true,
        "image": null,
        "audience": ["agent.use:coder-me"],
        "agent": {
            "kind": "coder",
            "github": {
                "appId": "Iv1.example",
                "privateKey": { "secret": "github-app", "key": "private-key.pem" },
                "owners": ["stephane-segning"]
            },
            "createRepoOwners": [],
            "workers": 2,
            "prDraft": true,
            "opencodeModel": "coding-model"
        }
    })
}
