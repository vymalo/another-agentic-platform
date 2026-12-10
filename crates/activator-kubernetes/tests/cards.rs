//! The card source against a fake API server and a stub agent: the conformance suite of `aap-ports`, and what only the adapter
//! shows (a card is fetched when the agent turns `Ready` and while it stays awake, never while it sleeps, and is kept).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use aap_activator_kubernetes::{Direct, KubernetesCards};
use aap_ports::testkit::CardsUnderTest;
use aap_ports::{Card, CardError, CardSource, RuntimeId};
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde_json::json;
use support::{Fake, ready, sleeping};
use tokio::sync::{Mutex, RwLock};
use tokio::task::JoinHandle;

const REFRESH: Duration = Duration::from_millis(150);

#[derive(Default)]
struct Stub {
    /// `scope/name` to the card it serves.
    cards: BTreeMap<String, Card>,
    hits: BTreeMap<String, u32>,
    /// Answer `500` this many times first.
    fail_first: u32,
}

type Shared = Arc<Mutex<Stub>>;

async fn serve(
    State(stub): State<Shared>,
    Path((scope, name)): Path<(String, String)>,
) -> Response {
    let mut stub = stub.lock().await;
    let key = format!("{scope}/{name}");
    *stub.hits.entry(key.clone()).or_default() += 1;
    if stub.fail_first > 0 {
        stub.fail_first -= 1;
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    match stub.cards.get(&key) {
        Some(card) => (
            [(axum::http::header::CONTENT_TYPE, card.content_type.clone())],
            card.bytes.clone(),
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

struct World {
    fake: Fake,
    stub: Shared,
    direct: Direct,
}

async fn world() -> World {
    let stub: Shared = Arc::default();
    let app = Router::new()
        .route("/{scope}/{name}/.well-known/agent-card.json", get(serve))
        .with_state(stub.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    World {
        fake: Fake::new(),
        stub,
        direct: Direct::with_resolver(move |id| {
            format!("http://{addr}/{}/{}", id.scope(), id.name())
        }),
    }
}

impl World {
    fn cards(&self) -> KubernetesCards {
        KubernetesCards::new(self.fake.client(), self.direct.clone())
            .unwrap()
            .with_refresh(REFRESH)
    }

    async fn serve_card(&self, id: &RuntimeId, card: Card) {
        self.stub
            .lock()
            .await
            .cards
            .insert(format!("{}/{}", id.scope(), id.name()), card);
    }

    async fn hits(&self, id: &RuntimeId) -> u32 {
        self.stub
            .lock()
            .await
            .hits
            .get(&format!("{}/{}", id.scope(), id.name()))
            .copied()
            .unwrap_or(0)
    }
}

fn card(text: &str) -> Card {
    Card {
        content_type: "application/json".into(),
        bytes: format!(r#"{{"name":"{text}"}}"#).into_bytes(),
    }
}

fn id() -> RuntimeId {
    RuntimeId::new("team-a", "coder")
}

/// Poll `check` until it holds, and fail with `what` after ten seconds.
async fn until<F, Fut>(what: &str, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let started = tokio::time::Instant::now();
    while !check().await {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "not within 10 s: {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn has(cards: &KubernetesCards, id: &RuntimeId, want: &Card) -> bool {
    cards.card(id).await.ok().flatten().as_ref() == Some(want)
}

// ------------------------------------------------------------------------------------------------ the conformance suite

/// The suite's `put` is an agent that is `Ready` and publishes the card; `break_source` is the source restarted while the API
/// server cannot be listed (it has not read the agents, so it cannot say), `mend` the API server back and the cards read again.
struct Harness {
    world: World,
    source: RwLock<KubernetesCards>,
    watches: Mutex<Vec<(String, JoinHandle<()>)>>,
    agents: Mutex<Vec<(RuntimeId, Card)>>,
}

impl Harness {
    async fn watch(&self, namespace: &str) {
        let source = self.source.read().await.clone();
        let mut watches = self.watches.lock().await;
        if !watches.iter().any(|(n, _)| n == namespace) {
            watches.push((namespace.to_owned(), tokio::spawn(source.watch(namespace))));
        }
    }
}

impl CardSource for Harness {
    async fn card(&self, agent: &RuntimeId) -> Result<Option<Card>, CardError> {
        self.source.read().await.card(agent).await
    }

    async fn remember(&self, agent: &RuntimeId, card: Card) {
        self.source.read().await.remember(agent, card).await;
    }
}

impl CardsUnderTest for Harness {
    async fn put(&self, agent: &RuntimeId, card: Card) {
        self.world.serve_card(agent, card.clone()).await;
        self.world.fake.put(ready(agent.scope(), agent.name()));
        self.watch(agent.scope()).await;
        self.agents.lock().await.push((agent.clone(), card.clone()));
        let source = self.source.read().await.clone();
        until("the card to be fetched", || async {
            has(&source, agent, &card).await
        })
        .await;
    }

    async fn break_source(&self) {
        self.world.fake.fail_list(500);
        let namespaces: Vec<String> = {
            let mut watches = self.watches.lock().await;
            let names = watches.iter().map(|(n, _)| n.clone()).collect();
            for (_, task) in watches.drain(..) {
                task.abort();
            }
            names
        };
        *self.source.write().await = self.world.cards();
        for namespace in namespaces {
            self.watch(&namespace).await;
        }
    }

    async fn mend(&self) {
        self.world.fake.mend_list();
        let source = self.source.read().await.clone();
        for (agent, card) in self.agents.lock().await.clone() {
            until("the card to be read again", || async {
                has(&source, &agent, &card).await
            })
            .await;
        }
    }
}

async fn make() -> Option<Harness> {
    let world = world().await;
    let source = world.cards();
    let harness = Harness {
        world,
        source: RwLock::new(source),
        watches: Mutex::default(),
        agents: Mutex::default(),
    };
    // A namespace to watch, so that the source has read the agents (an empty one) and can say "no card".
    harness.watch("seed").await;
    let source = harness.source.read().await.clone();
    until("the first list", || async { source.ready() }).await;
    Some(harness)
}
aap_ports::card_source_conformance!(make);

// ------------------------------------------------------------------------------------------------ what the adapter does

#[tokio::test]
async fn a_card_is_fetched_when_the_agent_turns_ready_and_not_while_it_sleeps() {
    let w = world().await;
    w.serve_card(&id(), card("one")).await;
    w.fake.put(sleeping("team-a", "coder"));
    let cards = w.cards();
    tokio::spawn(cards.watch("team-a"));
    until("the first list", || async { cards.ready() }).await;

    tokio::time::sleep(REFRESH * 3).await;
    assert_eq!(
        cards.card(&id()).await.unwrap(),
        None,
        "a sleeping agent is not asked"
    );
    assert_eq!(w.hits(&id()).await, 0);

    w.fake.set_status(
        "team-a",
        "coder",
        Some(json!({"runtime": {"provider": "kubernetes", "phase": "Ready", "replicas": 1}})),
    );
    until("the card", || async {
        has(&cards, &id(), &card("one")).await
    })
    .await;
}

#[tokio::test]
async fn the_card_is_served_as_the_agent_published_it() {
    let w = world().await;
    let published = Card {
        content_type: "application/a2a+json; charset=utf-8".into(),
        bytes: br#"{ "name" : "coder",  "skills": [] }"#.to_vec(),
    };
    w.serve_card(&id(), published.clone()).await;
    w.fake.put(ready("team-a", "coder"));
    let cards = w.cards();
    tokio::spawn(cards.watch("team-a"));
    until("the card", || async {
        has(&cards, &id(), &published).await
    })
    .await;
}

#[tokio::test]
async fn an_awake_agent_is_asked_again_every_refresh_and_a_sleeping_one_is_not() {
    let w = world().await;
    w.serve_card(&id(), card("one")).await;
    w.fake.put(ready("team-a", "coder"));
    let cards = w.cards();
    tokio::spawn(cards.watch("team-a"));
    until("the card", || async {
        has(&cards, &id(), &card("one")).await
    })
    .await;

    // It changes while the agent is awake: the next refresh has it.
    w.serve_card(&id(), card("two")).await;
    until("the changed card", || async {
        has(&cards, &id(), &card("two")).await
    })
    .await;

    // It falls asleep: no more requests, and the card it had is still served.
    w.fake.set_status(
        "team-a",
        "coder",
        Some(sleeping("team-a", "coder")["status"].clone()),
    );
    tokio::time::sleep(REFRESH).await;
    let hits = w.hits(&id()).await;
    w.serve_card(&id(), card("three")).await;
    tokio::time::sleep(REFRESH * 4).await;
    assert_eq!(w.hits(&id()).await, hits, "a sleeping agent is not asked");
    assert!(has(&cards, &id(), &card("two")).await, "its card stays");

    // It wakes: the card is fetched again, so an upgraded agent's card replaces the old one.
    w.fake.set_status(
        "team-a",
        "coder",
        Some(json!({"runtime": {"provider": "kubernetes", "phase": "Ready", "replicas": 1}})),
    );
    until("the card of the woken agent", || async {
        has(&cards, &id(), &card("three")).await
    })
    .await;
}

#[tokio::test]
async fn a_deleted_agent_loses_its_card() {
    let w = world().await;
    w.serve_card(&id(), card("one")).await;
    w.fake.put(ready("team-a", "coder"));
    let cards = w.cards();
    tokio::spawn(cards.watch("team-a"));
    until("the card", || async {
        has(&cards, &id(), &card("one")).await
    })
    .await;
    w.fake.remove("team-a", "coder");
    until("the card to go", || async {
        cards.card(&id()).await.unwrap().is_none()
    })
    .await;
    let hits = w.hits(&id()).await;
    tokio::time::sleep(REFRESH * 3).await;
    assert_eq!(w.hits(&id()).await, hits, "and nobody asks for it any more");
}

#[tokio::test]
async fn a_fetch_that_fails_is_tried_again() {
    let w = world().await;
    w.serve_card(&id(), card("one")).await;
    w.stub.lock().await.fail_first = 2;
    w.fake.put(ready("team-a", "coder"));
    let cards = w.cards();
    tokio::spawn(cards.watch("team-a"));
    until("the card after two failures", || async {
        has(&cards, &id(), &card("one")).await
    })
    .await;
    assert!(w.hits(&id()).await >= 3);
}

#[tokio::test]
async fn what_is_not_a_json_object_is_never_kept() {
    let w = world().await;
    for body in ["<html>not a card</html>", "[1,2]", "\"x\"", ""] {
        w.serve_card(
            &id(),
            Card {
                content_type: "text/html".into(),
                bytes: body.as_bytes().to_vec(),
            },
        )
        .await;
        w.fake.put(ready("team-a", "coder"));
        let cards = w.cards();
        let watch = tokio::spawn(cards.watch("team-a"));
        until("a fetch", || async { w.hits(&id()).await > 0 }).await;
        tokio::time::sleep(REFRESH).await;
        assert_eq!(cards.card(&id()).await.unwrap(), None, "{body:?}");
        watch.abort();
        w.stub.lock().await.hits.clear();
    }
    // The same for a card the activator brings.
    let cards = w.cards();
    tokio::spawn(cards.watch("team-b"));
    until("the first list", || async { cards.ready() }).await;
    cards
        .remember(
            &RuntimeId::new("team-b", "x"),
            Card {
                content_type: "text/html".into(),
                bytes: b"<p>".to_vec(),
            },
        )
        .await;
    assert_eq!(
        cards.card(&RuntimeId::new("team-b", "x")).await.unwrap(),
        None
    );
}

#[tokio::test]
async fn a_source_that_has_not_read_the_agents_cannot_say_and_one_that_has_can() {
    let w = world().await;
    let cards = w.cards();
    assert!(
        matches!(cards.card(&id()).await, Err(CardError::Unavailable(_))),
        "no watch was started"
    );
    w.fake.fail_list(500);
    let watch = tokio::spawn(cards.watch("team-a"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(matches!(
        cards.card(&id()).await,
        Err(CardError::Unavailable(_))
    ));
    assert!(!cards.ready());
    w.fake.mend_list();
    until("the first list", || async { cards.ready() }).await;
    assert_eq!(cards.card(&id()).await.unwrap(), None);
    watch.abort();
}

#[tokio::test]
async fn an_api_server_that_goes_away_does_not_take_the_cards_with_it() {
    let w = world().await;
    w.serve_card(&id(), card("one")).await;
    w.fake.put(ready("team-a", "coder"));
    let cards = w.cards();
    tokio::spawn(cards.watch("team-a"));
    until("the card", || async {
        has(&cards, &id(), &card("one")).await
    })
    .await;
    w.fake.fail_list(500);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(has(&cards, &id(), &card("one")).await);
}

#[tokio::test]
async fn stopping_the_watch_stops_the_fetches() {
    let w = world().await;
    w.serve_card(&id(), card("one")).await;
    w.fake.put(ready("team-a", "coder"));
    let cards = w.cards();
    let watch = tokio::spawn(cards.watch("team-a"));
    until("the card", || async {
        has(&cards, &id(), &card("one")).await
    })
    .await;
    watch.abort();
    let _ = watch.await;
    tokio::time::sleep(REFRESH).await;
    let hits = w.hits(&id()).await;
    tokio::time::sleep(REFRESH * 4).await;
    assert_eq!(w.hits(&id()).await, hits);
}

#[tokio::test]
async fn only_the_agents_of_the_namespaces_watched_are_listed_and_asked() {
    let w = world().await;
    let other = RuntimeId::new("team-b", "coder");
    w.serve_card(&id(), card("a")).await;
    w.serve_card(&other, card("b")).await;
    w.fake.put(ready("team-a", "coder"));
    w.fake.put(ready("team-b", "coder"));
    let cards = w.cards();
    tokio::spawn(cards.watch("team-a"));
    until("the card", || async {
        has(&cards, &id(), &card("a")).await
    })
    .await;
    tokio::time::sleep(REFRESH * 3).await;
    assert_eq!(cards.card(&other).await.unwrap(), None);
    assert_eq!(w.hits(&other).await, 0);
}
