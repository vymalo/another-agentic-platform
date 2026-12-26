//! The folder defaults' variables and files (`defaults.folder.extraEnv`, `secretEnv`, `files`): what a deployment gives
//! every folder agent so that it answers the deployment's own callers, such as a signed wire. A form never sets them.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::collections::BTreeMap;

use aap_api::{SecretEnv, SecretKeyRef};
use aap_forms::{
    AgentKind, AgentKindForm, Defaults, FolderDefaults, ImagePolicy, Referents, load_agent,
    to_resources, validate_agent,
};
use aap_ports::Kind;
use support::*;

/// The settings of a signed wire, as a deployment would give them (names only; no value is a secret).
fn signed_wire() -> FolderDefaults {
    FolderDefaults {
        resources: None,
        extra_env: [
            ("A2A_BINDINGS".to_owned(), "signed".to_owned()),
            ("IDENTITY_MODE".to_owned(), "stamp".to_owned()),
            (
                "MCP_CA_FILE".to_owned(),
                "/etc/adam/agent/.mcp-ca.pem".to_owned(),
            ),
        ]
        .into(),
        secret_env: vec![SecretEnv {
            name: "VERIFY_REDIS_URL".to_owned(),
            secret_ref: SecretKeyRef {
                name: "verify-redis".to_owned(),
                key: "url".to_owned(),
            },
        }],
        files: [(
            ".mcp-ca.pem".to_owned(),
            "-----BEGIN CERTIFICATE-----\nsample\n-----END CERTIFICATE-----\n".to_owned(),
        )]
        .into(),
    }
}

fn with_signed_wire() -> Defaults {
    let mut d = defaults();
    d.folder = signed_wire();
    d
}

fn externals() -> Referents {
    aap_forms::externals(
        &[stored(
            Kind::ModelEndpoint,
            "gateway",
            model_form("gateway").draft().spec,
            true,
        )],
        &[stored(
            Kind::ToolProvider,
            "websearch",
            tool_form("websearch").draft().spec,
            true,
        )],
        None,
        &RUN_POD_CLASSES
            .iter()
            .map(|c| (*c).to_owned())
            .collect::<Vec<_>>(),
    )
}

#[test]
fn by_default_a_folder_agent_gets_no_variable_and_no_file_of_the_deployment() {
    let d = defaults();
    assert_eq!(d.folder.extra_env, BTreeMap::new());
    assert!(d.folder.secret_env.is_empty());
    assert!(d.folder.files.is_empty());
    let form = folder_form("chat");
    let r = to_resources(&form, &d.deployment_for(AgentKind::Folder, "chat"), NS);
    assert!(r.config.spec.extra_env.is_empty());
    assert!(r.config.spec.secret_env.is_empty());
    let files = r
        .config
        .spec
        .harness
        .adam
        .unwrap()
        .agent
        .folder
        .unwrap()
        .files
        .unwrap();
    assert!(files.keys().all(|p| !p.starts_with('.')), "{files:?}");
}

#[test]
fn a_new_folder_agent_gets_the_signed_wire_of_the_defaults() {
    let d = with_signed_wire();
    assert!(d.check().is_empty(), "{:?}", d.check());
    let form = folder_form("chat");
    let r = to_resources(&form, &d.deployment_for(AgentKind::Folder, "chat"), NS);
    assert_eq!(r.config.spec.extra_env["A2A_BINDINGS"], "signed");
    assert_eq!(r.config.spec.extra_env["IDENTITY_MODE"], "stamp");
    assert_eq!(r.config.spec.secret_env.len(), 1);
    assert_eq!(r.config.spec.secret_env[0].name, "VERIFY_REDIS_URL");
    assert_eq!(r.config.spec.secret_env[0].secret_ref.name, "verify-redis");
    let files = r
        .config
        .spec
        .harness
        .adam
        .unwrap()
        .agent
        .folder
        .unwrap()
        .files
        .unwrap();
    assert!(files.contains_key(".mcp-ca.pem"));
    assert!(files.contains_key("instructions.md"));
}

#[test]
fn a_variable_may_name_the_agent_it_is_for() {
    let mut d = with_signed_wire();
    let card = "http://{name}.agents.svc:8080/.well-known/agent-card.json";
    d.folder
        .extra_env
        .insert("PERSON_AUDIENCE".to_owned(), card.to_owned());
    for name in ["chat", "coder-me"] {
        let env = d.deployment_for(AgentKind::Folder, name).extra_env;
        assert_eq!(
            env["PERSON_AUDIENCE"],
            format!("http://{name}.agents.svc:8080/.well-known/agent-card.json")
        );
        assert_eq!(env["A2A_BINDINGS"], "signed");
    }
}

#[test]
fn a_coder_and_an_a2a_image_never_get_the_folder_defaults() {
    let d = with_signed_wire();
    for kind in [AgentKind::Coder, AgentKind::A2a] {
        let dep = d.deployment_for(kind, "x");
        assert!(dep.extra_env.is_empty(), "{kind:?}");
        assert!(dep.secret_env.is_empty(), "{kind:?}");
        assert!(dep.folder_files.is_empty(), "{kind:?}");
    }
}

