//! The forms of the four reusable kinds: each reads the example object of the repository, writes the same spec back, and is
//! refused field by field when the object would be.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::collections::BTreeMap;

use aap_forms::{
    AgentRouteForm, EnvironmentForm, FormTarget, PolicyForm, Representation, SecurityProfileForm,
    ToolUniverseForm, from_object_errors, validate_environment, validate_policy, validate_route,
    validate_security_profile, validate_tool_universe,
};
use aap_ports::{
    FieldError, Kind, MANAGED_BY_DASHBOARD, MANAGED_BY_LABEL, ResourceVersion, Stored,
};
use serde_json::{Value, json};

const NS: &str = "another-agentic-system";

fn stored(kind: Kind, name: &str, spec: Value) -> Stored {
    Stored {
        kind,
        namespace: NS.to_owned(),
        name: name.to_owned(),
        version: ResourceVersion::new("1"),
        uid: "u".to_owned(),
        generation: 1,
        labels: BTreeMap::from([(MANAGED_BY_LABEL.to_owned(), MANAGED_BY_DASHBOARD.to_owned())]),
        annotations: BTreeMap::new(),
        spec,
        status: None,
        deleting: false,
    }
}

fn example(file: &str) -> Vec<Value> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(file);
    let text = std::fs::read_to_string(path).unwrap();
    text.split("\n---\n")
        .map(|d| serde_yaml::from_str::<Value>(d).unwrap())
        .collect()
}

fn object(doc: &Value, kind: Kind) -> Stored {
    stored(
        kind,
        doc["metadata"]["name"].as_str().unwrap(),
        doc["spec"].clone(),
    )
}

#[test]
fn the_example_of_each_kind_is_a_form_that_writes_the_same_spec_back() {
    let env = object(&example("environment.yaml")[0], Kind::AgentEnvironment);
    let loaded = EnvironmentForm::load(&env);
    let Representation::Form(form) = loaded.representation else {
        panic!("{:?}", loaded.reasons());
    };
    // The form writes the defaults the type has (`perReplica: false`); the rest is the example's.
    let typed: aap_api::AgentEnvironmentSpec = serde_json::from_value(env.spec.clone()).unwrap();
    assert_eq!(form.draft().spec, serde_json::to_value(typed).unwrap());
    validate_environment(&form, NS).unwrap();

    let profile = object(&example("security-profile.yaml")[0], Kind::SecurityProfile);
    let loaded = SecurityProfileForm::load(&profile);
    let Representation::Form(form) = loaded.representation else {
        panic!("{:?}", loaded.reasons());
    };
    let typed: aap_api::SecurityProfileSpec = serde_json::from_value(profile.spec.clone()).unwrap();
    assert_eq!(form.draft().spec, serde_json::to_value(typed).unwrap());
    validate_security_profile(&form, NS).unwrap();

    let policy = object(&example("access-policy.yaml")[0], Kind::AccessPolicy);
    let loaded = PolicyForm::load(&policy);
    let Representation::Form(form) = loaded.representation else {
        panic!("{:?}", loaded.reasons());
    };
    assert_eq!(form.draft().spec, policy.spec);
    validate_policy(&form, NS).unwrap();

    let docs = example("tool-universes.yaml");
    let base = object(&docs[0], Kind::ToolUniverse);
    let review = object(&docs[1], Kind::ToolUniverse);
    let loaded = ToolUniverseForm::load(&review);
    let Representation::Form(form) = loaded.representation else {
        panic!("{:?}", loaded.reasons());
    };
    assert_eq!(form.draft().spec["extends"], json!([{ "name": "base" }]));
    validate_tool_universe(&form, NS, std::slice::from_ref(&base)).unwrap();
    // Without its parent the chain is refused, on the field that lists it.
    let errors = validate_tool_universe(&form, NS, &[]).unwrap_err();
    assert_eq!(errors[0].field, "extends[0]");
}

