//! [`KubernetesCards`]: the card of each agent, kept in memory, so that discovery needs no running agent.
//!
//! * **Where a card comes from.** The agent's own answer to `GET /.well-known/agent-card.json` through `<name>-direct`, fetched
//!   when the agent turns `Ready` (`status.runtime.phase` `Ready`, no `status.sleep`) and every
//!   [`DEFAULT_REFRESH`] while it stays awake. A fetch that fails is tried again with a growing wait. A sleeping agent keeps the
//!   card it had; the next time it is `Ready` the card is fetched again, so an upgraded agent's card replaces the old one.
//! * **What is kept.** The bytes and the media type, as the agent published them, and only a `200` whose body is JSON and at most
//!   [`MAX_CARD_BYTES`]. A deleted `AgentService` loses its card.
//! * **When the source says it cannot be read.** [`card`](CardSource::card) is [`CardError::Unavailable`] until the first list of
//!   every namespace watched has been read, and until a watch was started at all: an empty cache that has not looked is not "no
//!   card", and the activator would wake the agent for it. After that it is the cache, and an API server that goes away does
//!   not take the cards with it.
//! * **A card the activator brought** (a never-seen card that took the wake path) is kept by
//!   [`remember`](CardSource::remember) under the same rules.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use aap_api::AgentService;
use aap_ports::{Card, CardError, CardSource, RuntimeId};
use futures::StreamExt;
use kube::runtime::{WatchStreamExt, watcher};
use kube::{Api, Client, ResourceExt};
use tokio::sync::RwLock;
use tokio::task::{AbortHandle, JoinSet};

use crate::direct::Direct;
use crate::waker::is_ready;

/// How often an awake agent's card is fetched again.
pub const DEFAULT_REFRESH: Duration = Duration::from_secs(5 * 60);

/// The most bytes of a card that are kept: a card is a few kilobytes.
pub const MAX_CARD_BYTES: usize = 1024 * 1024;

/// The A2A card's path.
pub const CARD_PATH: &str = "/.well-known/agent-card.json";

const FETCH_TIMEOUT: Duration = Duration::from_secs(10);
const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_LAST: Duration = Duration::from_secs(60);

struct Shared {
    client: Client,
    http: reqwest::Client,
    direct: Direct,
    refresh: Duration,
    cards: RwLock<HashMap<RuntimeId, Card>>,
    /// Watches started, and those whose first list has not been read yet.
    started: AtomicUsize,
    pending: AtomicUsize,
}

/// A [`CardSource`] that keeps what the agents of the namespaces it watches last published. Cheap to clone; clones share the
/// cache.
#[derive(Clone)]
pub struct KubernetesCards {
    shared: Arc<Shared>,
}

impl fmt::Debug for KubernetesCards {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KubernetesCards").finish_non_exhaustive()
    }
}

impl KubernetesCards {
    /// A source that reads the `AgentService`s through `client` and fetches the cards at the addresses `direct` gives. Nothing
    /// is read until [`watch`](Self::watch) is run. It needs `list` and `watch` on `agentservices`.
    ///
    /// # Errors
    ///
    /// The HTTP client cannot be built.
    pub fn new(client: Client, direct: Direct) -> Result<Self, reqwest::Error> {
        // reqwest 0.12 has no provider of its own: it needs the process default (the binaries install it first; a test or a library user may not have).
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .pool_max_idle_per_host(0)
            .build()?;
        Ok(Self {
            shared: Arc::new(Shared {
                client,
                http,
                direct,
                refresh: DEFAULT_REFRESH,
                cards: RwLock::default(),
                started: AtomicUsize::new(0),
                pending: AtomicUsize::new(0),
            }),
        })
    }

    /// Fetch the cards of awake agents every `refresh` instead of [`DEFAULT_REFRESH`]. Call it before the first clone.
    #[must_use]
    pub fn with_refresh(mut self, refresh: Duration) -> Self {
        if let Some(shared) = Arc::get_mut(&mut self.shared) {
            shared.refresh = refresh;
        }
        self
    }

    /// Whether the source can answer: a watch was started and every one has read its first list.
    #[must_use]
    pub fn ready(&self) -> bool {
        self.shared.started.load(Ordering::Acquire) > 0
            && self.shared.pending.load(Ordering::Acquire) == 0
    }

    /// Watch the `AgentService`s of `namespace` and keep their cards. The watch is **registered when this is called** (so the
    /// source is unreadable from then until the first list is in), and runs when the returned future is polled: spawn it, and
    /// drop or abort it to stop (the fetches it started stop with it). It never ends by itself.
    pub fn watch(&self, namespace: &str) -> impl Future<Output = ()> + Send + 'static {
        self.shared.started.fetch_add(1, Ordering::AcqRel);
        self.shared.pending.fetch_add(1, Ordering::AcqRel);
        let shared = Arc::clone(&self.shared);
        let namespace = namespace.to_owned();
        async move { shared.watch(namespace).await }
    }
}