#[test]
fn a_folder_agent_with_the_defaults_reads_back_as_its_form_and_its_deployment_part() {
    let d = with_signed_wire();
    let form = folder_form("chat");
    let deployment = d.deployment_for(AgentKind::Folder, "chat");
    let r = to_resources(&form, &deployment, NS);
    let loaded = load_agent(&agent_of(&r, true));
    let view = loaded
        .form()
        .unwrap_or_else(|| panic!("{:?}", loaded.reasons()));
    assert_eq!(
        view.form, form,
        "the form holds none of the deployment's files"
    );
    assert_eq!(view.deployment, deployment);
    let AgentKindForm::Folder(f) = &view.form.agent else {
        panic!("a folder agent");
    };
    assert!(!f.files.contains_key(".mcp-ca.pem"));
}

#[test]
fn the_signed_wire_passes_the_operators_check() {
    let d = with_signed_wire();
    let form = folder_form("chat");
    validate_agent(
        &form,
        &d.deployment_for(AgentKind::Folder, "chat"),
        NS,
        &externals(),
        &offered(),
        &ImagePolicy::any_registry(),
    )
    .unwrap();
}

#[test]
fn a_form_may_not_hold_a_file_of_the_deployment() {
    let d = with_signed_wire();
    let mut form = folder_form("chat");
    let AgentKindForm::Folder(f) = &mut form.agent else {
        panic!("a folder agent");
    };
    f.files.insert(".mcp-ca.pem".to_owned(), "mine".to_owned());
    let errors = validate_agent(
        &form,
        &d.deployment_for(AgentKind::Folder, "chat"),
        NS,
        &externals(),
        &offered(),
        &ImagePolicy::any_registry(),
    )
    .unwrap_err();
    assert!(
        errors.iter().any(|e| e.field == "agent.files[.mcp-ca.pem]"),
        "{errors:?}"
    );
    // A dotfile below the top of the folder is the form's, as before.
    let mut form = folder_form("chat");
    let AgentKindForm::Folder(f) = &mut form.agent else {
        panic!("a folder agent");
    };
    f.files.insert("skills/.keep".to_owned(), String::new());
    assert!(aap_forms::is_deployment_file(".mcp-ca.pem"));
    assert!(!aap_forms::is_deployment_file("skills/.keep"));
    assert!(!aap_forms::is_deployment_file(".."));
}

#[test]
fn an_operator_owned_variable_in_the_defaults_is_refused_at_start() {
    let mut d = with_signed_wire();
    d.folder
        .extra_env
        .insert("MODEL_BASE_URL".to_owned(), "https://x.invalid".to_owned());
    assert!(!d.check().is_empty());
}

#[test]
fn the_check_refuses_each_mistake_of_the_folder_defaults() {
    type Change = Box<dyn Fn(&mut FolderDefaults)>;
    let cases: Vec<(&str, Change)> = vec![
        (
            "a file not at the top",
            Box::new(|f| {
                f.files.insert("sub/.x".to_owned(), String::new());
            }),
        ),
        (
            "a file whose name does not start with a dot",
            Box::new(|f| {
                f.files.insert("ca.pem".to_owned(), String::new());
            }),
        ),
        (
            "files over 64 KiB",
            Box::new(|f| {
                f.files.insert(".big".to_owned(), "x".repeat(64 * 1024));
            }),
        ),
        (
            "a name in extraEnv and secretEnv",
            Box::new(|f| {
                f.extra_env
                    .insert("VERIFY_REDIS_URL".to_owned(), "x".to_owned());
            }),
        ),
        (
            "a secret variable named twice",
            Box::new(|f| {
                let again = f.secret_env[0].clone();
                f.secret_env.push(again);
            }),
        ),
        (
            "a secret variable with no key",
            Box::new(|f| f.secret_env[0].secret_ref.key.clear()),
        ),
    ];
    for (what, change) in cases {
        let mut f = signed_wire();
        change(&mut f);
        assert!(!f.problems().is_empty(), "{what}");
        let mut d = defaults();
        d.folder = f;
        assert!(!d.check().is_empty(), "{what}");
    }
    assert!(signed_wire().problems().is_empty());
}

#[test]
fn the_configuration_file_reads_the_folder_defaults() {
    let yaml = r#"
resources: null
extraEnv: { A2A_BINDINGS: signed }
secretEnv: [{ name: VERIFY_REDIS_URL, secretRef: { name: verify-redis, key: url } }]
files: { .mcp-ca.pem: "pem" }
"#;
    let f: FolderDefaults = serde_yaml::from_str(yaml).unwrap();
    assert_eq!(f.extra_env["A2A_BINDINGS"], "signed");
    assert_eq!(f.secret_env[0].secret_ref.key, "url");
    assert_eq!(f.files[".mcp-ca.pem"], "pem");
    assert!(serde_yaml::from_str::<FolderDefaults>("envv: {}").is_err());
}
