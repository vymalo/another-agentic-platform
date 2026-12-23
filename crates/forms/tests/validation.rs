//! Validation: the screens' rules and the operator's, each error with its form field.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use aap_forms::{
    AgentForm, AgentKind, AgentKindForm, BaseUrlForm, Deployment, FormError, FormTarget,
    HeaderForm, ImagePolicy, ModelChoice, ModelEndpointForm, OfferedKeys, Referents, SecretPick,
    ToolServerForm, from_object_errors, validate_agent, validate_model, validate_tool_server,
};
use aap_ports::{FieldError, Kind, OfferedSecret};
use proptest::prelude::*;
use serde_json::json;
use support::*;

fn externals() -> Referents {
    externals_offering(&classes())
}

fn externals_offering(classes: &[String]) -> Referents {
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
        classes,
    )
}

/// The size classes of the sample deployment, as the API hands them to `externals`.
fn classes() -> Vec<String> {
    RUN_POD_CLASSES.iter().map(|c| (*c).to_owned()).collect()
}

fn deployment(kind: AgentKind, name: &str) -> Deployment {
    defaults().deployment_for(kind, name)
}

fn check(form: &AgentForm) -> Result<aap_forms::Resources, Vec<FormError>> {
    validate_agent(
        form,
        &deployment(form.kind(), &form.name),
        NS,
        &externals(),
        &offered(),
        &ImagePolicy::any_registry(),
    )
}

fn field_names<T>(result: Result<T, Vec<FormError>>) -> Vec<String> {
    match result {
        Ok(_) => Vec::new(),
        Err(errors) => errors.into_iter().map(|e| e.field).collect(),
    }
}

fn fields(result: Result<aap_forms::Resources, Vec<FormError>>) -> Vec<String> {
    field_names(result)
}

fn coder_settings(form: &mut AgentForm) -> &mut aap_forms::CoderSettings {
    match &mut form.agent {
        AgentKindForm::Coder(c) => c,
        AgentKindForm::Folder(_) | AgentKindForm::A2a(_) => panic!("not a coder"),
    }
}

/// The model of a coder or a folder agent: every form of those kinds has one.
fn model_mut(form: &mut AgentForm) -> &mut aap_forms::ModelChoice {
    form.model.as_mut().expect("a coder has a model")
}

fn folder_files(form: &mut AgentForm) -> &mut std::collections::BTreeMap<String, String> {
    match &mut form.agent {
        AgentKindForm::Folder(f) => &mut f.files,
        AgentKindForm::Coder(_) | AgentKindForm::A2a(_) => panic!("not a folder"),
    }
}

// --------------------------------------------------------------- valid forms

#[test]
fn the_example_forms_are_valid_and_the_operator_resolves_them() {
    for form in [coder_form("coder-me"), folder_form("chat")] {
        let resources = check(&form).unwrap_or_else(|e| panic!("{e:?}"));
        // What the dashboard accepts, the operator can run: the same objects resolve into a runtime.
        let resolved = aap_domain::resolve(
            &resources.service,
            &resources.config,
            &externals().externals,
            aap_ports::OwnerHandle::none(),
        );
        assert!(resolved.is_ok(), "{:?}", resolved.err());
    }
}

/// The dashboard and the operator agree: an agent the dashboard accepts resolves. **And the property is not vacuous**:
/// the cases that were accepted are counted, and a minimum of them is required, so that a generator or a rule that
/// refuses everything fails the test instead of passing it.
#[test]
fn what_the_dashboard_accepts_the_operator_resolves() {
    use proptest::test_runner::TestRunner;
    const CASES: u32 = 256;
    // What is accepted is most of what is generated (the names are valid by construction; what is left out is a
    // bound: a title or a tag over its length, a duplicate). A property over five accepted forms proves nothing.
    const AT_LEAST: usize = 200;
    let accepted = std::cell::Cell::new(0usize);
    let mut runner = TestRunner::new(config(CASES));
    runner
        .run(&arb_agent(), |(mut form, _d)| {
            // A tool server the generated form names must exist, and a coder's secret key must be offered.
            let tools: Vec<_> = form
                .tool_servers
                .iter()
                .map(|n| stored(Kind::ToolProvider, n, tool_form(n).draft().spec, true))
                .collect();
            let models: Vec<_> = form
                .model
                .iter()
                .map(|m| {
                    // `device` holds no key, so its endpoint holds none either.
                    let mut endpoint = model_form(&m.endpoint);
                    if m.auth == Some(aap_api::ModelAuth::Device) {
                        endpoint.api_key = None;
                    }
                    stored(
                        Kind::ModelEndpoint,
                        &m.endpoint,
                        endpoint.draft().spec,
                        true,
                    )
                })
                .collect();
            // The shared objects it names must exist too.
            let shared = |name: &Option<String>, kind, spec: serde_json::Value| {
                name.iter()
                    .map(|n| stored(kind, n, spec.clone(), true))
                    .collect::<Vec<_>>()
            };
            let externals = aap_forms::externals(&models, &tools, None, &classes()).with_reusable(
                &shared(&form.environment, Kind::AgentEnvironment, json!({})),
                &shared(
                    &form.security_profile,
                    Kind::SecurityProfile,
                    json!({ "title": "Strict" }),
                ),
                &shared(&form.tool_universe, Kind::ToolUniverse, json!({})),
                &shared(
                    &form.policy,
                    Kind::AccessPolicy,
                    json!({ "title": "Staff", "audience": ["*"] }),
                ),
            );
            let offer: Vec<OfferedSecret> = form
                .secret_picks()
                .iter()
                .map(|(_, p)| offer(&p.secret, &p.key))
                .collect();
            let offered = OfferedKeys::from_offered(aap_ports::OFFER_LABEL, &offer);
            // The tool servers of the sample are plain http; an A2A image gets no tools at all.
            if form.kind() != AgentKind::A2a && form.tool_universe.is_none() {
                form.allow_insecure_http = true;
            }
            let deployment = defaults()
                .deployment_for(form.kind(), &form.name)
                .without_referenced(&form);
            if let Ok(resources) = validate_agent(
                &form,
                &deployment,
                NS,
                &externals,
                &offered,
                &ImagePolicy::any_registry(),
            ) {
                accepted.set(accepted.get() + 1);
                let resolved = aap_domain::resolve(
                    &resources.service,
                    &resources.config,
                    &externals.externals,
                    aap_ports::OwnerHandle::none(),
                );
                prop_assert!(resolved.is_ok(), "{:?}", resolved.err());
            }
            Ok(())
        })
        .unwrap();
    assert!(
        accepted.get() >= AT_LEAST,
        "only {} of {CASES} generated forms were accepted: the property is nearly vacuous",
        accepted.get()
    );
}