#[test]
fn an_object_a_form_cannot_say_is_yaml_only() {
    // A header on a universe's server is a secret reference a form does not hold.
    let spec = json!({ "mcpServers": { "a": {
        "url": "https://x.example/mcp",
        "headers": { "Authorization": { "secretRef": { "name": "s", "key": "k" } } },
    } } });
    let loaded = ToolUniverseForm::load(&stored(Kind::ToolUniverse, "u", spec));
    assert!(matches!(loaded.representation, Representation::YamlOnly(_)));
    // A member this version does not know.
    let loaded = PolicyForm::load(&stored(
        Kind::AccessPolicy,
        "p",
        json!({ "title": "t", "audience": [], "later": true }),
    ));
    assert!(matches!(loaded.representation, Representation::YamlOnly(_)));
}

#[test]
fn a_profile_that_loosens_what_the_operator_fixes_is_refused_field_by_field() {
    let mut spec = json!({ "title": "Loose" });
    for (field, value) in [
        ("runAsNonRoot", json!(false)),
        ("privileged", json!(true)),
        ("hostNetwork", json!(true)),
        ("hostPID", json!(true)),
    ] {
        spec[field] = value;
    }
    spec["capabilities"] = json!({ "add": ["NET_ADMIN"] });
    spec["filesystem"] = json!({ "allowHostPath": true });
    spec["networking"] = json!({ "defaultEgress": "deny" });
    let loaded = SecurityProfileForm::load(&stored(Kind::SecurityProfile, "loose", spec));
    let form = loaded.form().unwrap().clone();
    let errors = validate_security_profile(&form, NS).unwrap_err();
    // One at a time: the first loosened field is named, and fixing it shows the next.
    assert_eq!(errors.len(), 1, "{errors:?}");
    let mut fixed = form;
    fixed.run_as_non_root = Some(true);
    fixed.privileged = Some(false);
    fixed.host_network = Some(false);
    fixed.host_pid = Some(false);
    fixed.capabilities = None;
    fixed.filesystem = None;
    let errors = validate_security_profile(&fixed, NS).unwrap_err();
    assert_eq!(errors[0].field, "networking.defaultEgress");
    fixed.networking = None;
    validate_security_profile(&fixed, NS).unwrap();
}

#[test]
fn an_api_servers_refusal_is_named_by_the_field_of_the_form() {
    let errors = from_object_errors(
        FormTarget::Environment,
        &[FieldError::new(
            Kind::AgentEnvironment,
            "spec.volumes[1].mountPath",
            "an absolute path",
        )],
    );
    assert_eq!(errors[0].field, "volumes[1].mountPath");
    let errors = from_object_errors(
        FormTarget::Policy,
        &[FieldError::new(Kind::AccessPolicy, "spec", "bad")],
    );
    assert_eq!(errors[0].field, "");
}

#[test]
fn a_universe_edit_that_leaves_a_child_too_deep_is_refused_and_names_the_child() {
    // a <- b <- c <- d (each extends the one before): depth 4. Making `a` extend `z` makes the chain of `d` five deep.
    let universe = |name: &str, parent: Option<&str>| {
        let spec = match parent {
            Some(p) => json!({ "extends": [{ "name": p }] }),
            None => json!({}),
        };
        stored(Kind::ToolUniverse, name, spec)
    };
    let others = vec![
        universe("a", None),
        universe("b", Some("a")),
        universe("c", Some("b")),
        universe("d", Some("c")),
        universe("z", None),
    ];
    let form: ToolUniverseForm =
        serde_json::from_value(json!({ "name": "a", "extends": ["z"] })).unwrap();
    let errors = validate_tool_universe(&form, NS, &others).unwrap_err();
    assert!(
        errors
            .iter()
            .any(|e| e.message.contains("the universe d would be refused")),
        "{errors:?}"
    );
}

