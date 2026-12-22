//! An agent that names a shared environment, security profile, tool universe or access policy: the objects, the way
//! back, what stays YAML only, and what a form is refused for.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use aap_forms::{
    AgentForm, AgentKind, Deployment, FormError, Referents, Representation, externals, load_agent,
    to_resources, validate_agent,
};
use aap_ports::{Kind, Stored};
use serde_json::{Value, json};
use support::*;

const FIELDS: [&str; 4] = ["environment", "securityProfile", "toolUniverse", "policy"];

/// A folder agent that shares all four, each object named `shared`.
fn form() -> AgentForm {
    let name = || Some("shared".to_owned());
    share(folder_form("chat"), [name(), name(), name(), name()])
}

fn deployment(form: &AgentForm) -> Deployment {
    defaults()
        .deployment_for(AgentKind::Folder, "chat")
        .without_referenced(form)
}

fn shared(kind: Kind, spec: Value) -> Vec<Stored> {
    vec![stored(kind, "shared", spec, true)]
}

fn referents(universe: Value) -> Referents {
    let gateway = model_form("gateway").to_resource(NS);
    externals(
        &[stored(
            Kind::ModelEndpoint,
            "gateway",
            j(&gateway.spec),
            true,
        )],
        &[],
        None,
        &[],
    )
    .with_reusable(
        &shared(
            Kind::AgentEnvironment,
            json!({ "image": { "ref": "registry.invalid/agent:1.0.0" } }),
        ),
        &shared(Kind::SecurityProfile, json!({ "title": "Strict" })),
        &shared(Kind::ToolUniverse, universe),
        &shared(
            Kind::AccessPolicy,
            json!({ "title": "Staff", "audience": ["agent.use:chat"] }),
        ),
    )
}

fn errors(form: &AgentForm, referents: &Referents) -> Vec<FormError> {
    validate_agent(
        form,
        &deployment(form),
        NS,
        referents,
        &offered(),
        &defaults().image_policy(),
    )
    .err()
    .unwrap_or_default()
}

fn fields(errors: &[FormError]) -> Vec<&str> {
    errors.iter().map(|e| e.field.as_str()).collect()
}

#[test]
fn a_reference_is_written_in_place_of_the_inline_form_and_read_back() {
    let form = form();
    let resources = to_resources(&form, &deployment(&form), NS);
    let config = j(&resources.config.spec);
    for member in ["environmentRef", "securityRef", "toolUniverseRef"] {
        assert_eq!(config[member], json!({ "name": "shared" }), "{member}");
    }
    assert_eq!(config["environment"], json!({ "volumes": [] }));
    assert_eq!(config["security"], json!({}));
    assert_eq!(
        config["tools"],
        json!({ "mcpServers": {}, "allowInsecureHttp": false })
    );
    let service = j(&resources.service.spec);
    assert_eq!(
        service["authorization"],
        json!({ "policyRef": { "name": "shared" } })
    );
    assert_eq!(service["access"].get("audience"), None);

    let loaded = load_agent(&agent_of(&resources, true));
    let Representation::Form(view) = loaded.representation else {
        panic!("a form");
    };
    assert_eq!(view.form, form);
    let again = to_resources(&view.form, &view.deployment, NS);
    assert_eq!(again, resources);

    let body = j(&form);
    for field in FIELDS {
        assert_eq!(body[field], "shared");
        assert_eq!(j(&folder_form("chat")).get(field), None, "{field}");
    }
}

#[test]
fn a_reference_beside_the_inline_form_is_yaml_only() {
    let form = form();
    let resources = to_resources(&form, &deployment(&form), NS);
    let mut agent = agent_of(&resources, true);
    set(
        &mut agent.config.as_mut().unwrap().spec,
        "/security",
        json!({ "runAsUser": 1000 }),
    );
    let loaded = load_agent(&agent);
    assert!(loaded.form().is_none());
    assert_eq!(loaded.reasons()[0].path, "spec.security.runAsUser");
}

#[test]
fn objects_that_are_there_are_accepted() {
    assert_eq!(errors(&form(), &referents(json!({}))), []);
}

#[test]
fn an_object_that_is_not_there_is_refused_on_its_field() {
    let gateway = model_form("gateway").to_resource(NS);
    let none = externals(
        &[stored(
            Kind::ModelEndpoint,
            "gateway",
            j(&gateway.spec),
            true,
        )],
        &[],
        None,
        &[],
    );
    let found = errors(&form(), &none);
    for field in FIELDS {
        assert!(fields(&found).contains(&field), "{field}: {found:?}");
    }
    assert_eq!(found.len(), 4, "{found:?}");
}

#[test]
fn a_fault_of_a_shared_object_is_on_the_field_that_names_it() {
    // A server of the universe names a tool server that is not there.
    let found = errors(
        &form(),
        &referents(json!({ "mcpServers": { "docs": { "providerRef": { "name": "gone" } } } })),
    );
    assert_eq!(fields(&found), ["toolUniverse"], "{found:?}");
    assert!(found[0].message.contains("gone"), "{found:?}");
}

#[test]
fn inline_and_reference_are_exclusive() {
    let mut form = form();
    form.image = Some("registry.invalid/agent:1.0.0".to_owned());
    form.allow_insecure_http = true;
    form.audience = Some(Vec::new());
    let found = errors(&form, &referents(json!({})));
    assert_eq!(
        fields(&found),
        ["environment", "toolUniverse", "policy"],
        "{found:?}"
    );
    assert!(found.iter().all(|e| e.message.contains("exclusive")));
}

#[test]
fn a_name_is_checked_for_its_shape() {
    for bad in ["", "Not A Name", "x?watch=true"] {
        let name = || Some(bad.to_owned());
        let form = share(folder_form("chat"), [name(), name(), name(), name()]);
        let found = errors(&form, &referents(json!({})));
        assert_eq!(fields(&found), FIELDS, "{bad:?}: {found:?}");
    }
}

#[test]
fn an_object_that_cannot_be_read_is_not_said_to_be_missing() {
    let referents = referents(json!("not a spec"));
    let found = errors(&form(), &referents);
    assert_eq!(fields(&found), ["toolUniverse"], "{found:?}");
    assert!(found[0].message.contains("cannot read"), "{found:?}");
}

#[test]
fn a_replace_moves_only_what_stops_being_shared() {
    let shared = form();
    let inline = folder_form("chat");
    let fresh = defaults().deployment_for(AgentKind::Folder, "chat");
    assert!(Deployment::reference_dropped(&shared, &inline));
    assert!(!Deployment::reference_dropped(&inline, &shared));
    // Back to inline: the defaults, never an empty security context.
    let back = deployment(&shared).replaced(&shared, &inline, &fresh);
    assert_eq!(back, fresh);
    // Neither shared: what the agent holds stays.
    let mut held = fresh.clone();
    held.security.run_as_user = Some(1234);
    assert_eq!(held.clone().replaced(&inline, &inline, &fresh), held);
}