proptest! {
    #![proptest_config(config(128))]

    /// Every error says where: a field of the form, or a deployment field, and a form with none is not refused.
    #[test]
    fn every_error_has_a_field((form, d) in arb_agent(), noise in 0usize..8) {
        let mut form = form;
        // Make the form wrong in one more way, by position.
        match noise {
            0 => form.name = "Bad Name".to_owned(),
            1 => form.title = String::new(),
            // A model that is not there — and, on an A2A image, a model at all.
            2 => form.model = Some(aap_forms::ModelChoice {
                endpoint: "nothere".to_owned(),
                model: "m".to_owned(),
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
            3 => form.audience = Some(vec!["a b".to_owned()]),
            4 => form.image = Some("has space".to_owned()),
            5 => { form.tool_servers.insert("missing".to_owned()); }
            6 => form.tags = vec!["Bad".to_owned()],
            _ => form.tags = vec!["ok".to_owned(), "ok".to_owned()],
        }
        let result = validate_agent(&form, &d, NS, &Referents::default(), &OfferedKeys::default(), &ImagePolicy::any_registry());
        let errors = result.err().unwrap_or_default();
        prop_assert!(!errors.is_empty());
        for e in &errors {
            prop_assert!(!e.field.is_empty(), "an error without a field: {e}");
            prop_assert!(!e.message.is_empty());
        }
    }
}

// ----------------------------------------------------------------- the fields

#[test]
fn each_rule_of_the_coder_screen_names_its_field() {
    type Change = Box<dyn Fn(&mut AgentForm)>;
    let table: Vec<(&str, &str, Change)> = vec![
        (
            "a name with a capital",
            "name",
            Box::new(|f| f.name = "Coder".into()),
        ),
        (
            "a name of one character",
            "name",
            Box::new(|f| f.name = "a".into()),
        ),
        (
            "a name of 41 characters",
            "name",
            Box::new(|f| f.name = "a".repeat(41)),
        ),
        (
            "a name that ends with a dash",
            "name",
            Box::new(|f| f.name = "coder-".into()),
        ),
        ("no title", "title", Box::new(|f| f.title = "  ".into())),
        (
            "a title of 81 characters",
            "title",
            Box::new(|f| f.title = "t".repeat(81)),
        ),
        (
            "a description of 501",
            "description",
            Box::new(|f| f.description = Some("d".repeat(501))),
        ),
        (
            "17 tags",
            "tags",
            Box::new(|f| f.tags = (0..17).map(|i| format!("t{i}")).collect()),
        ),
        (
            "a tag with a capital",
            "tags[1]",
            Box::new(|f| f.tags = vec!["ok".into(), "Bad".into()]),
        ),
        (
            "a tag twice",
            "tags[1]",
            Box::new(|f| f.tags = vec!["ok".into(), "ok".into()]),
        ),
        (
            "no endpoint",
            "model.endpoint",
            Box::new(|f| model_mut(f).endpoint = String::new()),
        ),
        (
            "an endpoint that is not a name",
            "model.endpoint",
            Box::new(|f| model_mut(f).endpoint = "Bad Name".into()),
        ),
        (
            "an endpoint that is not there",
            "model.endpoint",
            Box::new(|f| model_mut(f).endpoint = "nothere".into()),
        ),
        (
            "no alias",
            "model.model",
            Box::new(|f| model_mut(f).model = String::new()),
        ),
        (
            "a reasoning level the endpoint does not declare",
            "model.reasoningEffort",
            Box::new(|f| model_mut(f).reasoning_effort = Some(aap_api::ReasoningEffort::Max)),
        ),
        (
            "an extra body member the runtime owns",
            "model.extraBody",
            Box::new(|f| {
                model_mut(f).extra_body = Some(std::collections::BTreeMap::from([(
                    "model".to_owned(),
                    serde_json::json!("x"),
                )]));
            }),
        ),
        (
            "an extra body of 65 members",
            "model.extraBody",
            Box::new(|f| {
                model_mut(f).extra_body = Some(
                    (0..65)
                        .map(|i| (format!("k{i}"), serde_json::json!(1)))
                        .collect(),
                );
            }),
        ),
        (
            "a context window of zero",
            "model.contextWindow",
            Box::new(|f| model_mut(f).context_window = Some(0)),
        ),
        (
            "a tool server that is not there",
            "toolServers[zzz]",
            Box::new(|f| {
                f.tool_servers.insert("zzz".into());
            }),
        ),
        (
            "a tool server that is not a name",
            "toolServers[Bad Name]",
            Box::new(|f| {
                f.tool_servers = ["Bad Name".to_owned()].into();
            }),
        ),
        (
            "a plain http server without the box",
            "allowInsecureHttp",
            Box::new(|f| f.allow_insecure_http = false),
        ),
        (
            "33 audience values",
            "audience",
            Box::new(|f| f.audience = Some((0..33).map(|i| format!("a{i}")).collect())),
        ),
        (
            "an audience value with a space",
            "audience[1]",
            Box::new(|f| f.audience = Some(vec!["ok".into(), "a b".into()])),
        ),
        (
            "an audience value of 65 characters",
            "audience[0]",
            Box::new(|f| f.audience = Some(vec!["a".repeat(65)])),
        ),
        (
            "a star beside a value",
            "audience",
            Box::new(|f| f.audience = Some(vec!["*".into(), "x".into()])),
        ),
        (
            "an image with a space",
            "image",
            Box::new(|f| f.image = Some("a b".into())),
        ),
        (
            "an empty image",
            "image",
            Box::new(|f| f.image = Some(String::new())),
        ),
        (
            "no App id",
            "agent.github.appId",
            Box::new(|f| coder_settings(f).github.app_id = " ".into()),
        ),
        (
            "no owners",
            "agent.github.owners",
            Box::new(|f| coder_settings(f).github.owners.clear()),
        ),
        (
            "a star as owner",
            "agent.github.owners[0]",
            Box::new(|f| coder_settings(f).github.owners = vec!["*".into()]),
        ),
        (
            "an owner that is not a login",
            "agent.github.owners[1]",
            Box::new(|f| coder_settings(f).github.owners = vec!["ok".into(), "bad owner".into()]),
        ),
        (
            "an owner twice",
            "agent.github.owners[1]",
            Box::new(|f| coder_settings(f).github.owners = vec!["ok".into(), "ok".into()]),
        ),
        (
            "a repository owner that is not an owner",
            "agent.createRepoOwners[0]",
            Box::new(|f| coder_settings(f).create_repo_owners = vec!["stranger".into()]),
        ),
        (
            "0 runs at once",
            "agent.workers",
            Box::new(|f| coder_settings(f).workers = Some(0)),
        ),
        (
            "17 runs at once",
            "agent.workers",
            Box::new(|f| coder_settings(f).workers = Some(17)),
        ),
        (
            "an empty OpenCode model",
            "agent.opencodeModel",
            Box::new(|f| coder_settings(f).opencode_model = Some(" ".into())),
        ),
        (
            "a size class that is no name",
            "agent.runPodSizeClass",
            Box::new(|f| coder_settings(f).run_pod_size_class = Some("Big Class".into())),
        ),
        (
            "an empty size class",
            "agent.runPodSizeClass",
            Box::new(|f| coder_settings(f).run_pod_size_class = Some(String::new())),
        ),
        (
            "a size class the operator does not have",
            "agent.runPodSizeClass",
            Box::new(|f| coder_settings(f).run_pod_size_class = Some("gigantic".into())),
        ),
        (
            "a key with no Secret",
            "agent.github.privateKey",
            Box::new(|f| coder_settings(f).github.private_key = SecretPick::new("", "k")),
        ),
        (
            "a key that is not offered",
            "agent.github.privateKey",
            Box::new(|f| {
                coder_settings(f).github.private_key = SecretPick::new("other-secret", "k")
            }),
        ),
    ];
    for (what, field, change) in table {
        let mut form = coder_form("coder-me");
        change(&mut form);
        let got = fields(check(&form));
        assert!(
            got.contains(&field.to_owned()),
            "{what}: expected {field} among {got:?}"
        );
    }
}

#[test]
fn each_rule_of_the_folder_screen_names_its_field() {
    type Change = Box<dyn Fn(&mut AgentForm)>;
    let table: Vec<(&str, &str, Change)> = vec![
        (
            "no instructions",
            "agent.files",
            Box::new(|f| {
                folder_files(f).remove("instructions.md");
            }),
        ),
        (
            "an mcp.json",
            "agent.files[mcp.json]",
            Box::new(|f| {
                folder_files(f).insert("mcp.json".into(), "{}".into());
            }),
        ),
        (
            "a nested mcp.json",
            "agent.files[agents/x/mcp.json]",
            Box::new(|f| {
                folder_files(f).insert("agents/x/mcp.json".into(), "{}".into());
            }),
        ),
        (
            "an absolute path",
            "agent.files[/etc/passwd]",
            Box::new(|f| {
                folder_files(f).insert("/etc/passwd".into(), "x".into());
            }),
        ),
        (
            "a path with ..",
            "agent.files[../x.md]",
            Box::new(|f| {
                folder_files(f).insert("../x.md".into(), "x".into());
            }),
        ),
        (
            "a folder over 1 MiB",
            "agent.files",
            Box::new(|f| {
                folder_files(f).insert("big.md".into(), "x".repeat(1 << 20));
            }),
        ),
    ];
    for (what, field, change) in table {
        let mut form = folder_form("chat");
        change(&mut form);
        let got = fields(check(&form));
        assert!(
            got.contains(&field.to_owned()),
            "{what}: expected {field} among {got:?}"
        );
    }
}

#[test]
fn each_rule_of_the_a2a_screen_names_its_field() {
    // K11b: the rules of an image that serves A2A itself, each with the form field to fix.
    fn a2a_settings(form: &mut AgentForm) -> &mut aap_forms::A2aSettings {
        match &mut form.agent {
            AgentKindForm::A2a(a) => a,
            _ => panic!("an a2a form"),
        }
    }
    type Change = Box<dyn Fn(&mut AgentForm)>;
    let table: Vec<(&str, &str, Change)> = vec![
        (
            "no image",
            "agent.image",
            Box::new(|f| a2a_settings(f).image = String::new()),
        ),
        (
            "an image with a space",
            "agent.image",
            Box::new(|f| a2a_settings(f).image = "has space".into()),
        ),
        (
            "port zero",
            "agent.port",
            Box::new(|f| a2a_settings(f).port = 0),
        ),
        (
            "port 65536",
            "agent.port",
            Box::new(|f| a2a_settings(f).port = 65536),
        ),
        (
            "a card path that is not a path",
            "agent.cardPath",
            Box::new(|f| a2a_settings(f).card_path = "card.json".into()),
        ),
        (
            "a card path with a query",
            "agent.cardPath",
            Box::new(|f| a2a_settings(f).card_path = "/card?x=1".into()),
        ),
        (
            "a health path with a space",
            "agent.healthPath",
            Box::new(|f| a2a_settings(f).health_path = "/health z".into()),
        ),
        (
            "a variable name that is not one",
            "agent.env[0].name",
            Box::new(|f| a2a_settings(f).env[0].name = "1LOG".into()),
        ),
        (
            "a variable named twice",
            "agent.env[1].name",
            Box::new(|f| {
                let a = a2a_settings(f);
                a.env[1].name = a.env[0].name.clone();
            }),
        ),
        (
            "a variable with a value and a secret",
            "agent.env[0]",
            Box::new(|f| {
                a2a_settings(f).env[0].secret = Some(SecretPick::new("a2a-secrets", "API_TOKEN"));
            }),
        ),
        (
            "a variable with neither",
            "agent.env[0]",
            Box::new(|f| a2a_settings(f).env[0].value = None),
        ),
        (
            "a variable that names a key that is not offered",
            "agent.env[1].secret",
            Box::new(|f| {
                a2a_settings(f).env[1].secret = Some(SecretPick::new("not-offered", "K"));
            }),
        ),
        (
            "a model, which an A2A image has none of",
            "model",
            Box::new(|f| {
                f.model = Some(ModelChoice {
                    endpoint: "gateway".into(),
                    model: "chat-model".into(),
                    extra_body: None,
                    echo_reasoning: None,
                    context_window: None,
                    auth: None,
                    wire: None,
                    reasoning_effort: None,
                    oauth: None,
                    input_modalities: None,
                    prompt_cache_key: None,
                })
            }),
        ),
        (
            "the agent's own image, which is the adam-rs one",
            "image",
            Box::new(|f| f.image = Some("registry.invalid/agent:tag".into())),
        ),
        (
            "a tool server, which the platform does not give it",
            "toolServers",
            Box::new(|f| {
                f.tool_servers.insert("websearch".into());
            }),
        ),
        (
            "a plain http allowance, which is about tools",
            "allowInsecureHttp",
            Box::new(|f| f.allow_insecure_http = true),
        ),
    ];
    for (what, field, change) in table {
        let mut form = a2a_form("a2a");
        change(&mut form);
        let got = fields(check(&form));
        assert!(
            got.contains(&field.to_owned()),
            "{what}: expected {field} among {got:?}"
        );
    }
    // And the untouched form is accepted.
    assert!(
        check(&a2a_form("a2a")).is_ok(),
        "{:?}",
        fields(check(&a2a_form("a2a")))
    );
}

#[test]
fn every_error_is_reported_at_once_and_a_field_is_reported_once() {
    let mut form = coder_form("Coder");
    form.title.clear();
    model_mut(&mut form).endpoint = "nothere".into();
    coder_settings(&mut form).workers = Some(99);
    let errors = check(&form).unwrap_err();
    let names: Vec<&str> = errors.iter().map(|e| e.field.as_str()).collect();
    for expected in ["name", "title", "model.endpoint", "agent.workers"] {
        assert!(names.contains(&expected), "{expected} in {names:?}");
    }
    let mut seen = std::collections::BTreeSet::new();
    for n in &names {
        assert!(seen.insert(*n), "{n} twice in {names:?}");
    }
    // The name rule of the screen, not the operator's weaker one (a DNS label of 52): one error, ours.
    let name = errors.iter().find(|e| e.field == "name").unwrap();
    assert!(name.message.contains("2 to 40"), "{name}");
}

#[test]
fn an_error_of_a_referent_is_on_the_field_that_names_it_and_says_which_object() {
    // The ModelEndpoint is there and its address is not valid: the person edits it on the Models screen,
    // and the agent form says which object to go to.
    let mut bad = model_form("gateway");
    bad.base_url = BaseUrlForm::Value("ftp://x.invalid/v1".into());
    let externals = aap_forms::externals(
        &[stored(
            Kind::ModelEndpoint,
            "gateway",
            bad.draft().spec,
            true,
        )],
        &[stored(
            Kind::ToolProvider,
            "websearch",
            tool_form("websearch").draft().spec,
            true,
        )],
        None,
        &[],
    );
    let form = coder_form("coder-me");
    let errors = validate_agent(
        &form,
        &deployment(AgentKind::Coder, "coder-me"),
        NS,
        &externals,
        &offered(),
        &ImagePolicy::any_registry(),
    )
    .unwrap_err();
    let e = errors.iter().find(|e| e.field == "model.endpoint").unwrap();
    assert!(e.message.contains("ModelEndpoint gateway"), "{e}");
}

#[test]
fn an_error_in_the_deployments_part_is_on_a_deployment_field() {
    let form = coder_form("coder-me");
    let mut d = deployment(AgentKind::Coder, "coder-me");
    d.store.postgres.cnpg.as_mut().unwrap().instances = 0;
    d.a2a_bearer = None;
    d.coder.git_author = Some(aap_api::GitAuthor {
        name: String::new(),
        email: String::new(),
    });
    d.github_mcp = Some(aap_api::GithubMcp {
        sidecar: true,
        port: 0,
        host: None,
    });
    let got = fields(validate_agent(
        &form,
        &d,
        NS,
        &externals(),
        &offered(),
        &ImagePolicy::any_registry(),
    ));
    for expected in [
        "deployment.store",
        "deployment.a2aBearer",
        "deployment.coder.gitAuthor",
        "deployment.githubMcp",
    ] {
        assert!(got.contains(&expected.to_owned()), "{expected} in {got:?}");
    }
}

#[test]
fn the_offered_key_is_the_guard() {
    // AD-030: a key that no labelled ExternalSecret offers is refused, on the field that names it, and the message says what to add.
    let form = coder_form("coder-me");
    let nothing = OfferedKeys::from_offered("agents.vymalo.com/offer", &[]);
    let errors = validate_agent(
        &form,
        &deployment(AgentKind::Coder, "coder-me"),
        NS,
        &externals(),
        &nothing,
        &ImagePolicy::any_registry(),
    )
    .unwrap_err();
    let e = errors
        .iter()
        .find(|e| e.field == "agent.github.privateKey")
        .unwrap();
    assert!(e.message.contains("agents.vymalo.com/offer"), "{e}");
    assert!(e.message.contains("github-app"), "{e}");
    // The right Secret and another key: not offered. Another Secret and the right key: not offered either.
    for pick in [
        SecretPick::new("github-app", "other.pem"),
        SecretPick::new("other", "private-key.pem"),
    ] {
        let mut f = coder_form("coder-me");
        coder_settings(&mut f).github.private_key = pick;
        assert!(fields(check(&f)).contains(&"agent.github.privateKey".to_owned()));
    }
    // A folder agent names no secret: nothing is offered, nothing is refused.
    assert!(
        validate_agent(
            &folder_form("chat"),
            &deployment(AgentKind::Folder, "chat"),
            NS,
            &externals(),
            &nothing,
            &ImagePolicy::any_registry()
        )
        .is_ok()
    );
}

#[test]
fn a_secret_made_with_data_from_takes_any_key_of_valid_syntax_and_a_listed_one_takes_only_its_own()
{
    // `github-app` lists `private-key.pem`; `fetched` has a `dataFrom`, so none of its keys is known.
    let offered = OfferedKeys::from_offered(
        aap_ports::OFFER_LABEL,
        &[
            offer("github-app", "private-key.pem"),
            offer_any_key("fetched"),
        ],
    );
    assert!(offered.takes_any_key("fetched") && !offered.takes_any_key("github-app"));
    assert_eq!(offered.len(), 2);
    for key in [
        "private-key.pem",
        "ANY_KEY",
        "a.b-c_d",
        "0",
        &"k".repeat(253),
        "...x",
    ] {
        let pick = SecretPick::new("fetched", key);
        if key == "...x" {
            assert!(!offered.contains(&pick), "{key}: starts with ..");
        } else {
            assert!(offered.contains(&pick), "{key}");
        }
    }
    for key in [
        "",
        ".",
        "..",
        "..x",
        "has space",
        "a/b",
        "a=b",
        "é",
        "line\nbreak",
        &"k".repeat(254),
    ] {
        assert!(
            !offered.contains(&SecretPick::new("fetched", key)),
            "{key:?}"
        );
    }
    // The Secret that lists its keys takes only those, and another Secret takes none.
    assert!(offered.contains(&SecretPick::new("github-app", "private-key.pem")));
    assert!(!offered.contains(&SecretPick::new("github-app", "other.pem")));
    assert!(!offered.contains(&SecretPick::new("unknown", "ANY_KEY")));

    // In a form: accepted, and refused with a message that says what a key is.
    let mut form = coder_form("coder-me");
    coder_settings(&mut form).github.private_key = SecretPick::new("fetched", "TYPED_BY_HAND");
    let check = |form: &AgentForm| {
        validate_agent(
            form,
            &deployment(AgentKind::Coder, "coder-me"),
            NS,
            &externals(),
            &offered,
            &ImagePolicy::any_registry(),
        )
    };
    assert!(check(&form).is_ok(), "{:?}", check(&form).err());
    coder_settings(&mut form).github.private_key = SecretPick::new("fetched", "has space");
    let errors = check(&form).unwrap_err();
    let e = errors
        .iter()
        .find(|e| e.field == "agent.github.privateKey")
        .unwrap();
    assert!(e.message.contains("not the name of a Secret key"), "{e}");
    coder_settings(&mut form).github.private_key = SecretPick::new("github-app", "other.pem");
    let errors = check(&form).unwrap_err();
    assert!(
        errors
            .iter()
            .any(|e| e.message.contains("not an offered Secret key")),
        "{errors:?}"
    );
}

#[test]
fn a_form_that_names_a_secret_says_so_for_the_permission() {
    // `platform:secrets.pick` is needed by any write whose body names a secret key (§60a).
    let coder = coder_form("coder-me");
    assert!(coder.names_a_secret());
    assert_eq!(coder.secret_picks()[0].0, "agent.github.privateKey");
    assert!(!folder_form("chat").names_a_secret());
    assert!(
        model_form("m")
            .secret_picks()
            .iter()
            .map(|(f, _)| f.as_str())
            .eq(["apiKey", "baseUrl.secret"])
    );
    let mut by_value = model_form("m");
    by_value.base_url = BaseUrlForm::Value("https://x.invalid/v1".into());
    assert_eq!(by_value.secret_picks().len(), 1);
    assert_eq!(
        tool_form("t").secret_picks()[0].0,
        "headers[Authorization].secret"
    );
    let mut none = tool_form("t");
    none.headers.clear();
    assert!(none.secret_picks().is_empty());
}

#[test]
fn an_edit_cannot_change_the_name_or_the_kind() {
    let coder = coder_form("coder-me");
    assert!(aap_forms::check_replace(&coder, &coder).is_empty());
    let mut renamed = coder.clone();
    renamed.name = "other".into();
    assert_eq!(aap_forms::check_replace(&coder, &renamed)[0].field, "name");
    let mut folder = folder_form("coder-me");
    folder.name = "coder-me".into();
    let errors = aap_forms::check_replace(&coder, &folder);
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].field, "agent.kind");
    // Everything else of an edit is free.
    let mut edited = coder.clone();
    edited.title = "Another title".into();
    edited.suspend = true;
    assert!(aap_forms::check_replace(&coder, &edited).is_empty());
}

