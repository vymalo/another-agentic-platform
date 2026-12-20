//! The provider against a fake API server: the conformance suite of `aap-ports`, and what the suite cannot see of the
//! objects it makes. The fake keeps no owner references' garbage collection and no field ownership; a cluster's own
//! behaviour is the cluster's to show.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::collections::BTreeMap;

use aap_ports::testkit::RouteProviderUnderTest;
use aap_ports::{RouteError, RouteId, RouteProvider, RouteRefusal, RouteSpec, RouteState};
use aap_route_ingress::{IngressConfig, IngressRouteProvider, MANAGED_BY, Peer, policy_name};
use serde_json::{Value, json};
use support::Fake;

/// The provider under the suite: the fake is what `break_backend` breaks.
struct Harness {
    provider: IngressRouteProvider,
    fake: Fake,
}

impl RouteProvider for Harness {
    fn ensure<'a>(
        &'a self,
        route: &'a RouteSpec,
    ) -> futures::future::BoxFuture<'a, Result<RouteState, RouteError>> {
        self.provider.ensure(route)
    }
    fn delete<'a>(
        &'a self,
        id: &'a RouteId,
    ) -> futures::future::BoxFuture<'a, Result<(), RouteError>> {
        self.provider.delete(id)
    }
    fn state<'a>(
        &'a self,
        id: &'a RouteId,
    ) -> futures::future::BoxFuture<'a, Result<Option<RouteState>, RouteError>> {
        self.provider.state(id)
    }
}

impl RouteProviderUnderTest for Harness {
    fn allows_public(&self) -> bool {
        self.provider.allows_public()
    }
    async fn break_backend(&self) {
        self.fake.fail_with(Some(503));
    }
    async fn heal(&self) {
        self.fake.fail_with(None);
    }
}

fn config(allow_public: bool) -> IngressConfig {
    IngressConfig {
        ingress_class: Some("external".to_owned()),
        annotations: BTreeMap::from([(
            "cert-manager.io/cluster-issuer".to_owned(),
            "letsencrypt".to_owned(),
        )]),
        allow_public,
        peers: vec![Peer {
            namespace_labels: BTreeMap::from([(
                "kubernetes.io/metadata.name".to_owned(),
                "ingress".to_owned(),
            )]),
            pod_labels: BTreeMap::from([(
                "app.kubernetes.io/name".to_owned(),
                "controller".to_owned(),
            )]),
        }],
    }
}

fn harness(config: IngressConfig) -> Harness {
    let fake = Fake::new();
    let provider = IngressRouteProvider::new(fake.client(), config).unwrap();
    Harness { provider, fake }
}

mod private {
    async fn make() -> Option<super::Harness> {
        Some(super::harness(super::config(false)))
    }
    aap_ports::route_provider_conformance!(make);
}

mod public {
    async fn make() -> Option<super::Harness> {
        Some(super::harness(super::config(true)))
    }
    aap_ports::route_provider_conformance!(make);
}

fn spec(ns: &str, name: &str, agent: &str, hosts: &[&str]) -> RouteSpec {
    RouteSpec {
        id: RouteId::new(ns, name),
        agent: agent.to_owned(),
        hostnames: hosts.iter().map(|h| (*h).to_owned()).collect(),
        public: false,
        tls_secret: None,
    }
}

fn labelled(mut object: Value, managed_by: &str) -> Value {
    object["metadata"]["labels"] = json!({"app.kubernetes.io/managed-by": managed_by});
    object
}

// ------------------------------------------------------------------ what the provider makes