#[test]
fn the_examples_of_a_route_are_forms_that_write_the_same_spec_back() {
    for file in ["routes/coder-internal.yaml", "routes/coder-public.yaml"] {
        let route = object(&example(file)[0], Kind::AgentRoute);
        let loaded = AgentRouteForm::load(&route);
        let Representation::Form(form) = loaded.representation else {
            panic!("{file}: {:?}", loaded.reasons());
        };
        // The form writes the default the type has (`visibility.public: false`); the rest is the example's.
        let typed: aap_api::AgentRouteSpec = serde_json::from_value(route.spec.clone()).unwrap();
        assert_eq!(form.draft().spec, serde_json::to_value(typed).unwrap());
        validate_route(&form, NS).unwrap();
    }
    let public = AgentRouteForm::load(&object(
        &example("routes/coder-public.yaml")[0],
        Kind::AgentRoute,
    ));
    let form = public.form().unwrap();
    assert_eq!(form.agent, "coder");
    assert!(form.public);
    assert_eq!(form.tls_secret.as_deref(), Some("coder-tls"));
}

#[test]
fn a_route_is_refused_field_by_field_as_the_crd_would() {
    let base = || -> AgentRouteForm {
        serde_json::from_value(json!({
            "name": "web", "agent": "coder", "provider": "external",
            "hostnames": ["web.agents.example.com"],
        }))
        .unwrap()
    };
    validate_route(&base(), NS).unwrap();
    let nine: Vec<String> = (1..=9)
        .map(|i| format!("h{i}.agents.example.com"))
        .collect();
    let long = format!("{}.example.com", "a".repeat(250));
    let label = format!("{}.example.com", "a".repeat(64));
    for (hostnames, field) in [
        (vec![], "hostnames"),
        (nine, "hostnames"),
        (vec!["*.agents.example.com".to_owned()], "hostnames[0]"),
        (vec!["Web.agents.example.com".to_owned()], "hostnames[0]"),
        (vec!["nodot".to_owned()], "hostnames[0]"),
        (vec!["-a.example.com".to_owned()], "hostnames[0]"),
        (vec!["a..example.com".to_owned()], "hostnames[0]"),
        (vec!["a b.example.com".to_owned()], "hostnames[0]"),
        (vec![long], "hostnames[0]"),
        (vec![label], "hostnames[0]"),
        (
            vec!["a.example.com".to_owned(), "a.example.com".to_owned()],
            "hostnames[1]",
        ),
    ] {
        let mut form = base();
        form.hostnames = hostnames.clone();
        let errors = validate_route(&form, NS).unwrap_err();
        assert!(
            errors.iter().any(|e| e.field == field),
            "{hostnames:?}: {errors:?}"
        );
    }
    let mut form = base();
    form.agent = "Coder".to_owned();
    form.provider = String::new();
    form.tls_secret = Some("Not A Secret".to_owned());
    form.name = "Web".to_owned();
    let fields: Vec<String> = validate_route(&form, NS)
        .unwrap_err()
        .into_iter()
        .map(|e| e.field)
        .collect();
    for field in ["name", "agent", "provider", "tlsSecret"] {
        assert!(fields.iter().any(|f| f == field), "{field}: {fields:?}");
    }
    // A hostname of two labels, 253 characters and a digit-only label are the CRD's.
    let mut ok = base();
    ok.hostnames = vec![
        "1.2".to_owned(),
        format!(
            "{}.{}.{}.{}",
            "a".repeat(63),
            "b".repeat(63),
            "c".repeat(63),
            "d".repeat(61)
        ),
    ];
    validate_route(&ok, NS).unwrap();
}

#[test]
fn a_route_a_form_cannot_say_is_yaml_only() {
    // A member this version does not know.
    let loaded = AgentRouteForm::load(&stored(
        Kind::AgentRoute,
        "web",
        json!({
            "agentRef": { "name": "coder" }, "hostnames": ["a.example.com"],
            "providerRef": { "name": "p" }, "later": true,
        }),
    ));
    assert!(matches!(loaded.representation, Representation::YamlOnly(_)));
    // No agent: not the shape of a route.
    let loaded = AgentRouteForm::load(&stored(
        Kind::AgentRoute,
        "web",
        json!({ "hostnames": ["a.example.com"] }),
    ));
    assert!(matches!(loaded.representation, Representation::YamlOnly(_)));
    // An API server's refusal is named by the form's field.
    let errors = from_object_errors(
        FormTarget::Route,
        &[FieldError::new(
            Kind::AgentRoute,
            "spec.hostnames",
            "each is listed once",
        )],
    );
    assert_eq!(errors[0].field, "hostnames");
}