// --------------------------------------------------------- the mapping of objects

#[test]
fn what_an_api_server_refuses_is_named_by_the_field_of_the_form() {
    let form = coder_form("coder-me");
    let at = |field: &str, message: &str| {
        let (kind, path) = field.split_once(' ').unwrap();
        let kind = match kind {
            "AgentService" => Kind::AgentService,
            "AgentConfig" => Kind::AgentConfig,
            "ModelEndpoint" => Kind::ModelEndpoint,
            _ => Kind::ToolProvider,
        };
        from_object_errors(
            FormTarget::Agent(&form),
            &[FieldError::new(kind, path, message)],
        )
        .remove(0)
    };
    let cases = [
        ("AgentService spec.access.audience", "audience"),
        ("AgentService spec.access.audience[2]", "audience[2]"),
        ("AgentService spec.registry.title", "title"),
        ("AgentService spec.suspend", "suspend"),
        ("AgentService spec.scaling.idleTimeout", "idleTimeout"),
        ("AgentConfig spec.model", "model"),
        (
            "AgentConfig spec.tools.mcpServers[websearch]",
            "toolServers[websearch]",
        ),
        (
            "AgentConfig spec.tools.mcpServers[websearch].providerRef",
            "toolServers[websearch]",
        ),
        (
            "AgentConfig spec.harness.adam.coder.github.app",
            "agent.github",
        ),
        (
            "AgentConfig spec.harness.adam.coder.github.app.owners",
            "agent.github.owners",
        ),
        ("AgentConfig spec.environment.image.ref", "image"),
        ("AgentService spec.store.postgres", "deployment.store"),
        ("AgentConfig spec.security", "deployment.security"),
    ];
    for (object, field) in cases {
        assert_eq!(at(object, "refused").field, field, "{object}");
    }
    // A place the form has no field for keeps its place in the message: no error is without one.
    let e = at("AgentService spec.scaling.workers", "refused");
    assert_eq!(e.field, "");
    assert!(
        e.message.contains("AgentService spec.scaling.workers"),
        "{e}"
    );
    // The shared kinds.
    let m = from_object_errors(
        FormTarget::Model,
        &[FieldError::new(Kind::ModelEndpoint, "spec.baseUrl", "x")],
    );
    assert_eq!(m[0].field, "baseUrl");
    let t = from_object_errors(
        FormTarget::ToolServer,
        &[FieldError::new(
            Kind::ToolProvider,
            "spec.mcp.headers[Authorization].secretRef",
            "x",
        )],
    );
    assert_eq!(t[0].field, "headers[Authorization].secret");
}