#[tokio::test]
async fn a_route_is_an_ingress_to_the_agents_service_with_the_providers_class_and_annotations() {
    let h = harness(config(false));
    let mut route = spec(
        "team",
        "coder",
        "coder-agent",
        &["a.example.test", "b.example.test"],
    );
    route.tls_secret = Some("coder-tls".to_owned());
    assert_eq!(h.ensure(&route).await.unwrap(), RouteState::Programmed);

    let ingress = h.fake.get("Ingress", "team", "coder").unwrap();
    assert_eq!(ingress["spec"]["ingressClassName"], "external");
    assert_eq!(
        ingress["metadata"]["annotations"]["cert-manager.io/cluster-issuer"],
        "letsencrypt"
    );
    assert_eq!(
        ingress["metadata"]["annotations"]["agents.vymalo.com/route"],
        "coder"
    );
    assert_eq!(
        ingress["metadata"]["labels"]["app.kubernetes.io/managed-by"],
        MANAGED_BY
    );
    let rules = ingress["spec"]["rules"].as_array().unwrap();
    assert_eq!(rules.len(), 2);
    for (rule, host) in rules.iter().zip(["a.example.test", "b.example.test"]) {
        assert_eq!(rule["host"], host);
        let path = &rule["http"]["paths"][0];
        assert_eq!(path["path"], "/");
        assert_eq!(path["pathType"], "Prefix");
        assert_eq!(path["backend"]["service"]["name"], "coder-agent");
        assert_eq!(path["backend"]["service"]["port"]["name"], "http");
    }
    assert_eq!(
        ingress["spec"]["tls"],
        json!([{"hosts": ["a.example.test", "b.example.test"], "secretName": "coder-tls"}])
    );
}

#[tokio::test]
async fn the_ingress_and_its_policy_are_owned_by_the_route_when_the_route_exists() {
    let h = harness(config(false));
    h.fake.put(
        "AgentRoute",
        "team",
        "coder",
        json!({"metadata": {"uid": "route-uid"}, "spec": {"agentRef": {"name": "coder-agent"}, "hostnames": ["a.example.test"], "providerRef": {"name": "external"}}}),
    );
    h.fake
        .put("NetworkPolicy", "team", "coder-agent", json!({}));
    h.ensure(&spec("team", "coder", "coder-agent", &["a.example.test"]))
        .await
        .unwrap();
    for (kind, name) in [("Ingress", "coder"), ("NetworkPolicy", "coder-ingress")] {
        let owners = &h.fake.get(kind, "team", name).unwrap()["metadata"]["ownerReferences"];
        assert_eq!(owners[0]["kind"], "AgentRoute", "{kind}");
        assert_eq!(owners[0]["apiVersion"], "agents.vymalo.com/v1alpha1");
        assert_eq!(owners[0]["uid"], "route-uid");
        assert_eq!(owners[0]["controller"], true);
    }
}

#[tokio::test]
async fn the_policy_admits_the_peers_to_the_agents_pods_beside_the_agents_own_policy() {
    let h = harness(config(false));
    h.fake.put(
        "NetworkPolicy",
        "team",
        "coder-agent",
        json!({"spec": {"podSelector": {}}}),
    );
    h.ensure(&spec("team", "coder", "coder-agent", &["a.example.test"]))
        .await
        .unwrap();

    let policy = h
        .fake
        .get("NetworkPolicy", "team", &policy_name("coder"))
        .unwrap();
    assert_eq!(
        policy["metadata"]["labels"]["app.kubernetes.io/managed-by"],
        MANAGED_BY
    );
    assert_eq!(
        policy["spec"]["podSelector"]["matchLabels"],
        json!({"app.kubernetes.io/managed-by": "aap-operator", "app.kubernetes.io/instance": "coder-agent"})
    );
    assert_eq!(policy["spec"]["policyTypes"], json!(["Ingress"]));
    let rule = &policy["spec"]["ingress"][0];
    assert_eq!(rule["ports"], json!([{"protocol": "TCP", "port": "http"}]));
    // One peer with both selectors: they are ANDed, not two peers.
    assert_eq!(rule["from"].as_array().unwrap().len(), 1);
    assert_eq!(
        rule["from"][0]["namespaceSelector"]["matchLabels"],
        json!({"kubernetes.io/metadata.name": "ingress"})
    );
    assert_eq!(
        rule["from"][0]["podSelector"]["matchLabels"],
        json!({"app.kubernetes.io/name": "controller"})
    );
}

