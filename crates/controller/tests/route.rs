//! The route controller, running (AD-090): `Operator::run` with route providers, against the fake API server's list and
//! watch. What these show is the wiring: that a route is judged and written as `Accepted` and `Programmed`, that the agent it
//! names lists it in `status.routes`, that a route of another namespace or one the provider refuses changes nothing for the
//! others, and that **adding a route rolls no pod**: the runtime provider is asked for the same spec, with the same digest,
//! before and after.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::sync::Arc;
use std::time::Duration;

use aap_controller::{Operator, Options, OwnerOf, Resync, RouteProviders};
use aap_ports::memory::{MemoryRouteProvider, MemoryStore};
use aap_ports::{OwnerHandle, RouteId, RouteProvider, RouteState, RuntimeId};
use serde_json::{Value, json};
use support::Fake;
use support::scripted::Scripted;
use tokio::sync::oneshot;

const SERVICES: &str = "agentservices";
const CONFIGS: &str = "agentconfigs";
const ROUTES: &str = "agentroutes";

async fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    for _ in 0..1000 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for: {what}");
}

fn example(name: &str, ns: &str) -> (Value, Value) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(format!("{name}.yaml"));
    let text = std::fs::read_to_string(path).unwrap();
    let mut docs: Vec<Value> = serde_yaml::Deserializer::from_str(&text)
        .map(|d| serde::Deserialize::deserialize(d).unwrap())
        .collect();
    for d in &mut docs {
        d["metadata"]["namespace"] = json!(ns);
    }
    let of = |kind: &str| docs.iter().find(|d| d["kind"] == kind).cloned().unwrap();
    (of("AgentService"), of("AgentConfig"))
}

fn route(name: &str, agent: &str, provider: &str, hosts: &[&str]) -> Value {
    json!({
        "apiVersion": "agents.vymalo.com/v1alpha1",
        "kind": "AgentRoute",
        "metadata": {"name": name, "namespace": "team"},
        "spec": {
            "agentRef": {"name": agent},
            "hostnames": hosts,
            "providerRef": {"name": provider},
        }
    })
}

struct Running {
    fake: Fake,
    runtime: Scripted,
    external: MemoryRouteProvider,
    public: MemoryRouteProvider,
    done: tokio::task::JoinHandle<()>,
    stop: oneshot::Sender<()>,
}

async fn start() -> Running {
    let fake = Fake::new();
    let runtime = Scripted::new();
    let external = MemoryRouteProvider::new();
    let public = MemoryRouteProvider::with_allow_public(true);
    let providers = RouteProviders::new()
        .with("external", Arc::new(external.clone()))
        .with("public", Arc::new(public.clone()))
        .with("off", Arc::new(aap_ports::NoRouteProvider));
    let owner: OwnerOf = Arc::new(|_| OwnerHandle::none());
    let options = Options {
        watch_namespaces: Some(vec!["team".to_owned()]),
        // Far-away timers: what is asserted arrives by a trigger or not at all.
        resync: Resync {
            settled: Duration::from_secs(3600),
            pending: Duration::from_secs(3600),
            not_installed: Duration::from_secs(3600),
        },
        pass_timeout: Duration::from_secs(30),
        ..Options::default()
    };
    let operator = Operator::new(
        fake.client(),
        runtime.clone(),
        MemoryStore::new(),
        owner,
        options,
    )
    .with_routes(providers);
    let (stop, stopped) = oneshot::channel::<()>();
    let done = tokio::spawn(operator.run(async move {
        let _ = stopped.await;
    }));
    eventually("the watches", || {
        fake.watchers_in(SERVICES, "team") >= 1
            && fake.watchers_in(CONFIGS, "team") >= 2
            && fake.watchers_in(ROUTES, "team") >= 1
    })
    .await;
    Running {
        fake,
        runtime,
        external,
        public,
        done,
        stop,
    }
}

impl Running {
    async fn with_chat(&self) {
        let (service, config) = example("chat", "team");
        self.fake.put(CONFIGS, config);
        self.fake.put(SERVICES, service);
        eventually("the service to be Ready", || {
            self.service_state() == Some("Ready".to_owned())
        })
        .await;
    }

    fn service_state(&self) -> Option<String> {
        self.fake
            .get(SERVICES, "team", "chat")?
            .pointer("/status/state")?
            .as_str()
            .map(str::to_owned)
    }