// ----------------------------------------------------------------------- models

#[test]
fn each_rule_of_the_models_screen_names_its_field() {
    let ok = validate_model(&model_form("gateway"), NS, &offered());
    assert!(ok.is_ok(), "{:?}", ok.err());
    type Change = Box<dyn Fn(&mut ModelEndpointForm)>;
    let table: Vec<(&str, &str, Change)> = vec![
        ("a capital", "name", Box::new(|f| f.name = "Gateway".into())),
        (
            "64 characters",
            "name",
            Box::new(|f| f.name = "a".repeat(64)),
        ),
        ("no title", "title", Box::new(|f| f.title = String::new())),
        (
            "a title of 129",
            "title",
            Box::new(|f| f.title = "t".repeat(129)),
        ),
        (
            "a scheme",
            "baseUrl.value",
            Box::new(|f| f.base_url = BaseUrlForm::Value("ftp://x.invalid/v1".into())),
        ),
        (
            "not a URL",
            "baseUrl.value",
            Box::new(|f| f.base_url = BaseUrlForm::Value("nonsense".into())),
        ),
        (
            "a user",
            "baseUrl.value",
            Box::new(|f| f.base_url = BaseUrlForm::Value("https://u:p@x.invalid/v1".into())),
        ),
        (
            "a query",
            "baseUrl.value",
            Box::new(|f| f.base_url = BaseUrlForm::Value("https://x.invalid/v1?key=1".into())),
        ),
        (
            "a fragment",
            "baseUrl.value",
            Box::new(|f| f.base_url = BaseUrlForm::Value("https://x.invalid/v1#x".into())),
        ),
        (
            "an address key not offered",
            "baseUrl.secret",
            Box::new(|f| f.base_url = BaseUrlForm::Secret(SecretPick::new("s", "k"))),
        ),
        (
            "a blank address key",
            "baseUrl.secret",
            Box::new(|f| f.base_url = BaseUrlForm::Secret(SecretPick::new("", ""))),
        ),
        (
            "an API key not offered",
            "apiKey",
            Box::new(|f| f.api_key = Some(SecretPick::new("s", "k"))),
        ),
        (
            "33 aliases",
            "models",
            Box::new(|f| f.models = (0..33).map(|i| format!("m{i}")).collect()),
        ),
        (
            "a blank alias",
            "models[1]",
            Box::new(|f| f.models = vec!["ok".into(), " ".into()]),
        ),
        (
            "eight reasoning levels for an alias",
            "reasoning[coding-model]",
            Box::new(|f| {
                f.reasoning.insert(
                    "coding-model".into(),
                    aap_api::ReasoningEffort::ALL
                        .iter()
                        .copied()
                        .chain([aap_api::ReasoningEffort::Low])
                        .collect(),
                );
            }),
        ),
        (
            "a reasoning level twice",
            "reasoning[coding-model]",
            Box::new(|f| {
                f.reasoning.insert(
                    "coding-model".into(),
                    vec![aap_api::ReasoningEffort::Low, aap_api::ReasoningEffort::Low],
                );
            }),
        ),
    ];
    for (what, field, change) in table {
        let mut form = model_form("gateway");
        change(&mut form);
        let got = field_names(validate_model(&form, NS, &offered()));
        assert!(
            got.contains(&field.to_owned()),
            "{what}: expected {field} among {got:?}"
        );
    }
}

#[test]
fn a_reasoning_level_the_endpoint_declares_is_accepted_and_one_it_does_not_is_refused() {
    // ADR 0063: the endpoint declares the levels, the agent picks among them; a model with no entry takes none.
    let mut form = coder_form("coder");
    model_mut(&mut form).reasoning_effort = Some(aap_api::ReasoningEffort::Low);
    assert!(check(&form).is_ok(), "{:?}", check(&form).err());
    model_mut(&mut form).reasoning_effort = Some(aap_api::ReasoningEffort::Max);
    assert_eq!(fields(check(&form)), ["model.reasoningEffort"]);
    // The endpoint's `coding-model` declares [none, low]; the folder form's `chat-model` has no entry.
    let mut folder = folder_form("chat");
    folder.model.as_mut().unwrap().reasoning_effort = Some(aap_api::ReasoningEffort::Low);
    assert_eq!(fields(check(&folder)), ["model.reasoningEffort"]);
}

/// AD-084: an endpoint that only agents with `model.auth: injector` or `device` use holds no key.
#[test]
fn a_model_with_no_key_is_saved_and_its_address_is_still_checked() {
    let mut form = model_form("gateway");
    form.api_key = None;
    let object = validate_model(&form, NS, &offered()).unwrap();
    assert_eq!(object.spec.api_key_secret_ref, None);

    form.base_url = BaseUrlForm::Value("https://u:p@x.invalid/v1".into());
    let errors = validate_model(&form, NS, &offered()).unwrap_err();
    let fields: Vec<&str> = errors.iter().map(|e| e.field.as_str()).collect();
    assert_eq!(fields, ["baseUrl.value"]);
}