#[tokio::test]
async fn no_policy_is_made_for_an_agent_that_has_none_because_one_would_close_it_to_everyone_else()
{
    let h = harness(config(false));
    h.ensure(&spec("team", "coder", "coder-agent", &["a.example.test"]))
        .await
        .unwrap();
    assert!(
        h.fake
            .get("NetworkPolicy", "team", "coder-ingress")
            .is_none()
    );
    assert!(h.fake.get("Ingress", "team", "coder").is_some());
}

#[tokio::test]
async fn no_policy_is_made_when_the_provider_names_no_peers() {
    let mut c = config(false);
    c.peers.clear();
    let h = harness(c);
    h.fake
        .put("NetworkPolicy", "team", "coder-agent", json!({}));
    h.ensure(&spec("team", "coder", "coder-agent", &["a.example.test"]))
        .await
        .unwrap();
    assert!(
        h.fake
            .get("NetworkPolicy", "team", "coder-ingress")
            .is_none()
    );
}

#[tokio::test]
async fn the_policy_goes_when_the_agent_no_longer_has_one() {
    let h = harness(config(false));
    let route = spec("team", "coder", "coder-agent", &["a.example.test"]);
    h.fake.put(
        "NetworkPolicy",
        "team",
        "coder-agent",
        json!({"spec": {"podSelector": {}}}),
    );
    h.ensure(&route).await.unwrap();
    assert!(
        h.fake
            .get("NetworkPolicy", "team", "coder-ingress")
            .is_some()
    );
    // The runtime provider removed the agent's policy: nothing is left for the route's to be additive to, and a policy
    // that selects the agent's pods alone would close them to everyone else.
    h.fake.remove("NetworkPolicy", "team", "coder-agent");
    h.ensure(&route).await.unwrap();
    assert!(
        h.fake
            .get("NetworkPolicy", "team", "coder-ingress")
            .is_none()
    );
    assert!(h.fake.get("Ingress", "team", "coder").is_some());
}

#[tokio::test]
async fn a_route_writes_nothing_of_the_agents_own() {
    let h = harness(config(false));
    h.fake.put(
        "NetworkPolicy",
        "team",
        "coder-agent",
        json!({"spec": {"podSelector": {}}}),
    );
    h.fake.clear_calls();
    h.ensure(&spec("team", "coder", "coder-agent", &["a.example.test"]))
        .await
        .unwrap();
    for call in h.fake.writes() {
        assert!(
            call.path.ends_with("/ingresses/coder")
                || call.path.ends_with("/networkpolicies/coder-ingress"),
            "wrote {} {}",
            call.method,
            call.path
        );
    }
    let own = h.fake.get("NetworkPolicy", "team", "coder-agent").unwrap();
    assert_eq!(
        own["spec"],
        json!({"podSelector": {}}),
        "the agent's policy is as it was"
    );
    assert_eq!(h.fake.names("Ingress", "team"), ["coder"]);
}

// ------------------------------------------------------------------ names that are not the route's

#[tokio::test]
async fn an_ingress_of_the_routes_name_that_a_person_made_is_not_taken() {
    let h = harness(config(false));
    h.fake.put(
        "Ingress",
        "team",
        "coder",
        labelled(json!({"spec": {}}), "somebody"),
    );
    let err = h
        .ensure(&spec("team", "coder", "coder-agent", &["a.example.test"]))
        .await
        .unwrap_err();
    assert!(matches!(err, RouteError::Invalid(_)), "{err:?}");
    assert!(h.fake.writes().is_empty(), "nothing was written");
    // and deleting the route does not delete it
    h.delete(&RouteId::new("team", "coder")).await.unwrap();
    assert!(h.fake.get("Ingress", "team", "coder").is_some());
    assert_eq!(h.state(&RouteId::new("team", "coder")).await.unwrap(), None);
}