    fn condition(&self, route: &str, type_: &str) -> Option<(String, String)> {
        let object = self.fake.get(ROUTES, "team", route)?;
        let found = object
            .pointer("/status/conditions")?
            .as_array()?
            .iter()
            .find(|c| c["type"] == type_)?
            .clone();
        Some((
            found["status"].as_str()?.to_owned(),
            found["reason"].as_str()?.to_owned(),
        ))
    }

    fn listed(&self) -> Vec<String> {
        self.fake
            .get(SERVICES, "team", "chat")
            .and_then(|s| s.pointer("/status/routes").cloned())
            .and_then(|r| serde_json::from_value(r).ok())
            .unwrap_or_default()
    }

    async fn stop(self) {
        let _ = self.stop.send(());
        tokio::time::timeout(Duration::from_secs(10), self.done)
            .await
            .expect("the operator stops when told to")
            .unwrap();
    }
}

fn pair(a: &str, b: &str) -> Option<(String, String)> {
    Some((a.to_owned(), b.to_owned()))
}

#[tokio::test]
async fn a_route_is_accepted_and_programmed_and_the_agent_lists_it() {
    let r = start().await;
    r.with_chat().await;
    r.fake.put(
        ROUTES,
        route("chat-web", "chat", "external", &["chat.example.test"]),
    );

    eventually("the route to be programmed", || {
        r.condition("chat-web", "Programmed") == pair("True", "Programmed")
    })
    .await;
    assert_eq!(
        r.condition("chat-web", "Accepted"),
        pair("True", "Accepted")
    );
    let status = r.fake.get(ROUTES, "team", "chat-web").unwrap()["status"].clone();
    assert_eq!(status["observedGeneration"], 1);
    eventually("the agent to list the route", || r.listed() == ["chat-web"]).await;
    assert_eq!(
        r.external
            .state(&RouteId::new("team", "chat-web"))
            .await
            .unwrap(),
        Some(RouteState::Programmed)
    );
    r.stop().await;
}

#[tokio::test]
async fn adding_a_route_rolls_no_pod() {
    let r = start().await;
    r.with_chat().await;
    let id = RuntimeId::new("team", "chat");
    let spec = r.runtime.inner.spec(&id).expect("the runtime was ensured");
    let digest =
        r.fake.get(SERVICES, "team", "chat").unwrap()["status"]["config"]["digest"].clone();
    assert!(digest.is_string());

    r.fake.put(
        ROUTES,
        route("chat-web", "chat", "external", &["chat.example.test"]),
    );
    eventually("the route to be programmed", || {
        r.condition("chat-web", "Programmed") == pair("True", "Programmed")
    })
    .await;
    eventually("the agent to list the route", || r.listed() == ["chat-web"]).await;
    // A second route and a deleted one: still the same workload.
    r.fake.put(
        ROUTES,
        route("chat-two", "chat", "external", &["two.example.test"]),
    );
    eventually("two routes", || r.listed() == ["chat-two", "chat-web"]).await;
    r.fake.delete(ROUTES, "team", "chat-two");
    eventually("one route", || r.listed() == ["chat-web"]).await;
    // Let any pass the routes woke finish, then look.
    tokio::time::sleep(Duration::from_millis(300)).await;

    assert_eq!(
        r.runtime.inner.spec(&id).as_ref(),
        Some(&spec),
        "the runtime provider is asked for the same spec: no pod template, no digest moved"
    );
    assert_eq!(
        r.fake.get(SERVICES, "team", "chat").unwrap()["status"]["config"]["digest"],
        digest
    );
    r.stop().await;
}

#[tokio::test]
async fn a_provider_the_file_does_not_name_refuses_the_route() {
    let r = start().await;
    r.with_chat().await;
    r.fake.put(
        ROUTES,
        route("chat-web", "chat", "nowhere", &["chat.example.test"]),
    );
    eventually("the route to be refused", || {
        r.condition("chat-web", "Accepted") == pair("False", "UnknownProvider")
    })
    .await;
    assert_eq!(
        r.condition("chat-web", "Programmed"),
        pair("False", "NotAccepted")
    );
    assert!(r.external.routes().is_empty() && r.public.routes().is_empty());
    r.stop().await;
}