#[test]
fn an_error_never_quotes_the_address_it_refuses() {
    for url in [
        format!("https://user:{SENTINEL}@x.invalid/v1"),
        format!("https://x.invalid/v1?key={SENTINEL}"),
        format!("ftp://x.invalid/{SENTINEL}"),
    ] {
        let mut form = model_form("gateway");
        form.base_url = BaseUrlForm::Value(url);
        for e in validate_model(&form, NS, &offered()).unwrap_err() {
            assert!(!format!("{e} {e:?}").contains(SENTINEL), "{e}");
        }
        let mut tool = tool_form("websearch");
        tool.url = match &form.base_url {
            BaseUrlForm::Value(v) => v.clone(),
            BaseUrlForm::Secret(_) => unreachable!(),
        };
        for e in validate_tool_server(&tool, NS, &offered()).unwrap_err() {
            assert!(!format!("{e} {e:?}").contains(SENTINEL), "{e}");
        }
    }
}

#[test]
fn an_account_is_an_opaque_id_and_an_error_never_quotes_it() {
    let accepted = [
        "a".to_owned(),
        "sub-123".to_owned(),
        "kc:user/1.2_3".to_owned(),
        "a".repeat(128),
    ];
    for account in accepted {
        let mut form = coder_form("agent");
        form.account = Some(account.clone());
        assert!(check(&form).is_ok(), "{account} was refused");
    }
    let refused = [
        String::new(),
        "a".repeat(129),
        format!("{SENTINEL}@example.invalid"),
        format!("has space {SENTINEL}"),
        format!("{SENTINEL}\u{e9}"),
    ];
    for account in refused {
        let mut form = coder_form("agent");
        form.account = Some(account);
        let errors = check(&form).unwrap_err();
        assert_eq!(
            errors.iter().map(|e| e.field.as_str()).collect::<Vec<_>>(),
            ["account"]
        );
        for e in errors {
            assert!(!format!("{e} {e:?}").contains(SENTINEL), "{e}");
        }
    }
    assert!(check(&coder_form("agent")).is_ok());
}

// ----------------------------------------------------------------- the image

fn with_image(
    policy: &ImagePolicy,
    image: Option<&str>,
) -> Result<aap_forms::Resources, Vec<FormError>> {
    let mut form = coder_form("coder-me");
    form.image = image.map(str::to_owned);
    validate_agent(
        &form,
        &deployment(AgentKind::Coder, "coder-me"),
        NS,
        &externals(),
        &offered(),
        policy,
    )
}

const PINNED: &str = "ghcr.io/vymalo/another-adam-rs/coder:sha-9a1fd4e@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[test]
fn an_agents_own_image_is_pinned_has_no_credentials_and_comes_from_an_allowed_registry() {
    let any = ImagePolicy::any_registry();
    let only = ImagePolicy::only(["ghcr.io"]);
    // A pinned image from an allowed registry, with a tag, a digest or both.
    for image in [
        PINNED,
        "ghcr.io/vymalo/another-adam-rs/coder:sha-9a1fd4e",
        "ghcr.io/vymalo/coder@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    ] {
        assert!(with_image(&only, Some(image)).is_ok(), "{image}");
        assert!(with_image(&any, Some(image)).is_ok(), "{image}");
    }
    // The three references a review found accepted.
    for (image, policy, says) in [
        (
            "user:pw@registry.invalid/a:1",
            &any,
            "no user name or password",
        ),
        ("registry.invalid/a", &any, "tag or a digest"),
        (
            "evil.example/x:1",
            &only,
            "evil.example is not an allowed registry",
        ),
    ] {
        let errors = with_image(policy, Some(image)).unwrap_err();
        assert_eq!(errors.len(), 1, "{image}: {errors:?}");
        assert_eq!(errors[0].field, "image", "{image}");
        assert!(
            errors[0].message.contains(says),
            "{image}: {}",
            errors[0].message
        );
    }
    // No image is the operator's default, whatever the allow-list says.
    for policy in [&any, &only, &ImagePolicy::only(Vec::<String>::new())] {
        assert!(with_image(policy, None).is_ok());
    }
}

#[test]
fn an_empty_allow_list_lets_no_agent_pin_an_image_and_an_absent_one_lets_any_registry() {
    let none = ImagePolicy::only(Vec::<String>::new());
    let errors = with_image(&none, Some(PINNED)).unwrap_err();
    assert_eq!(fields_of(&errors), ["image"]);
    assert!(
        errors[0].message.contains("no agent pin its own image"),
        "{errors:?}"
    );
    assert!(with_image(&ImagePolicy::any_registry(), Some("evil.example/x:1")).is_ok());

    let mut d = defaults();
    assert_eq!(
        d.image_policy(),
        ImagePolicy::any_registry(),
        "absent: any registry"
    );
    d.allowed_image_registries = Some(Vec::new());
    assert_eq!(d.image_policy(), none, "present and empty: none");
    d.allowed_image_registries = Some(vec!["ghcr.io".to_owned()]);
    assert_eq!(d.image_policy(), ImagePolicy::only(["ghcr.io"]));
}

fn fields_of(errors: &[FormError]) -> Vec<&str> {
    errors.iter().map(|e| e.field.as_str()).collect()
}

#[test]
fn an_error_about_an_image_never_quotes_it() {
    for image in [
        format!("user:{SENTINEL}@registry.invalid/a:1"),
        format!("{SENTINEL}@registry.invalid/a:1"),
        format!("registry.invalid/{SENTINEL}"),
        format!("registry.invalid/a:1@{SENTINEL}"),
    ] {
        for policy in [ImagePolicy::any_registry(), ImagePolicy::only(["ghcr.io"])] {
            for e in with_image(&policy, Some(&image)).unwrap_err() {
                assert!(!format!("{e} {e:?}").contains(SENTINEL), "{e}");
            }
        }
    }
}

#[test]
fn the_allowed_registries_are_read_from_the_apis_configuration_and_checked_when_it_starts() {
    let mut d = defaults();
    assert!(d.allowed_image_registries.is_none() && d.check().is_empty());
    d.allowed_image_registries = Some(vec!["ghcr.io".into(), "registry.example:5000".into()]);
    assert!(d.check().is_empty(), "{:?}", d.check());
    d.allowed_image_registries = Some(Vec::new());
    assert!(
        d.check().is_empty(),
        "an empty list is allowed: it is how to forbid images"
    );
    for bad in [
        "https://ghcr.io",
        "ghcr.io/vymalo",
        "",
        "ghcr.io:",
        "a b",
        "ghcr.io@x",
    ] {
        d.allowed_image_registries = Some(vec![bad.to_owned()]);
        let problems = d.check();
        assert!(
            problems
                .iter()
                .any(|p| p.contains("allowedImageRegistries")),
            "{bad:?}: {problems:?}"
        );
    }

    let yaml = "namespace: ns\nstore: { cnpg: { instances: 1, storage: { size: 5Gi } } }\na2aBearer: { name: a, key: K }\n";
    let absent: aap_forms::Defaults = serde_yaml::from_str(yaml).unwrap();
    assert_eq!(absent.allowed_image_registries, None);
    let empty: aap_forms::Defaults =
        serde_yaml::from_str(&format!("{yaml}allowedImageRegistries: []\n")).unwrap();
    assert_eq!(empty.allowed_image_registries, Some(Vec::new()));
    let some: aap_forms::Defaults =
        serde_yaml::from_str(&format!("{yaml}allowedImageRegistries: [ghcr.io]\n")).unwrap();
    assert_eq!(some.image_policy(), ImagePolicy::only(["ghcr.io"]));
}

// ------------------------------------------------------------------ tool servers

#[test]
fn each_rule_of_the_tool_servers_screen_names_its_field() {
    let ok = validate_tool_server(&tool_form("websearch"), NS, &offered());
    assert!(
        ok.is_ok(),
        "a plain http server is the agent's rule, not the server's: {:?}",
        ok.err()
    );
    type Change = Box<dyn Fn(&mut ToolServerForm)>;
    let table: Vec<(&str, &str, Change)> = vec![
        (
            "a capital",
            "name",
            Box::new(|f| f.name = "WebSearch".into()),
        ),
        (
            "32 characters",
            "name",
            Box::new(|f| f.name = "a".repeat(32)),
        ),
        ("no title", "title", Box::new(|f| f.title.clear())),
        ("not a URL", "url", Box::new(|f| f.url = "nonsense".into())),
        (
            "a scheme",
            "url",
            Box::new(|f| f.url = "file:///etc/passwd".into()),
        ),
        (
            "a user",
            "url",
            Box::new(|f| f.url = "https://u:p@x.invalid/mcp".into()),
        ),
        (
            "a query",
            "url",
            Box::new(|f| f.url = "https://x.invalid/mcp?key=1".into()),
        ),
        (
            "a variable in the URL",
            "url",
            Box::new(|f| f.url = "https://x.invalid/${TOKEN}".into()),
        ),
        (
            "a header name that is not a token",
            "headers[bad name]",
            Box::new(|f| {
                let h = f.headers.remove("Authorization").unwrap();
                f.headers.insert("bad name".into(), h);
            }),
        ),
        (
            "a prefix with a variable",
            "headers[Authorization].prefix",
            Box::new(|f| f.headers.get_mut("Authorization").unwrap().prefix = Some("${X}".into())),
        ),
        (
            "a token typed as a prefix",
            "headers[Authorization].prefix",
            Box::new(|f| {
                f.headers.get_mut("Authorization").unwrap().prefix =
                    Some("Bearer sk-live-1234 ".into())
            }),
        ),
        (
            "a scheme without its space",
            "headers[Authorization].prefix",
            Box::new(|f| {
                f.headers.get_mut("Authorization").unwrap().prefix = Some("Bearer".into())
            }),
        ),
        (
            "a key not offered",
            "headers[Authorization].secret",
            Box::new(|f| {
                f.headers.get_mut("Authorization").unwrap().secret = SecretPick::new("s", "K")
            }),
        ),
        (
            "a tool that cannot be named",
            "tools[1]",
            Box::new(|f| f.tools = vec!["ok".into(), "bad tool!".into()]),
        ),
        (
            "a blank tool",
            "tools[0]",
            Box::new(|f| f.tools = vec![" ".into()]),
        ),
        (
            "33 tools",
            "tools",
            Box::new(|f| f.tools = (0..33).map(|i| format!("t{i}")).collect()),
        ),
        (
            "two headers that want one variable from different Secrets",
            "headers",
            Box::new(|f| {
                f.headers.insert(
                    "X-Other".into(),
                    HeaderForm {
                        prefix: None,
                        secret: SecretPick::new("another-secret", "SEARCH_MCP_TOKEN"),
                    },
                );
            }),
        ),
    ];
    let wide = OfferedKeys::from_offered(
        aap_ports::OFFER_LABEL,
        &[
            offer("agent-tools", "SEARCH_MCP_TOKEN"),
            offer("another-secret", "SEARCH_MCP_TOKEN"),
        ],
    );
    for (what, field, change) in table {
        let mut form = tool_form("websearch");
        change(&mut form);
        let got = field_names(validate_tool_server(&form, NS, &wide));
        assert!(
            got.contains(&field.to_owned()),
            "{what}: expected {field} among {got:?}"
        );
    }
}