#[tokio::test]
async fn a_policy_of_the_routes_name_that_is_not_the_routes_is_not_taken() {
    let h = harness(config(false));
    // an agent named `coder-ingress` has a policy of that name, and a route `coder` would be named the same
    h.fake
        .put("NetworkPolicy", "team", "coder-agent", json!({}));
    h.fake.put(
        "NetworkPolicy",
        "team",
        "coder-ingress",
        labelled(json!({}), "aap-operator"),
    );
    let err = h
        .ensure(&spec("team", "coder", "coder-agent", &["a.example.test"]))
        .await
        .unwrap_err();
    assert!(matches!(err, RouteError::Invalid(_)), "{err:?}");
    assert!(
        h.fake.get("Ingress", "team", "coder").is_none(),
        "no Ingress was made"
    );
    assert!(
        h.fake
            .get("NetworkPolicy", "team", "coder-ingress")
            .is_some()
    );
}

#[tokio::test]
async fn a_hostname_held_by_an_ingress_of_a_route_names_that_route() {
    let h = harness(config(false));
    let first = spec("team", "first", "a", &["x.example.test"]);
    h.ensure(&first).await.unwrap();
    let got = h
        .ensure(&spec("team", "second", "b", &["x.example.test"]))
        .await
        .unwrap();
    assert_eq!(
        got,
        RouteState::Refused(RouteRefusal::HostnameClaimed {
            hostname: "x.example.test".to_owned(),
            by: first.id,
        })
    );
    assert_eq!(h.fake.names("Ingress", "team"), ["first"]);
}

#[tokio::test]
async fn deleting_a_route_removes_its_ingress_and_its_policy() {
    let h = harness(config(false));
    let route = spec("team", "coder", "coder-agent", &["a.example.test"]);
    h.fake
        .put("NetworkPolicy", "team", "coder-agent", json!({}));
    h.ensure(&route).await.unwrap();
    h.delete(&route.id).await.unwrap();
    assert!(h.fake.get("Ingress", "team", "coder").is_none());
    assert!(
        h.fake
            .get("NetworkPolicy", "team", "coder-ingress")
            .is_none()
    );
    assert!(h.fake.get("NetworkPolicy", "team", "coder-agent").is_some());
}

#[tokio::test]
async fn a_route_with_a_name_its_policy_cannot_carry_is_invalid() {
    let h = harness(config(false));
    let long = "a".repeat(250);
    let err = h
        .ensure(&spec("team", &long, "coder-agent", &["a.example.test"]))
        .await
        .unwrap_err();
    assert!(matches!(err, RouteError::Invalid(_)), "{err:?}");
}

#[tokio::test]
async fn a_public_route_is_refused_before_anything_is_asked_of_the_cluster() {
    let h = harness(config(false));
    let mut route = spec("team", "coder", "coder-agent", &["a.example.test"]);
    route.public = true;
    assert_eq!(
        h.ensure(&route).await.unwrap(),
        RouteState::Refused(RouteRefusal::PublicNotAllowed)
    );
    assert!(h.fake.calls().is_empty());
}

// ------------------------------------------------------------------ the provider's own settings

#[test]
fn the_providers_entry_is_checked() {
    let fine = config(false);
    assert!(fine.check().is_ok());
    let bad = |edit: &dyn Fn(&mut IngressConfig)| {
        let mut c = config(false);
        edit(&mut c);
        c.check().unwrap_err()
    };
    assert!(bad(&|c| c.ingress_class = Some(String::new())).contains("ingressClassName"));
    for key in [
        "nginx.ingress.kubernetes.io/configuration-snippet",
        "nginx.ingress.kubernetes.io/Server-Snippet",
    ] {
        assert!(
            bad(&|c| {
                c.annotations.insert(key.to_owned(), "x".to_owned());
            })
            .contains("injects configuration"),
            "{key}"
        );
    }
    for key in ["", "has space/x", "UPPER.example/x", "a/b/c", "x/-y", "/y"] {
        assert!(
            bad(&|c| {
                c.annotations.insert(key.to_owned(), "x".to_owned());
            })
            .contains("not a Kubernetes annotation key"),
            "{key:?}"
        );
    }
    assert!(bad(&|c| c.peers.push(Peer::default())).contains("selects nothing"));
    assert!(
        bad(&|c| c.peers.push(Peer {
            pod_labels: BTreeMap::from([("a b".to_owned(), "c".to_owned())]),
            ..Peer::default()
        }))
        .contains("spaced label")
    );
}