#[tokio::test]
async fn a_route_to_an_agent_that_is_not_there_waits_for_it() {
    let r = start().await;
    r.fake.put(
        ROUTES,
        route("chat-web", "chat", "external", &["chat.example.test"]),
    );
    eventually("AgentNotFound", || {
        r.condition("chat-web", "Accepted") == pair("False", "AgentNotFound")
    })
    .await;
    // The agent appears: the route that names it is looked at again, with no timer.
    r.with_chat().await;
    eventually("the route to be accepted", || {
        r.condition("chat-web", "Accepted") == pair("True", "Accepted")
    })
    .await;
    r.stop().await;
}

#[tokio::test]
async fn a_route_to_an_agent_that_serves_no_a2a_is_refused_and_nothing_is_made() {
    let r = start().await;
    let (mut service, config) = example("chat", "team");
    service["spec"]["interfaces"]["a2a"] = json!({"enabled": false});
    r.fake.put(CONFIGS, config);
    r.fake.put(SERVICES, service);
    eventually("the service", || r.service_state().is_some()).await;
    r.fake.put(
        ROUTES,
        route("chat-web", "chat", "external", &["chat.example.test"]),
    );
    eventually("AgentNotServing", || {
        r.condition("chat-web", "Accepted") == pair("False", "AgentNotServing")
    })
    .await;
    assert!(r.external.routes().is_empty());
    r.stop().await;
}

#[tokio::test]
async fn a_hostname_a_route_of_the_namespace_holds_is_refused_to_the_next() {
    let r = start().await;
    r.with_chat().await;
    r.fake.put(
        ROUTES,
        route("first", "chat", "external", &["chat.example.test"]),
    );
    eventually("the first", || {
        r.condition("first", "Programmed") == pair("True", "Programmed")
    })
    .await;
    r.fake.put(
        ROUTES,
        route("second", "chat", "external", &["chat.example.test"]),
    );
    eventually("the second to be refused", || {
        r.condition("second", "Accepted") == pair("False", "HostnameClaimed")
    })
    .await;
    let message =
        r.fake.get(ROUTES, "team", "second").unwrap()["status"]["conditions"][0]["message"]
            .as_str()
            .unwrap()
            .to_owned();
    assert!(message.contains("team/first"), "{message}");
    assert_eq!(r.external.routes().len(), 1);
    r.stop().await;
}

#[tokio::test]
async fn a_public_route_needs_the_providers_leave_and_none_exposes_nothing() {
    let r = start().await;
    r.with_chat().await;
    let mut private_only = route("shut", "chat", "external", &["a.example.test"]);
    private_only["spec"]["visibility"] = json!({"public": true});
    r.fake.put(ROUTES, private_only);
    eventually("PublicNotAllowed", || {
        r.condition("shut", "Accepted") == pair("False", "PublicNotAllowed")
    })
    .await;
    let mut open = route("open", "chat", "public", &["b.example.test"]);
    open["spec"]["visibility"] = json!({"public": true});
    r.fake.put(ROUTES, open);
    eventually("the public one", || {
        r.condition("open", "Programmed") == pair("True", "Programmed")
    })
    .await;
    r.fake
        .put(ROUTES, route("quiet", "chat", "off", &["c.example.test"]));
    eventually("the none provider", || {
        r.condition("quiet", "Programmed") == pair("False", "NotExposed")
    })
    .await;
    assert_eq!(r.condition("quiet", "Accepted"), pair("True", "Accepted"));
    r.stop().await;
}

#[tokio::test]
async fn an_operator_without_providers_watches_no_route() {
    let fake = Fake::new();
    let owner: OwnerOf = Arc::new(|_| OwnerHandle::none());
    let options = Options {
        watch_namespaces: Some(vec!["team".to_owned()]),
        ..Options::default()
    };
    let operator = Operator::new(
        fake.client(),
        Scripted::new(),
        MemoryStore::new(),
        owner,
        options,
    );
    let (stop, stopped) = oneshot::channel::<()>();
    let done = tokio::spawn(operator.run(async move {
        let _ = stopped.await;
    }));
    eventually("the watches", || fake.watchers_in(SERVICES, "team") >= 1).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(fake.watchers_in(ROUTES, "team"), 0);
    let _ = stop.send(());
    done.await.unwrap();
}