#[test]
fn a_header_prefix_is_a_scheme_and_a_space_and_an_error_never_quotes_it() {
    let wide = OfferedKeys::from_offered(
        aap_ports::OFFER_LABEL,
        &[offer("agent-tools", "SEARCH_MCP_TOKEN")],
    );
    for ok in [None, Some("Bearer "), Some("Basic "), Some("Token ")] {
        let mut form = tool_form("websearch");
        form.headers.get_mut("Authorization").unwrap().prefix = ok.map(str::to_owned);
        assert!(validate_tool_server(&form, NS, &wide).is_ok(), "{ok:?}");
    }
    for bad in [
        format!("Bearer {SENTINEL} "),
        SENTINEL.to_owned(),
        format!("{SENTINEL} "),
        String::new(),
        " ".to_owned(),
    ] {
        let mut form = tool_form("websearch");
        form.headers.get_mut("Authorization").unwrap().prefix = Some(bad.clone());
        let errors = validate_tool_server(&form, NS, &wide).unwrap_err();
        let e = errors
            .iter()
            .find(|e| e.field == "headers[Authorization].prefix")
            .unwrap_or_else(|| panic!("{bad:?}: {errors:?}"));
        assert!(!format!("{e} {e:?}").contains(SENTINEL), "{e}");
    }
}

#[test]
fn a_form_that_is_logged_does_not_print_the_password_or_the_query_of_its_address() {
    let address = format!("https://user:{SENTINEL}@x.invalid:8443/v1?key={SENTINEL}#{SENTINEL}");
    let mut model = model_form("gateway");
    model.base_url = BaseUrlForm::Value(address.clone());
    let mut tool = tool_form("websearch");
    tool.url = address;
    for shown in [
        format!("{model:?}"),
        format!("{model:#?}"),
        format!("{:?}", model.base_url),
        format!("{tool:?}"),
        format!("{tool:#?}"),
        format!(
            "{:?}",
            aap_forms::ModelEndpointForm::load(&stored(
                Kind::ModelEndpoint,
                "gateway",
                model.draft().spec,
                true
            ))
        ),
    ] {
        assert!(!shown.contains(SENTINEL), "{shown}");
        assert!(
            shown.contains("x.invalid:8443"),
            "the host is still there: {shown}"
        );
    }
    // The form itself is untouched: it is the address that was typed, so that validation can refuse it.
    assert!(matches!(&model.base_url, BaseUrlForm::Value(v) if v.contains(SENTINEL)));
}

// ------------------------------------------------------------------ the access tier ceiling (K1)

#[test]
fn a_form_above_the_deployments_access_tier_ceiling_is_refused_naming_the_field() {
    use aap_api::AccessTierCap::{Auto, Bypass, Edits, Plan};
    let check_under = |ceiling, tier| {
        let mut form = coder_form("coder-me");
        coder_settings(&mut form).max_access_tier = tier;
        validate_agent(
            &form,
            &deployment(form.kind(), &form.name),
            NS,
            &externals().with_max_access_tier(ceiling),
            &offered(),
            &ImagePolicy::any_registry(),
        )
    };
    // the default ceiling is auto: bypass is the deployment's opt-in
    assert_eq!(
        fields(check_under(Auto, Some(Bypass))),
        ["agent.maxAccessTier"]
    );
    assert_eq!(
        fields(check_under(Edits, Some(Auto))),
        ["agent.maxAccessTier"]
    );
    assert_eq!(
        fields(check_under(Plan, Some(Edits))),
        ["agent.maxAccessTier"]
    );
    // at or below it, or none, is a form
    for (ceiling, tier) in [
        (Bypass, Some(Bypass)),
        (Auto, Some(Auto)),
        (Auto, Some(Plan)),
        (Plan, Some(Plan)),
        (Plan, None),
    ] {
        assert!(
            check_under(ceiling, tier).is_ok(),
            "{tier:?} under {ceiling:?}"
        );
    }
    // and the API's own configuration carries the ceiling, `auto` when it says none
    let defaults: aap_forms::Defaults = serde_json::from_value({
        let mut v = serde_json::to_value(defaults()).unwrap();
        v.as_object_mut().unwrap().remove("maxAccessTier");
        v
    })
    .unwrap();
    assert_eq!(defaults.max_access_tier, Auto);
}

// ------------------------------------------------------------------ the defaults

#[test]
fn a_coder_asks_for_run_pods_by_a_size_class_the_operator_has() {
    // A class the operator offers is a form, and the object says it: `coder.runPods.sizeClass`.
    let mut form = coder_form("coder-me");
    coder_settings(&mut form).run_pod_size_class = Some("large".into());
    let resources = check(&form).unwrap_or_else(|e| panic!("{e:?}"));
    let config = serde_json::to_value(&resources.config.spec).unwrap();
    assert_eq!(
        config["harness"]["adam"]["coder"]["runPods"],
        serde_json::json!({ "sizeClass": "large" })
    );
    // The operator resolves it into a runtime that has them.
    let resolved = aap_domain::resolve(
        &resources.service,
        &resources.config,
        &externals().externals,
        aap_ports::OwnerHandle::none(),
    )
    .unwrap_or_else(|e| panic!("{e:?}"));
    assert!(resolved.runtime.run_pods.is_some());
    // And none asked for is none: no key in the object (so a coder made before the field is the object it was).
    let none = check(&coder_form("coder-me")).unwrap();
    let config = serde_json::to_value(&none.config.spec).unwrap();
    assert!(config["harness"]["adam"]["coder"].get("runPods").is_none());
}

#[test]
fn a_deployment_with_no_size_classes_has_no_run_pods_and_a_form_that_asks_for_them_is_told_so() {
    let none = externals_offering(&[]);
    let mut form = coder_form("coder-me");
    coder_settings(&mut form).run_pod_size_class = Some("standard".into());
    let errors = validate_agent(
        &form,
        &deployment(AgentKind::Coder, "coder-me"),
        NS,
        &none,
        &offered(),
        &ImagePolicy::any_registry(),
    )
    .unwrap_err();
    let error = errors
        .iter()
        .find(|e| e.field == "agent.runPodSizeClass")
        .unwrap_or_else(|| panic!("{errors:?}"));
    assert!(
        error.message.contains("no run pods"),
        "it says why: {}",
        error.message
    );
    // The same form without the field is fine: nobody is forced into run pods.
    assert!(
        validate_agent(
            &coder_form("coder-me"),
            &deployment(AgentKind::Coder, "coder-me"),
            NS,
            &none,
            &offered(),
            &ImagePolicy::any_registry(),
        )
        .is_ok()
    );
}

#[test]
fn the_size_classes_of_the_defaults_are_checked_when_the_api_starts() {
    let mut ok = defaults();
    assert_eq!(ok.run_pod_size_classes, classes());
    assert_eq!(ok.check(), Vec::<String>::new());
    // None is fine: a deployment without run pods.
    ok.run_pod_size_classes.clear();
    assert_eq!(ok.check(), Vec::<String>::new());
    for (what, list, expected) in [
        (
            "a name that is no label",
            vec!["Big Class"],
            "not the name of a class",
        ),
        ("an empty name", vec![""], "not the name of a class"),
        ("a name twice", vec!["standard", "standard"], "named twice"),
    ] {
        let mut d = defaults();
        d.run_pod_size_classes = list.into_iter().map(str::to_owned).collect();
        let problems = d.check();
        assert!(
            problems.iter().any(|p| p.contains(expected)),
            "{what}: {problems:?}"
        );
        assert_eq!(
            problems.len(),
            1,
            "{what}: one problem, not a cascade: {problems:?}"
        );
    }
}

