//! `AgentRoute` (AD-090): the valid examples pass the rules, the schema bounds the hostnames, the status has the two
//! conditions, and the kind has no reference on an agent (the route names the agent, one direction).

#![allow(clippy::expect_used, clippy::unwrap_used)] // tests may

use std::path::Path;

use aap_api::{AgentConfig, AgentRoute, AgentService, crds, route_condition, route_reason};
use kube::core::CustomResourceExt;
use kube::core::cel::Validator;
use serde::Deserialize;
use serde_json::{Value, json};

fn schema() -> Value {
    let crd = AgentRoute::crd();
    let schema = crd.spec.versions[0]
        .schema
        .as_ref()
        .and_then(|s| s.open_api_v3_schema.as_ref());
    serde_json::to_value(schema.expect("schema")).expect("serialises")
}

fn route(hostnames: &Value) -> Value {
    json!({
        "apiVersion": "agents.vymalo.com/v1alpha1",
        "kind": "AgentRoute",
        "metadata": { "name": "r", "namespace": "ns" },
        "spec": {
            "agentRef": { "name": "coder" },
            "hostnames": hostnames,
            "providerRef": { "name": "external" }
        }
    })
}

fn messages(doc: &Value) -> Vec<String> {
    let typed: AgentRoute = serde_json::from_value(doc.clone()).expect("an AgentRoute");
    let typed = serde_json::to_value(typed).expect("serialises");
    match Validator::new().validate(&schema(), &typed, None) {
        Ok(()) => Vec::new(),
        Err(errors) => errors.iter().map(|e| e.message.clone()).collect(),
    }
}

#[test]
fn the_valid_examples_pass_every_rule_and_lose_nothing_through_the_types() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/routes");
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).expect("examples/routes") {
        let path = entry.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        for d in serde_yaml::Deserializer::from_str(&text) {
            let doc = Value::deserialize(d).unwrap();
            let typed: AgentRoute = serde_json::from_value(doc.clone()).expect("an AgentRoute");
            let typed = serde_json::to_value(typed).unwrap();
            assert_eq!(typed["spec"]["hostnames"], doc["spec"]["hostnames"]);
            assert_eq!(typed["spec"]["providerRef"], doc["spec"]["providerRef"]);
            assert_eq!(messages(&doc), Vec::<String>::new(), "{}", path.display());
            seen += 1;
        }
    }
    assert!(seen >= 2);
}

#[test]
fn the_hostnames_hold_one_to_eight_names() {
    let hostnames = &schema()["properties"]["spec"]["properties"]["hostnames"];
    assert_eq!(hostnames["minItems"], 1);
    assert_eq!(hostnames["maxItems"], 8);
}

#[test]
fn a_hostname_is_a_lowercase_dns_name_with_no_wildcard_and_listed_once() {
    assert!(messages(&route(&json!(["a.example.com", "b-1.example.com"]))).is_empty());
    for (bad, why) in [
        (json!(["*.example.com"]), "wildcard"),
        (json!(["Example.com"]), "lowercase DNS name"),
        (json!(["localhost"]), "lowercase DNS name"),
        (json!(["-a.example.com"]), "lowercase DNS name"),
        (json!(["a.example.com", "a.example.com"]), "listed once"),
    ] {
        let got = messages(&route(&bad));
        assert!(got.iter().any(|m| m.contains(why)), "{bad}: {got:?}");
    }
}

#[test]
fn a_route_is_private_unless_it_says_otherwise() {
    let typed: AgentRoute = serde_json::from_value(route(&json!(["a.example.com"]))).unwrap();
    assert!(!typed.spec.visibility.public);
    assert!(typed.spec.tls_secret_ref.is_none());
}

#[test]
fn the_route_names_the_agent_and_the_agent_has_no_route_field() {
    let service = serde_json::to_string(&AgentService::crd()).unwrap();
    let config = serde_json::to_string(&AgentConfig::crd()).unwrap();
    // Neither kind has a route in its spec or a reference to one anywhere. `AgentService` reports the routes that name it in
    // `status.routes` (AD-090): a list of names, bounded, that only the operator writes.
    let spec_of = |crd: &str| {
        let crd: serde_json::Value = serde_json::from_str(crd).unwrap();
        crd["spec"]["versions"][0]["schema"]["openAPIV3Schema"]["properties"]["spec"].to_string()
    };
    for crd in [&service, &config] {
        assert!(!crd.contains("routeRef"));
        let spec = spec_of(crd);
        assert!(
            !spec.contains("\"routes\"") && !spec.contains("agentRoute"),
            "{spec}"
        );
    }
    let service: serde_json::Value = serde_json::from_str(&service).unwrap();
    let routes = &service["spec"]["versions"][0]["schema"]["openAPIV3Schema"]["properties"]["status"]
        ["properties"]["routes"];
    assert_eq!(routes["type"], "array");
    assert_eq!(routes["items"]["type"], "string");
    assert_eq!(routes["maxItems"], 64);
    let spec = &schema()["properties"]["spec"];
    assert_eq!(
        spec["required"],
        json!(["agentRef", "hostnames", "providerRef"])
    );
}

#[test]
fn the_status_has_the_two_conditions_and_the_reasons_of_the_four_refusals() {
    assert_eq!(route_condition::ACCEPTED, "Accepted");
    assert_eq!(route_condition::PROGRAMMED, "Programmed");
    let reasons = [
        route_reason::UNKNOWN_PROVIDER,
        route_reason::HOSTNAME_CLAIMED,
        route_reason::AGENT_NOT_FOUND,
        route_reason::AGENT_NOT_SERVING,
        route_reason::PUBLIC_NOT_ALLOWED,
    ];
    let mut sorted = reasons.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), reasons.len());
    let status = &schema()["properties"]["status"]["properties"];
    assert!(status.get("conditions").is_some() && status.get("observedGeneration").is_some());
    assert_eq!(crds().len(), 10);
}