impl Shared {
    async fn watch(self: Arc<Self>, namespace: String) {
        let api: Api<AgentService> = Api::namespaced(self.client.clone(), &namespace);
        let mut events = pin!(watcher(api, watcher::Config::default()).default_backoff());
        // One fetching task per awake agent; the set aborts every one of them when this future is dropped.
        let mut tasks = JoinSet::new();
        let mut fetching: HashMap<String, AbortHandle> = HashMap::new();
        let mut listed: Option<HashSet<String>> = None;
        let mut synced = false;
        while let Some(event) = events.next().await {
            match event {
                Ok(watcher::Event::Init) => listed = Some(HashSet::new()),
                Ok(watcher::Event::InitApply(agent)) => {
                    if let Some(names) = listed.as_mut() {
                        names.insert(agent.name_any());
                    }
                    self.observe(&namespace, &agent, &mut tasks, &mut fetching);
                }
                Ok(watcher::Event::InitDone) => {
                    // What the list does not have is gone, and its card with it.
                    if let Some(names) = listed.take() {
                        let gone: Vec<String> = fetching
                            .keys()
                            .filter(|n| !names.contains(*n))
                            .cloned()
                            .collect();
                        for name in gone {
                            self.forget(&namespace, &name, &mut fetching).await;
                        }
                        self.forget_unlisted(&namespace, &names).await;
                    }
                    if !synced {
                        synced = true;
                        self.pending.fetch_sub(1, Ordering::AcqRel);
                    }
                }
                Ok(watcher::Event::Apply(agent)) => {
                    self.observe(&namespace, &agent, &mut tasks, &mut fetching);
                }
                Ok(watcher::Event::Delete(agent)) => {
                    self.forget(&namespace, &agent.name_any(), &mut fetching)
                        .await;
                }
                Err(e) => tracing::warn!(%namespace, "the watch of the agents failed: {e}"),
            }
            // Reap the tasks that ended (a panic is the only way a fetching task ends).
            while let Some(done) = tasks.try_join_next() {
                if let Err(e) = done {
                    tracing::error!(%namespace, "a card fetch stopped: {e}");
                }
            }
        }
    }

    /// An agent seen: fetching its card while it is awake and `Ready`, not otherwise (its card stays).
    fn observe(
        self: &Arc<Self>,
        namespace: &str,
        agent: &AgentService,
        tasks: &mut JoinSet<()>,
        fetching: &mut HashMap<String, AbortHandle>,
    ) {
        let name = agent.name_any();
        let awake = is_ready(agent);
        // A task that has finished (it never does, but a panic ends it) is replaced.
        if fetching.get(&name).is_some_and(AbortHandle::is_finished) {
            fetching.remove(&name);
        }
        match (awake, fetching.contains_key(&name)) {
            (true, false) => {
                let shared = Arc::clone(self);
                let id = RuntimeId::new(namespace, &name);
                fetching.insert(
                    name,
                    tasks.spawn(async move { shared.keep_fresh(id).await }),
                );
            }
            (false, true) => {
                if let Some(handle) = fetching.remove(&name) {
                    handle.abort();
                }
            }
            _ => {}
        }
    }

    async fn forget(
        &self,
        namespace: &str,
        name: &str,
        fetching: &mut HashMap<String, AbortHandle>,
    ) {
        if let Some(handle) = fetching.remove(name) {
            handle.abort();
        }
        self.cards
            .write()
            .await
            .remove(&RuntimeId::new(namespace, name));
    }

    /// Drop the cards of `namespace` whose agent the list did not have.
    async fn forget_unlisted(&self, namespace: &str, names: &HashSet<String>) {
        self.cards
            .write()
            .await
            .retain(|id, _| id.scope() != namespace || names.contains(id.name()));
    }

    /// Fetch the card now, and again every `refresh`; a failure is tried again after a wait that doubles to a minute.
    async fn keep_fresh(&self, id: RuntimeId) {
        let mut wait = RETRY_FIRST;
        loop {
            match self.fetch(&id).await {
                Ok(card) => {
                    self.cards.write().await.insert(id.clone(), card);
                    wait = RETRY_FIRST;
                    tokio::time::sleep(self.refresh).await;
                }
                Err(why) => {
                    tracing::debug!(agent = %id, "the card could not be fetched: {why}");
                    tokio::time::sleep(wait).await;
                    wait = (wait * 2).min(RETRY_LAST);
                }
            }
        }
    }

    async fn fetch(&self, id: &RuntimeId) -> Result<Card, &'static str> {
        let mut response = self
            .http
            .get(self.direct.url(id, CARD_PATH))
            .header("accept", "application/json")
            .timeout(FETCH_TIMEOUT)
            .send()
            .await
            .map_err(|_| "the agent did not answer")?;
        if response.status() != reqwest::StatusCode::OK {
            return Err("the agent did not answer 200");
        }
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/json")
            .to_owned();
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| "the answer could not be read")?
        {
            if bytes.len() + chunk.len() > MAX_CARD_BYTES {
                return Err("the card is too large");
            }
            bytes.extend_from_slice(&chunk);
        }
        keepable(content_type, bytes).ok_or("the answer is not a JSON object")
    }
}

/// A card to keep: the bytes must be a JSON object, and no more than [`MAX_CARD_BYTES`].
fn keepable(content_type: String, bytes: Vec<u8>) -> Option<Card> {
    if bytes.len() > MAX_CARD_BYTES {
        return None;
    }
    serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()
        .filter(serde_json::Value::is_object)?;
    Some(Card {
        content_type,
        bytes,
    })
}

impl CardSource for KubernetesCards {
    async fn card(&self, agent: &RuntimeId) -> Result<Option<Card>, CardError> {
        if !self.ready() {
            return Err(CardError::Unavailable(
                "the agents have not been listed yet".into(),
            ));
        }
        Ok(self.shared.cards.read().await.get(agent).cloned())
    }

    async fn remember(&self, agent: &RuntimeId, card: Card) {
        if let Some(card) = keepable(card.content_type, card.bytes) {
            self.shared.cards.write().await.insert(agent.clone(), card);
        }
    }
}