#[test]
fn the_defaults_are_checked_by_the_operators_rules_when_the_api_starts() {
    assert_eq!(defaults().check(), Vec::<String>::new());
    let mut d = defaults();
    d.namespace = "Not A Namespace".into();
    d.store = aap_forms::StoreDefault::SecretRef(aap_forms::SecretPattern {
        name: "shared-db".into(),
        key: "uri".into(),
    });
    d.a2a_bearer.key.clear();
    d.offer_label = "has space".into();
    if let aap_forms::StoreDefault::Cnpg(c) = &mut defaults().store {
        c.instances = 0;
    }
    let problems = d.check();
    let all = problems.join("\n");
    for expected in ["namespace", "{name}", "offerLabel", "a2aBearer"] {
        assert!(all.contains(expected), "{expected} in\n{all}");
    }
    let mut zero = defaults();
    zero.store = aap_forms::StoreDefault::Cnpg(aap_api::Cnpg {
        instances: 0,
        storage: aap_api::CnpgStorage {
            size: k8s_openapi::apimachinery::pkg::api::resource::Quantity("5Gi".into()),
            storage_class: None,
        },
        resources: None,
        wal_storage: None,
        postgresql: None,
    });
    assert!(
        zero.check().iter().any(|p| p.contains("deployment.store")),
        "{:?}",
        zero.check()
    );
}

#[test]
fn the_defaults_are_read_from_the_apis_configuration_and_a_typo_is_refused() {
    let yaml = r"
namespace: another-agentic-system
store:
  cnpg:
    instances: 1
    storage: { size: 5Gi }
a2aBearer: { name: agent-a2a, key: AGENT_REGISTRY_AGENT_TOKEN }
allowFrom:
  - namespaceSelector:
      matchLabels: { kubernetes.io/metadata.name: another-agentic-system }
coder:
  gitAuthor: { name: bot, email: bot@x.invalid }
  allowedRepoHosts: [github.com]
  githubApiUrl: https://api.github.com
  githubMcp: { sidecar: true, port: 8082 }
  workVolume:
    name: work
    scope: agent
    mountPath: /work
    source: { persistent: { size: 20Gi, perReplica: true } }
folder:
  resources: { requests: { cpu: 100m, memory: 256Mi } }
";
    let d: aap_forms::Defaults = serde_yaml::from_str(yaml).unwrap();
    assert_eq!(
        d.offer_label,
        aap_ports::OFFER_LABEL,
        "the offer label has a default"
    );
    assert!(d.check().is_empty(), "{:?}", d.check());
    for typo in [
        format!("{yaml}\nallowfrom: []\n"),
        yaml.replace("a2aBearer", "a2aBearer2"),
        yaml.replace("githubApiUrl", "githubApiURL"),
        yaml.replace("workVolume", "workVolumes"),
    ] {
        assert!(
            serde_yaml::from_str::<aap_forms::Defaults>(&typo).is_err(),
            "{typo}"
        );
    }
    let by_pattern: aap_forms::Defaults = serde_yaml::from_str(&yaml.replace(
        "store:\n  cnpg:\n    instances: 1\n    storage: { size: 5Gi }",
        "store:\n  secretRef: { name: '{name}-db-app', key: uri }",
    ))
    .unwrap();
    let dep = by_pattern.deployment_for(AgentKind::Folder, "researcher");
    assert_eq!(
        dep.store.postgres.secret_ref.as_ref().unwrap().name,
        "researcher-db-app"
    );
    assert!(
        dep.volumes.is_empty() && dep.github_mcp.is_none() && dep.coder.git_author.is_none(),
        "a folder agent gets no coder part"
    );
}

// ------------------------------------------------------------ the worker settings (#72)

#[test]
fn the_worker_settings_are_accepted_and_each_error_names_its_form_field() {
    let mut form = coder_form("coder");
    form.max_parallel_tool_calls = Some(8);
    form.sessions = Some(aap_forms::SessionsForm {
        max_open: Some(10),
        max_working: Some(4),
        max_rounds: Some(20),
        idle_days: Some(7),
    });
    coder_settings(&mut form).language_servers = Some(false);
    model_mut(&mut form).prompt_cache_key = Some(aap_api::PromptCacheKey::Conversation);
    model_mut(&mut form).input_modalities = Some(vec![
        aap_api::InputModality::Text,
        aap_api::InputModality::Image,
    ]);
    assert!(check(&form).is_ok(), "{:?}", check(&form).err());

    form.max_parallel_tool_calls = Some(33);
    form.sessions.as_mut().unwrap().max_working = Some(11);
    model_mut(&mut form).input_modalities = Some(vec![aap_api::InputModality::Image]);
    let got = fields(check(&form));
    for field in [
        "maxParallelToolCalls",
        "sessions.maxWorking",
        "model.inputModalities",
    ] {
        assert!(got.contains(&field.to_owned()), "{field} among {got:?}");
    }
    form.sessions.as_mut().unwrap().idle_days = Some(0);
    let got = fields(check(&form));
    assert!(got.contains(&"sessions.idleDays".to_owned()), "{got:?}");
}

#[test]
fn a_device_sign_in_is_refused_where_the_endpoint_holds_a_key_and_where_it_is_incomplete() {
    let mut form = coder_form("coder");
    // the sample endpoint has a key: `device` holds none
    model_mut(&mut form).auth = Some(aap_api::ModelAuth::Device);
    model_mut(&mut form).oauth = Some(aap_forms::OauthForm {
        issuer: "http://id.example.com".to_owned(),
        client_id: "tools".to_owned(),
        scope: None,
    });
    let got = fields(check(&form));
    assert!(got.contains(&"model.oauth.issuer".to_owned()), "{got:?}");
    // an oauth with no device mode
    model_mut(&mut form).auth = None;
    model_mut(&mut form).oauth = Some(aap_forms::OauthForm {
        issuer: "https://id.example.com".to_owned(),
        client_id: "tools".to_owned(),
        scope: None,
    });
    assert!(fields(check(&form)).contains(&"model.oauth".to_owned()));
}

#[test]
fn an_a2a_image_takes_none_of_adams_worker_settings() {
    let mut form = a2a_form("image");
    form.max_parallel_tool_calls = Some(4);
    form.sessions = Some(aap_forms::SessionsForm::default());
    let got = fields(check(&form));
    assert!(got.contains(&"maxParallelToolCalls".to_owned()), "{got:?}");
    assert!(got.contains(&"sessions".to_owned()), "{got:?}");
}

// ------------------------------------------------------------------ the agent's sleep (AD-087)

#[test]
fn an_idle_timeout_is_the_crds_duration_and_reaches_the_scaling() {
    for good in ["1m", "60s", "10m", "90m", "24h", "1440m", "86400s"] {
        let mut form = coder_form("coder");
        form.idle_timeout = Some(good.to_owned());
        let resources = check(&form).unwrap_or_else(|e| panic!("{good}: {e:?}"));
        assert_eq!(
            resources.service.spec.scaling.idle_timeout.as_deref(),
            Some(good)
        );
    }
    let mut form = folder_form("chat");
    form.idle_timeout = Some("15m".to_owned());
    assert!(check(&form).is_ok());
    assert_eq!(
        check(&coder_form("coder"))
            .unwrap()
            .service
            .spec
            .scaling
            .idle_timeout,
        None
    );

    for bad in [
        "",
        "m",
        "0m",
        "59s",
        "30s",
        "25h",
        "1441m",
        "86401s",
        "01m",
        "10",
        "10d",
        "-5m",
        "1.5h",
        " 10m",
        "10m ",
        "10 m",
        "1e1m",
        "99999999999999999999999h",
        "٣m",
    ] {
        let mut form = coder_form("coder");
        form.idle_timeout = Some(bad.to_owned());
        let got = fields(check(&form));
        assert_eq!(got, ["idleTimeout"], "{bad:?}: {got:?}");
    }
}

#[test]
fn an_a2a_image_has_no_activity_listener_and_takes_no_idle_timeout() {
    let mut form = a2a_form("image");
    form.idle_timeout = Some("10m".to_owned());
    let got = fields(check(&form));
    assert_eq!(got, ["idleTimeout"], "{got:?}");
    // A bad value on an A2A image is one error, not two.
    form.idle_timeout = Some("0m".to_owned());
    assert_eq!(fields(check(&form)), ["idleTimeout"]);
}

// ---------------------------------------------------- push and the signed card (#75)

fn push_form() -> aap_forms::A2aPushForm {
    aap_forms::A2aPushForm {
        allowed_urls: vec!["https://hooks.example.com/a2a/".to_owned()],
        give_up_after_secs: Some(3600),
        request_timeout_secs: Some(15),
    }
}

#[test]
fn push_and_a_signed_card_are_accepted_and_the_key_is_a_pick_that_must_be_offered() {
    let mut form = coder_form("coder");
    form.a2a_push = Some(push_form());
    assert!(check(&form).is_ok(), "{:?}", check(&form).err());
    // the key is a reference: it needs the permission to pick, and must be offered
    form.a2a_card_signing = Some(aap_forms::CardSigningForm {
        key: SecretPick::new("github-app", "private-key.pem"),
        key_id: Some("k1".to_owned()),
        jku: Some("https://coder.example.com/.well-known/jwks.json".to_owned()),
    });
    assert!(form.names_a_secret());
    assert!(
        form.secret_picks()
            .iter()
            .any(|(field, _)| field == "a2aCardSigning.key")
    );
    assert!(check(&form).is_ok(), "{:?}", check(&form).err());
    form.a2a_card_signing.as_mut().unwrap().key = SecretPick::new("not-offered", "private-key.pem");
    assert_eq!(fields(check(&form)), ["a2aCardSigning.key"]);
}

#[test]
fn each_error_of_push_and_the_signature_names_its_form_field() {
    let mut form = coder_form("coder");
    form.a2a_push = Some(aap_forms::A2aPushForm {
        allowed_urls: vec!["http://hooks.example.com/".to_owned()],
        give_up_after_secs: Some(0),
        request_timeout_secs: Some(121),
    });
    form.a2a_card_signing = Some(aap_forms::CardSigningForm {
        key: SecretPick::new("github-app", "private-key.pem"),
        key_id: Some("has space".to_owned()),
        jku: Some("http://x.example.com/".to_owned()),
    });
    let got = fields(check(&form));
    for field in [
        "a2aPush.allowedUrls[0]",
        "a2aPush.giveUpAfterSecs",
        "a2aPush.requestTimeoutSecs",
        "a2aCardSigning.keyId",
        "a2aCardSigning.jku",
    ] {
        assert!(got.contains(&field.to_owned()), "{field} among {got:?}");
    }
}

#[test]
fn an_a2a_image_takes_neither_push_nor_a_signature() {
    let mut form = a2a_form("image");
    form.a2a_push = Some(push_form());
    let got = fields(check(&form));
    assert!(got.iter().any(|f| f.starts_with("a2aPush")), "{got:?}");
}

#[test]
fn a_tool_server_that_loads_on_demand_names_the_field_of_each_mistake() {
    use aap_forms::WhenForm;
    let with = |name: &str, keywords: Vec<&str>| {
        let mut form = tool_form(name);
        form.when = Some(WhenForm {
            keywords: keywords.into_iter().map(str::to_owned).collect(),
        });
        form.files = true;
        form
    };
    // `websearch` is a group name; it is accepted with its keywords and `files`.
    assert!(
        validate_tool_server(&with("websearch", vec!["web", "search"]), NS, &offered()).is_ok()
    );
    // The name becomes the group's name: a hyphen is refused, on the field `when`, and the message says what to do.
    let errors =
        validate_tool_server(&with("web-search", vec!["web"]), NS, &offered()).unwrap_err();
    assert!(
        errors
            .iter()
            .any(|e| e.field == "when" && e.message.contains("rename the server")),
        "{errors:?}"
    );
    // The keywords: none, an empty one, one too long, too many.
    for (keywords, field) in [
        (vec![], "when.keywords"),
        (vec!["ok", " "], "when.keywords[1]"),
        (vec!["ok", &"k".repeat(65)], "when.keywords[1]"),
    ] {
        let got = field_names(validate_tool_server(
            &with("websearch", keywords),
            NS,
            &offered(),
        ));
        assert!(got.iter().any(|f| f == field), "{field}: {got:?}");
    }
    let many: Vec<String> = (0..17).map(|i| format!("w{i}")).collect();
    let got = field_names(validate_tool_server(
        &with("websearch", many.iter().map(String::as_str).collect()),
        NS,
        &offered(),
    ));
    assert!(got.iter().any(|f| f == "when.keywords"), "{got:?}");
    // A keyword is never echoed in a message.
    let errors = validate_tool_server(&with("websearch", vec!["a\u{200b}s3cr3t"]), NS, &offered())
        .unwrap_err();
    assert!(
        errors.iter().all(|e| !e.message.contains("s3cr3t")),
        "{errors:?}"
    );
}

#[test]
fn a_coders_references_file_is_a_config_map_key_or_an_offered_secret_key() {
    use aap_forms::ReferencesForm;
    let with = |r: ReferencesForm| {
        let mut form = coder_form("coder");
        coder_settings(&mut form).references = Some(r);
        form
    };
    let config_map = |name: &str, key: &str| ReferencesForm::ConfigMap {
        name: name.to_owned(),
        key: key.to_owned(),
    };
    // Accepted: the objects name exactly one of them, and the form is a form again when read back.
    let ok = check(&with(config_map("coder-references", "references.json"))).unwrap();
    let spec = serde_json::to_value(&ok.config.spec).unwrap();
    assert_eq!(
        spec["harness"]["adam"]["coder"]["references"],
        serde_json::json!({"configMapKeyRef": {"name": "coder-references", "key": "references.json"}})
    );
    let secret = ReferencesForm::Secret {
        secret: SecretPick::new("agent-tools", "SEARCH_MCP_TOKEN"),
    };
    let form = with(secret.clone());
    assert!(check(&form).is_ok());
    // A Secret key is a pick: it needs the permission to pick, and must be an offered key.
    assert!(form.names_a_secret());
    assert!(
        form.secret_picks()
            .iter()
            .any(|(field, _)| field == "agent.references.secret")
    );
    assert!(
        !with(config_map("a", "b"))
            .secret_picks()
            .iter()
            .any(|(f, _)| f.contains("references"))
    );
    let not_offered = with(ReferencesForm::Secret {
        secret: SecretPick::new("other", "KEY"),
    });
    assert_eq!(
        field_names(check(&not_offered)),
        ["agent.references.secret"]
    );
    // The ConfigMap's name and key are fields of their own.
    assert_eq!(
        field_names(check(&with(config_map("", "references.json")))),
        ["agent.references.name"]
    );
    for key in ["", "a/b", "..", "..x", "a b"] {
        assert_eq!(
            field_names(check(&with(config_map("refs", key)))),
            ["agent.references.key"],
            "{key:?}"
        );
    }
}

// ------------------------------------- the folder's tier, the uploads limit and a model profile

#[test]
fn a_folder_agent_takes_a_tier_and_an_uploads_limit_and_each_error_names_its_form_field() {
    let mut form = folder_form("chat");
    form.uploads_inline_max_bytes = Some(1_048_576);
    match &mut form.agent {
        AgentKindForm::Folder(f) => f.max_access_tier = Some(aap_api::AccessTierCap::Plan),
        _ => unreachable!(),
    }
    let resources = check(&form).expect("valid");
    let adam = resources.config.spec.harness.adam.as_ref().unwrap();
    assert_eq!(adam.max_access_tier, Some(aap_api::AccessTierCap::Plan));
    assert_eq!(adam.uploads_inline_max_bytes, Some(1_048_576));

    for bad in [0_i64, 268_435_457] {
        form.uploads_inline_max_bytes = Some(bad);
        let got = fields(check(&form));
        assert!(
            got.contains(&"uploadsInlineMaxBytes".to_owned()),
            "{bad}: {got:?}"
        );
    }
}

#[test]
fn an_a2a_image_takes_no_uploads_limit() {
    let mut form = a2a_form("image");
    form.uploads_inline_max_bytes = Some(1024);
    let got = fields(check(&form));
    assert!(got.contains(&"uploadsInlineMaxBytes".to_owned()), "{got:?}");
}

#[test]
fn a_model_profile_is_a_wire_and_its_errors_name_the_alias() {
    let mut form = model_form("gateway");
    form.reasoning.insert(
        "coding-model".to_owned(),
        vec![
            aap_api::ReasoningEffort::Low,
            aap_api::ReasoningEffort::High,
        ],
    );
    form.reasoning_wires.insert(
        "coding-model".to_owned(),
        aap_api::ReasoningWire::ThinkingBudget,
    );
    form.reasoning_budgets.insert(
        "coding-model".to_owned(),
        [
            (aap_api::ReasoningEffort::Low, 1024),
            (aap_api::ReasoningEffort::High, 8192),
        ]
        .into(),
    );
    let object = validate_model(&form, NS, &offered()).expect("valid");
    let entry = &object.spec.reasoning["coding-model"];
    assert_eq!(entry.wire, Some(aap_api::ReasoningWire::ThinkingBudget));
    assert_eq!(entry.budgets.len(), 2);

    // a level with no budget, a wire for an alias with no entry, budgets on another wire
    form.reasoning_budgets
        .get_mut("coding-model")
        .unwrap()
        .remove(&aap_api::ReasoningEffort::High);
    let got = field_names(validate_model(&form, NS, &offered()));
    assert!(
        got.contains(&"reasoningBudgets[coding-model]".to_owned()),
        "{got:?}"
    );
    form.reasoning_wires
        .insert("ghost".to_owned(), aap_api::ReasoningWire::ReasoningEffort);
    let got = field_names(validate_model(&form, NS, &offered()));
    assert!(got.contains(&"reasoningWires[ghost]".to_owned()), "{got:?}");
    form.reasoning_wires.remove("ghost");
    form.reasoning_wires.insert(
        "coding-model".to_owned(),
        aap_api::ReasoningWire::ReasoningEffort,
    );
    let got = field_names(validate_model(&form, NS, &offered()));
    assert!(
        got.contains(&"reasoningBudgets[coding-model]".to_owned()),
        "{got:?}"
    );
}
