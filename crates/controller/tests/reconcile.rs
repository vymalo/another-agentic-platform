//! One pass at a time: the reconcilers of the controller against the `Memory` providers of
//! `aap-ports` and a fake API server (`tests/support`). The real `kube::Client` makes the real
//! requests (the finalizer helper's JSON patches, the server-side apply of the status, the Events), so
//! what is checked is the controller's own code; what a real API server says is the kind job's.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::sync::Arc;
use std::time::Duration;

use aap_api::{AgentConfig, AgentService};
use aap_controller::{
    Context, FINALIZER, Metrics, Options, OwnerOf, metric, reconcile_config, reconcile_service,
    service_error_policy,
};
use aap_ports::RuntimeProvider as _;
use aap_ports::memory::{MemoryRuntime, MemoryStore};
use aap_ports::{
    Classify, ErrorClass, Issue, IssueReason, OwnerHandle, Phase, Role, RuntimeId, RuntimeStatus,
};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;
use kube::runtime::controller::Action;
use serde_json::{Value, json};
use support::Fake;
use support::scripted::Scripted;

const NS: &str = "another-agentic-system";
const SERVICES: &str = "agentservices";
const CONFIGS: &str = "agentconfigs";
const ENDPOINTS: &str = "modelendpoints";
const PROVIDERS: &str = "toolproviders";

// ------------------------------------------------------------------ fixtures

/// An example as its two documents.
fn example(name: &str) -> (Value, Value) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(format!("{name}.yaml"));
    let text = std::fs::read_to_string(&path).unwrap();
    let mut service = None;
    let mut config = None;
    for doc in serde_yaml::Deserializer::from_str(&text) {
        let d: Value = serde::Deserialize::deserialize(doc).unwrap();
        match d["kind"].as_str() {
            Some("AgentService") => service = Some(d),
            _ => config = Some(d),
        }
    }
    (service.unwrap(), config.unwrap())
}

/// The cluster, the providers and the context of one test. Every test builds its own, so tests share
/// nothing (the lesson of S4's first CI run, in memory).
struct World {
    fake: Fake,
    runtime: MemoryRuntime,
    store: MemoryStore,
    ctx: Arc<Context<Scripted, MemoryStore>>,
    metrics: Arc<Metrics>,
    /// What the drain controller is told about each revision; nothing is scripted until a test does.
    activity: aap_ports::memory::MemoryRevisionActivity,
    name: String,
}

fn owner() -> OwnerOf {
    Arc::new(|svc: &AgentService| {
        OwnerHandle::new(format!(
            "owner:{}",
            svc.metadata.uid.clone().unwrap_or_default()
        ))
    })
}

fn clock() -> aap_controller::Clock {
    Arc::new(|| Time("2026-10-05T10:00:00Z".parse().unwrap()))
}

impl World {
    /// The service and config of `example`, applied.
    fn new(example_name: &str) -> Self {
        Self::with(example_name, MemoryRuntime::new(), MemoryStore::new())
    }

    fn with(example_name: &str, runtime: MemoryRuntime, store: MemoryStore) -> Self {
        Self::build(example_name, Scripted::wrapping(runtime), store)
    }

    fn with_runtime(example_name: &str, runtime: Scripted) -> Self {
        Self::build(example_name, runtime, MemoryStore::new())
    }

    fn build(example_name: &str, scripted: Scripted, store: MemoryStore) -> Self {
        Self::build_with(example_name, scripted, store, Options::default())
    }

    /// A world whose registry is served (or not), as the composition root says.
    fn with_options(example_name: &str, options: Options) -> Self {
        Self::build_with(
            example_name,
            Scripted::wrapping(MemoryRuntime::new()),
            MemoryStore::new(),
            options,
        )
    }

    fn build_with(
        example_name: &str,
        scripted: Scripted,
        store: MemoryStore,
        options: Options,
    ) -> Self {
        let runtime = scripted.inner.clone();
        let (service, config) = example(example_name);
        let fake = Fake::new();
        let name = service["metadata"]["name"].as_str().unwrap().to_owned();
        fake.put(SERVICES, service);
        fake.put(CONFIGS, config);
        let metrics = Arc::new(Metrics::new());
        let activity = aap_ports::memory::MemoryRevisionActivity::new();
        let ctx = Arc::new(
            Context::new(fake.client(), scripted, store.clone(), owner(), options)
                .with_clock(clock())
                .with_metrics(metrics.clone())
                .with_revision_activity(Arc::new(activity.clone())),
        );
        Self {
            fake,
            runtime,
            store,
            ctx,
            metrics,
            activity,
            name,
        }
    }

    fn id(&self) -> RuntimeId {
        RuntimeId::new(NS, &self.name)
    }

    fn service(&self) -> Value {
        self.fake
            .get(SERVICES, NS, &self.name)
            .expect("the service")
    }

    /// One pass over the object as the cluster has it now.
    async fn pass(&self) -> Result<Action, aap_controller::Error> {
        let svc: AgentService = serde_json::from_value(self.service()).unwrap();
        reconcile_service(Arc::new(svc), self.ctx.clone()).await
    }

    /// Two passes: the first adds the finalizer (and the patch is what brings the second).
    async fn settle(&self) -> Action {
        self.pass().await.unwrap();
        self.pass().await.unwrap()
    }

    fn status(&self) -> Value {
        self.service()["status"].clone()
    }

    fn edit_service(&self, change: impl FnOnce(&mut Value)) {
        let mut s = self.service();
        change(&mut s);
        self.fake.put(SERVICES, s);
    }

    fn edit_config(&self, change: impl FnOnce(&mut Value)) {
        let mut c = self.fake.get(CONFIGS, NS, &self.name).unwrap();
        change(&mut c);
        self.fake.put(CONFIGS, c);
    }
}

/// `(status, reason)` of a condition.
fn cond(status: &Value, type_: &str) -> (String, String) {
    let c = status["conditions"]
        .as_array()
        .and_then(|cs| cs.iter().find(|c| c["type"] == type_))
        .unwrap_or_else(|| panic!("no condition {type_} in {status}"));
    (
        c["status"].as_str().unwrap().to_owned(),
        c["reason"].as_str().unwrap().to_owned(),
    )
}

fn is(status: &Value, type_: &str, truth: &str, reason: &str) {
    assert_eq!(
        cond(status, type_),
        (truth.to_owned(), reason.to_owned()),
        "{type_} in {status}"
    );
}

fn requeue_after(action: &Action) -> Duration {
    // `Action` has no accessor; its Debug form is `Action { requeue_after: Some(300s) }`.
    let text = format!("{action:?}");
    let secs = text
        .split("Some(")
        .nth(1)
        .and_then(|t| t.split('s').next())
        .unwrap_or_else(|| panic!("no requeue in {text}"));
    Duration::from_secs(secs.parse().unwrap())
}

// -------------------------------------------------------------------- tests

#[tokio::test]
async fn the_first_pass_only_adds_the_finalizer() {
    let w = World::new("chat");
    w.pass().await.unwrap();
    assert_eq!(
        w.service()["metadata"]["finalizers"],
        json!([FINALIZER]),
        "the finalizer is there before anything is created"
    );
    assert!(
        w.runtime.ids().is_empty(),
        "nothing is created before the finalizer"
    );
    assert!(w.service().get("status").is_none());
    // The finalizer is added with a JSON patch that tests what it found, never a blind overwrite.
    let patch = w.fake.writes().pop().unwrap();
    assert!(patch.content_type.contains("json-patch"));
    assert_eq!(patch.body.unwrap()[0]["op"], "test");
}

/// kube's `finalizer` helper ends the pass that adds the finalizer with `Action::await_change()`: the patch
/// "will cause a new reconciliation". A watch event that never comes then leaves a new service without a
/// status for ever, because no timer was set. It gets the timer of a service that is being set up.
#[tokio::test]
async fn the_pass_that_adds_the_finalizer_still_asks_to_be_looked_at_again() {
    let w = World::new("chat");
    let action = w.pass().await.unwrap();
    assert_eq!(
        requeue_after(&action),
        Options::default().resync.pending,
        "{action:?}"
    );
    // A pass that has more to do than adding the finalizer keeps its own timer.
    let action = w.pass().await.unwrap();
    assert_eq!(requeue_after(&action), Options::default().resync.settled);
}

/// A request that is received and never answered must not hold a pass for ever (kube-client sets no timeout
/// for a response, because a watch is one). The pass is cut at the limit and fails as a transient error, which
/// the error policy retries; the next pass starts afresh.
#[tokio::test(start_paused = true)]
async fn a_request_that_is_never_answered_ends_the_pass() {
    let w = World::with_options(
        "chat",
        Options {
            pass_timeout: Duration::from_secs(30),
            ..Options::default()
        },
    );
    // The finalizer's patch is received and never answered.
    w.fake.stall_next("PATCH", "/agentservices/chat", 1);
    let outcome = tokio::time::timeout(Duration::from_secs(300), w.pass())
        .await
        .expect("the pass ended: it was cut short, not left waiting for an answer for ever");
    let err = outcome.unwrap_err();
    assert!(
        matches!(err, aap_controller::Error::TimedOut(limit) if limit == Duration::from_secs(30)),
        "{err}"
    );
    assert_eq!(err.class(), ErrorClass::Transient);
    assert_eq!(
        w.metrics
            .get(metric::PASS_TIMEOUTS, &[("controller", "agentservice")]),
        1
    );
    // The error policy asks for another pass soon.
    let svc: AgentService = serde_json::from_value(w.service()).unwrap();
    let action = service_error_policy(Arc::new(svc), &err, w.ctx.clone());
    assert_eq!(requeue_after(&action), Duration::from_secs(5));
    // The stalled request never reached the object. The next pass is a new one, and gets through.
    assert!(w.service()["metadata"].get("finalizers").is_none());
    w.settle().await;
    is(&w.status(), "Ready", "True", "Reconciled");
}

#[tokio::test]
async fn a_served_registry_lists_a_ready_service_and_a_full_one_lists_nothing() {
    use std::sync::atomic::Ordering;

    let full = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let w = World::with_options(
        "chat",
        Options {
            registry: aap_controller::RegistryMode::Enabled,
            registry_full: full.clone(),
            ..Options::default()
        },
    );
    w.settle().await;
    let status = w.status();
    is(&status, "Listed", "True", "Listed");
    is(&status, "Ready", "True", "Reconciled");

    // The registry says it would pass a limit: the next pass says so, and the agent stays Ready.
    full.store(true, Ordering::Release);
    w.settle().await;
    let status = w.status();
    is(&status, "Listed", "False", "RegistryFull");
    is(&status, "Ready", "True", "Reconciled");
    assert_eq!(
        status["state"], "Ready",
        "Listed informs and never gates Ready"
    );

    full.store(false, Ordering::Release);
    w.settle().await;
    is(&w.status(), "Listed", "True", "Listed");
}

#[tokio::test]
async fn a_new_service_gets_a_runtime_a_store_and_a_ready_status() {
    let w = World::new("chat");
    let next = w.settle().await;

    let spec = w.runtime.spec(&w.id()).expect("the runtime was ensured");
    let status = w.status();
    assert_eq!(status["observedGeneration"], 1);
    assert_eq!(status["state"], "Ready");
    is(&status, "ConfigResolved", "True", "Resolved");
    is(&status, "StoreReady", "True", "SecretReferenced");
    is(&status, "RuntimeReady", "True", "Ready");
    is(&status, "Ready", "True", "Reconciled");
    // The registry is S7: nothing lists the agent, and the status says why instead of staying silent.
    is(&status, "Listed", "False", "RegistryDisabled");
    assert_eq!(
        status["runtime"],
        json!({"provider": "memory", "phase": "Ready", "replicas": 1})
    );
    assert_eq!(status["config"]["name"], "chat");
    assert_eq!(status["config"]["digest"], json!(spec.digest));
    assert_eq!(status["config"]["observedGeneration"], 1);
    assert_eq!(
        status["endpoints"]["agentCard"],
        format!("http://chat.{NS}.svc:8080/.well-known/agent-card.json")
    );
    assert_eq!(
        status["endpoints"]["a2a"],
        format!("http://chat.{NS}.svc:8080/")
    );
    assert_eq!(
        requeue_after(&next),
        Duration::from_secs(300),
        "settled: the timer is the net"
    );
    // The store was asked, with the service's identity.
    assert!(w.store.spec(&aap_ports::StoreId::new(NS, "chat")).is_some());
    // The owner is the object's own, as the owner function made it.
    assert_eq!(spec.owner.token(), "owner:uid-chat");
    // One Event: Ready.
    let events = w.fake.events();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["type"], "Normal");
    assert_eq!(events[0]["reason"], "Reconciled");
    assert_eq!(events[0]["regarding"]["name"], "chat");
    assert_eq!(
        w.metrics.get(metric::STATE_CHANGES, &[("state", "Ready")]),
        1
    );
}

/// A pass runs on a worker of the runtime, whose stack is 2 MiB, and an unoptimised build copies every future a
/// wrapper holds by value onto the stack at each level. Wrapped in spans that way a pass needed 1.6 MiB here
/// and more than a worker has with the real providers (*seen 2026-11-15*: the operator of a test build aborted
/// on its first apply against a real API server). Boxed (`aap_trace::Span::scope`, `aap_trace::step`,
/// `pass::bounded`) it needs under half a mebibyte, so a whole life of a service in one mebibyte holds the
/// boxes in place.
#[test]
fn a_whole_life_of_a_service_fits_in_a_mebibyte_of_stack() {
    let life = std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async {
                    let w = World::new("coder");
                    w.settle().await;
                    assert_eq!(w.status()["state"], "Ready");
                    w.fake.delete(SERVICES, NS, "coder");
                    w.pass().await.unwrap();
                    assert!(w.fake.get(SERVICES, NS, "coder").is_none());
                });
        })
        .unwrap();
    life.join()
        .expect("the passes of a service fit in the stack");
}

#[tokio::test]
async fn a_pass_that_finds_nothing_new_writes_nothing() {
    let w = World::new("chat");
    w.settle().await;
    w.fake.clear_calls();
    w.pass().await.unwrap();
    assert!(
        w.fake.writes().is_empty(),
        "no status patch, no Event: {:?}",
        w.fake.writes()
    );
    assert_eq!(w.fake.events().len(), 1);
}

#[tokio::test]
async fn a_changed_config_is_a_new_digest_and_a_rollout() {
    let w = World::new("chat");
    w.settle().await;
    let before = w.runtime.spec(&w.id()).unwrap().digest;

    w.edit_config(|c| {
        c["spec"]["harness"]["adam"]["agent"]["folder"]["files"]["instructions.md"] =
            json!("---\nname: chat\n---\nA different instruction.");
    });
    w.pass().await.unwrap();

    let after = w.runtime.spec(&w.id()).unwrap().digest;
    assert_ne!(
        before, after,
        "adam reads its folder at startup only: a changed folder must roll the pods"
    );
    let status = w.status();
    assert_eq!(status["config"]["digest"], json!(after));
    assert_eq!(
        status["config"]["observedGeneration"], 2,
        "the generation of the config it resolved"
    );
    assert_eq!(
        status["observedGeneration"], 1,
        "the service itself did not change"
    );
}

#[tokio::test]
async fn an_invalid_config_blocks_the_service_and_leaves_what_runs_untouched() {
    let w = World::new("chat");
    w.settle().await;
    let running = w.runtime.spec(&w.id()).unwrap();

    w.edit_config(|c| {
        // A folder with no instructions: the CRD's schema accepts it, the reconciler's validation does not.
        c["spec"]["harness"]["adam"]["agent"]["folder"]["files"] =
            json!({"README.md": "no instructions"});
    });
    let next = w.pass().await.unwrap();
    assert_eq!(
        requeue_after(&next),
        Duration::from_secs(300),
        "only a change of the config helps, and its watch brings it"
    );

    assert_eq!(
        w.runtime.spec(&w.id()).unwrap(),
        running,
        "what runs is left as it is"
    );
    let status = w.status();
    assert_eq!(status["state"], "Blocked");
    is(&status, "ConfigResolved", "False", "ConfigInvalid");
    is(&status, "Ready", "False", "ConfigInvalid");
    is(&status, "StoreReady", "Unknown", "ConfigNotResolved");
    // What runs is still what was last observed, and was resolved from the old config.
    assert_eq!(status["runtime"]["phase"], "Ready");
    assert_eq!(status["config"]["digest"], json!(running.digest));
    let message = status["conditions"][0]["message"].as_str().unwrap();
    assert!(message.contains("instructions.md"), "{message}");
    let last = w.fake.events().pop().unwrap();
    assert_eq!(
        (last["type"].as_str(), last["reason"].as_str()),
        (Some("Warning"), Some("ConfigInvalid"))
    );

    // Fixing the config unblocks it with no help.
    w.edit_config(|c| {
        c["spec"]["harness"]["adam"]["agent"]["folder"]["files"] =
            json!({"instructions.md": "---\nname: chat\n---\nFixed."});
    });
    w.pass().await.unwrap();
    assert_eq!(w.status()["state"], "Ready");
    assert_ne!(w.runtime.spec(&w.id()).unwrap().digest, running.digest);
}

// ------------------------------------------------ the shared objects of the dashboard (D2)

/// The `ModelEndpoint` and the `ToolProvider` of an example file.
fn shared(name: &str) -> (Value, Value) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(format!("{name}.yaml"));
    let text = std::fs::read_to_string(path).unwrap();
    let docs: Vec<Value> = serde_yaml::Deserializer::from_str(&text)
        .map(|d| serde::Deserialize::deserialize(d).unwrap())
        .collect();
    let of = |kind: &str| docs.iter().find(|d| d["kind"] == kind).cloned().unwrap();
    (of("ModelEndpoint"), of("ToolProvider"))
}

/// The image the operator is given as its default, in these tests.
const DEFAULT_IMAGE: &str = "ghcr.io/vymalo/another-adam-rs/coder:sha-9a1fd4e@sha256:c3c178b7d73599f40d53f798616e510346abd3300a622b09b2bc233109f12b44";

/// The §60a example (`coder-me`): a config that references an endpoint and a provider and names no
/// image, on an operator that has a default one. Its two objects are **not** applied: each test says when.
fn dashboard_world() -> World {
    World::with_options(
        "coder-me",
        Options {
            default_agent_image: Some(DEFAULT_IMAGE.to_owned()),
            ..Options::default()
        },
    )
}

impl World {
    fn put_shared(&self) {
        let (endpoint, provider) = shared("coder-me");
        self.fake.put(ENDPOINTS, endpoint);
        self.fake.put(PROVIDERS, provider);
    }

    fn edit_shared(&self, plural: &str, name: &str, change: impl FnOnce(&mut Value)) {
        let mut o = self.fake.get(plural, NS, name).unwrap();
        change(&mut o);
        self.fake.put(plural, o);
    }

    fn message(&self) -> String {
        self.status()["conditions"][0]["message"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn digest(&self) -> String {
        self.runtime.spec(&self.id()).unwrap().digest
    }
}

fn env_of(spec: &aap_ports::RuntimeSpec, name: &str) -> Option<aap_ports::EnvValue> {
    spec.workloads[0]
        .container
        .env
        .iter()
        .find(|e| e.name == name)
        .map(|e| e.value.clone())
}

#[tokio::test]
async fn a_reference_to_an_object_that_is_not_there_blocks_the_service_and_names_it() {
    let w = dashboard_world();
    let next = w.settle().await;
    // The objects of a config are applied one request at a time, and the watch that would bring the
    // second can be lost: the service is looked at again in the `pending` period, not the settled one.
    assert_eq!(
        requeue_after(&next),
        Duration::from_secs(15),
        "a missing referent is read again soon"
    );

    let status = w.status();
    assert_eq!(status["state"], "Blocked");
    // ANR-1159: a referent that is not there yet says so, and is not `ConfigInvalid` (waiting fixes this one).
    is(&status, "ConfigResolved", "False", "ConfigReferentMissing");
    is(&status, "Ready", "False", "ConfigReferentMissing");
    let message = w.message();
    assert!(
        message.contains("ModelEndpoint \"gateway\"") && message.contains(NS),
        "{message}"
    );
    assert!(message.contains("ToolProvider \"websearch\""), "{message}");
    // Nothing is made out of half an agent: no runtime, no store.
    assert!(
        w.runtime.ids().is_empty(),
        "nothing in the pod spec: {:?}",
        w.runtime.ids()
    );
    assert!(
        w.store
            .spec(&aap_ports::StoreId::new(NS, &w.name))
            .is_none()
    );
    let last = w.fake.events().pop().unwrap();
    assert_eq!(
        (last["type"].as_str(), last["reason"].as_str()),
        (Some("Warning"), Some("ConfigReferentMissing"))
    );
    assert!(last["note"].as_str().unwrap().contains("gateway"));
}

#[tokio::test]
async fn a_reference_to_a_kind_whose_crd_is_not_installed_blocks_the_service_and_says_so() {
    // The API server answers a kind it does not serve with the plain text `404 page not found`, not with
    // a Status that names an object, and kube's `get_opt` calls that an error: the pass would fail, back
    // off and retry, and the status would never say anything. The pass reads it as what it is.
    let w = dashboard_world();
    w.fake.absent(&[ENDPOINTS, PROVIDERS]);
    let next = w.settle().await;

    let status = w.status();
    assert_eq!(status["state"], "Blocked");
    // ANR-1159: the referent is not there (the kind is not served yet), so the reason says wait, not refused.
    is(&status, "ConfigResolved", "False", "ConfigReferentMissing");
    let message = w.message();
    for who in ["ModelEndpoint \"gateway\"", "ToolProvider \"websearch\""] {
        assert!(
            message.contains(who)
                && message.contains("is not installed")
                && message.contains("deploy/operator-crds"),
            "{who} in {message}"
        );
    }
    assert!(
        w.runtime.ids().is_empty(),
        "nothing is made from half an agent"
    );
    // The pass found something to say, so it is not a failed pass: no error backoff, and the timer of a
    // missing referent (the CRDs are installed by hand, which no watch of ours sees until its backoff ends).
    assert_eq!(requeue_after(&next), Duration::from_secs(15));

    // The CRDs are installed, but the objects are not created yet: now they are only missing.
    w.fake.absent(&[]);
    w.pass().await.unwrap();
    assert!(w.message().contains("was not found"), "{}", w.message());
    assert!(!w.message().contains("is not installed"), "{}", w.message());

    // And created: the agent is made.
    w.put_shared();
    w.pass().await.unwrap();
    assert_eq!(w.status()["state"], "Ready", "{}", w.status());
}

/// The requests a pass made for objects of these kinds.
fn asked_for(w: &World, plurals: &[&str]) -> Vec<String> {
    w.fake
        .calls()
        .into_iter()
        .filter(|c| plurals.iter().any(|p| c.path.contains(&format!("/{p}"))))
        .map(|c| format!("{} {}?{}", c.method, c.path, c.query))
        .collect()
}

#[tokio::test]
async fn a_name_that_is_not_an_objects_is_blocked_before_any_request_is_made_with_it() {
    // A name goes into the path of the GET: `bad name` would make the pass fail for good, and
    // `x?watch=true` would add a query to it. The CRD asks for one character and no more.
    let w = dashboard_world();
    w.put_shared();
    w.edit_config(|c| {
        c["spec"]["model"]["endpointRef"]["name"] = json!("x?watch=true");
        c["spec"]["tools"]["mcpServers"]["websearch"]["providerRef"]["name"] = json!("bad name");
    });
    w.fake.clear_calls();
    let next = w.settle().await;

    let status = w.status();
    assert_eq!(status["state"], "Blocked", "{status}");
    is(&status, "ConfigResolved", "False", "ConfigInvalid");
    let message = w.message();
    assert!(
        message.contains("spec.model.endpointRef.name")
            && message.contains("mcpServers[websearch].providerRef.name")
            && message.contains("not the name of an object"),
        "{message}"
    );
    assert_eq!(
        asked_for(&w, &["modelendpoints", "toolproviders"]),
        Vec::<String>::new(),
        "nothing was requested under those names"
    );
    assert!(w.runtime.ids().is_empty());
    // It is a failure of the objects, not of the pass: a result, not an error to retry. Nothing but a
    // change of the config helps, and its watch brings that: the settled period.
    assert_eq!(requeue_after(&next), Duration::from_secs(300));

    // The name is fixed: the pass reads the object and the agent is made.
    w.edit_config(|c| {
        c["spec"]["model"]["endpointRef"]["name"] = json!("gateway");
        c["spec"]["tools"]["mcpServers"]["websearch"]["providerRef"]["name"] = json!("websearch");
    });
    w.pass().await.unwrap();
    assert_eq!(w.status()["state"], "Ready", "{}", w.status());
}

#[tokio::test]
async fn a_config_name_that_is_not_an_objects_is_blocked_before_any_request_is_made_with_it() {
    for name in ["bad name", "x?watch=true", "../agentservices/x", "UPPER"] {
        let w = World::new("chat");
        w.edit_service(|s| s["spec"]["configRef"]["name"] = json!(name));
        w.fake.clear_calls();
        w.settle().await;

        let status = w.status();
        assert_eq!(status["state"], "Blocked", "{name}: {status}");
        is(&status, "ConfigResolved", "False", "ConfigInvalid");
        let message = w.message();
        assert!(
            message.contains("AgentService spec.configRef.name")
                && message.contains("not the name of an object"),
            "{name}: {message}"
        );
        assert_eq!(
            asked_for(&w, &["agentconfigs"]),
            Vec::<String>::new(),
            "{name}: no request for a config"
        );
        assert!(w.runtime.ids().is_empty());
    }
}

#[tokio::test]
async fn a_referent_created_after_the_config_unblocks_it() {
    let w = dashboard_world();
    w.settle().await;
    assert_eq!(w.status()["state"], "Blocked");

    // The endpoint appears first: the provider is still named, alone.
    let (endpoint, provider) = shared("coder-me");
    w.fake.put(ENDPOINTS, endpoint);
    w.pass().await.unwrap();
    assert_eq!(w.status()["state"], "Blocked");
    let message = w.message();
    assert!(
        !message.contains("ModelEndpoint") && message.contains("ToolProvider \"websearch\""),
        "{message}"
    );
    assert!(w.runtime.ids().is_empty());

    // The provider appears: the agent is made, from both.
    w.fake.put(PROVIDERS, provider);
    w.pass().await.unwrap();
    let status = w.status();
    assert_eq!(status["state"], "Ready", "{status}");
    is(&status, "ConfigResolved", "True", "Resolved");
    let spec = w.runtime.spec(&w.id()).expect("the runtime was ensured");
    assert_eq!(status["config"]["digest"], json!(spec.digest));
    // What the pod gets is what the objects say: the endpoint's Secret keys, the operator's image.
    assert_eq!(
        env_of(&spec, "MODEL_BASE_URL"),
        Some(aap_ports::EnvValue::Secret(aap_ports::SecretRef::new(
            "agent-models",
            "GATEWAY_BASE_URL"
        )))
    );
    assert_eq!(spec.workloads[0].container.image, DEFAULT_IMAGE);
    assert!(
        spec.file_sets
            .iter()
            .any(|f| f.name.ends_with("-mcp") && f.files["mcp.json"].contains("websearch")),
        "{:?}",
        spec.file_sets
    );
}

#[tokio::test]
async fn an_edit_of_a_referent_rolls_the_digest() {
    let w = dashboard_world();
    w.put_shared();
    w.settle().await;
    assert_eq!(w.status()["state"], "Ready");
    let before = w.digest();

    // An endpoint's key moves to another Secret: the pods must read the new one, so they roll.
    w.edit_shared(ENDPOINTS, "gateway", |e| {
        e["spec"]["apiKeySecretRef"]["name"] = json!("rotated-models");
    });
    w.pass().await.unwrap();
    let after_endpoint = w.digest();
    assert_ne!(
        before, after_endpoint,
        "an endpoint's edit rolls its agents"
    );
    assert_eq!(w.status()["config"]["digest"], json!(after_endpoint));
    assert_eq!(
        env_of(&w.runtime.spec(&w.id()).unwrap(), "MODEL_API_KEY"),
        Some(aap_ports::EnvValue::Secret(aap_ports::SecretRef::new(
            "rotated-models",
            "GATEWAY_API_KEY"
        )))
    );
    // The config itself did not change.
    assert_eq!(w.status()["config"]["observedGeneration"], 1);

    // A provider's URL, the same.
    w.edit_shared(PROVIDERS, "websearch", |p| {
        p["spec"]["mcp"]["url"] =
            json!("http://another-search.another-agentic-system.svc:8080/mcp");
    });
    w.pass().await.unwrap();
    let after_provider = w.digest();
    assert_ne!(
        after_endpoint, after_provider,
        "a provider's edit rolls its agents"
    );

    // What only a person reads reaches no pod: the digest stays and nothing is written.
    w.fake.clear_calls();
    w.edit_shared(ENDPOINTS, "gateway", |e| {
        e["spec"]["title"] = json!("A new title");
        e["spec"]["models"] = json!(["another-alias"]);
    });
    w.edit_shared(PROVIDERS, "websearch", |p| {
        p["spec"]["title"] = json!("A new title");
    });
    w.fake.clear_calls();
    w.pass().await.unwrap();
    assert_eq!(w.digest(), after_provider);
    assert!(w.fake.writes().is_empty(), "{:?}", w.fake.writes());
}

#[tokio::test]
async fn deleting_a_referent_blocks_the_service_and_leaves_what_runs_untouched() {
    let w = dashboard_world();
    w.put_shared();
    w.settle().await;
    assert_eq!(w.status()["state"], "Ready");
    let running = w.runtime.spec(&w.id()).unwrap();

    w.fake.delete(ENDPOINTS, NS, "gateway");
    w.pass().await.unwrap();

    let status = w.status();
    assert_eq!(status["state"], "Blocked");
    // ANR-1159: the referent is gone, not the config wrong; putting it back unblocks the service by itself.
    is(&status, "ConfigResolved", "False", "ConfigReferentMissing");
    let message = w.message();
    assert!(message.contains("ModelEndpoint \"gateway\""), "{message}");
    assert!(
        !message.contains("ToolProvider"),
        "only what is missing: {message}"
    );
    // Nothing of the half-resolved agent reached the pods: what runs is what ran.
    assert_eq!(w.runtime.spec(&w.id()).unwrap(), running);
    assert_eq!(status["config"]["digest"], json!(running.digest));
    let last = w.fake.events().pop().unwrap();
    assert_eq!(last["reason"], "ConfigReferentMissing");

    // The same for a provider.
    let (endpoint, _) = shared("coder-me");
    w.fake.put(ENDPOINTS, endpoint);
    w.pass().await.unwrap();
    assert_eq!(w.status()["state"], "Ready");
    assert_eq!(
        w.digest(),
        running.digest,
        "the same objects, the same agent"
    );
    w.fake.delete(PROVIDERS, NS, "websearch");
    w.pass().await.unwrap();
    assert_eq!(w.status()["state"], "Blocked");
    assert!(w.message().contains("ToolProvider \"websearch\""));
    assert_eq!(w.runtime.spec(&w.id()).unwrap(), running);
}

#[tokio::test]
async fn a_config_with_no_image_is_blocked_without_a_default_and_runs_the_default_with_one() {
    // No default: the message says which setting of the operator's configuration file (ANR-962).
    let w = World::with_options("coder-me", Options::default());
    w.put_shared();
    w.settle().await;
    assert_eq!(w.status()["state"], "Blocked");
    let message = w.message();
    assert!(
        message.contains("spec.environment.image") && message.contains("defaults.agentImage"),
        "{message}"
    );
    assert!(w.runtime.ids().is_empty());

    // The same objects on an operator with a default run it, and a bump of the default rolls an agent
    // that names none and none that pins its own.
    let other = "ghcr.io/vymalo/another-adam-rs/coder:sha-aaaaaaa@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let digest_with = |default: &str, pinned: bool| {
        let default = default.to_owned();
        async move {
            let w = World::with_options(
                "coder-me",
                Options {
                    default_agent_image: Some(default),
                    ..Options::default()
                },
            );
            w.put_shared();
            if pinned {
                w.edit_config(|c| {
                    c["spec"]["environment"]["image"] = json!({"ref": "ghcr.io/x/y:own"});
                });
            }
            w.settle().await;
            assert_eq!(w.status()["state"], "Ready");
            w.runtime.spec(&w.id()).unwrap()
        }
    };
    let (a, b) = (
        digest_with(DEFAULT_IMAGE, false).await,
        digest_with(other, false).await,
    );
    assert_eq!(a.workloads[0].container.image, DEFAULT_IMAGE);
    assert_eq!(b.workloads[0].container.image, other);
    assert_ne!(
        a.digest, b.digest,
        "a new default rolls the agents that name none"
    );
    let (pa, pb) = (
        digest_with(DEFAULT_IMAGE, true).await,
        digest_with(other, true).await,
    );
    assert_eq!(pa.workloads[0].container.image, "ghcr.io/x/y:own");
    assert_eq!(
        pa.digest, pb.digest,
        "an agent that pins its own image is not rolled"
    );
}

#[tokio::test]
async fn an_inline_object_is_unaffected_by_the_operators_default_and_the_shared_kinds() {
    // The same `chat` under an operator with a default image and with none: the same agent.
    let plain = World::new("chat");
    plain.settle().await;
    let with_default = World::with_options(
        "chat",
        Options {
            default_agent_image: Some(DEFAULT_IMAGE.to_owned()),
            ..Options::default()
        },
    );
    with_default.settle().await;
    assert_eq!(plain.digest(), with_default.digest());
    // and it reads no ModelEndpoint or ToolProvider: it names none.
    assert!(
        with_default
            .fake
            .calls()
            .iter()
            .all(|c| !c.path.contains("modelendpoints") && !c.path.contains("toolproviders")),
        "{:?}",
        with_default.fake.calls()
    );
}

#[tokio::test]
async fn a_missing_config_is_a_condition_and_creates_nothing() {
    let w = World::new("chat");
    w.fake.delete(CONFIGS, NS, "chat");
    let next = w.settle().await;
    let status = w.status();
    assert_eq!(status["state"], "Blocked");
    is(&status, "ConfigResolved", "False", "ConfigNotFound");
    is(&status, "Ready", "False", "ConfigNotFound");
    assert!(
        w.runtime.ids().is_empty(),
        "nothing is made without a config"
    );
    assert_eq!(
        requeue_after(&next),
        Duration::from_secs(300),
        "the config's watch brings the change"
    );

    // The config appears.
    let (_, config) = example("chat");
    w.fake.put(CONFIGS, config);
    w.pass().await.unwrap();
    assert_eq!(w.status()["state"], "Ready");
}

#[tokio::test]
async fn a_missing_secret_is_a_condition_from_what_the_runtime_reports() {
    // The operator cannot read Secrets (AD-024): the kubelet's word about the pod is how it learns,
    // and the runtime provider reports it as an issue.
    let runtime = Scripted::new();
    let w = World::with_runtime("chat", runtime.clone());
    runtime.script(Some(RuntimeStatus {
        phase: Phase::Failed,
        replicas: 0,
        issues: vec![Issue {
            role: Role::All,
            reason: IssueReason::MissingSecret {
                name: "chat-secrets".to_owned(),
            },
            message: "CreateContainerConfigError".to_owned(),
        }],
    }));
    w.settle().await;
    let status = w.status();
    assert_eq!(
        status["state"], "Degraded",
        "the desired state was applied; the workload is not well"
    );
    is(&status, "RuntimeReady", "False", "MissingSecret");
    is(&status, "Ready", "False", "MissingSecret");
    is(&status, "ConfigResolved", "True", "Resolved");
    let message = status["conditions"][2]["message"].as_str().unwrap();
    assert!(message.contains("chat-secrets"), "{message}");

    // The Secret appears, the pod starts: the next pass sees Ready.
    runtime.script(None);
    w.pass().await.unwrap();
    assert_eq!(w.status()["state"], "Ready");
    // And the Events said both.
    let reasons: Vec<_> = w
        .fake
        .events()
        .iter()
        .map(|e| e["reason"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(reasons, ["MissingSecret", "Reconciled"]);
}

#[tokio::test]
async fn each_issue_the_runtime_can_report_has_its_condition() {
    let cases = [
        (IssueReason::ConfigRejected, "ConfigRejected"),
        (IssueReason::DependencyUnavailable, "DependencyUnavailable"),
        (IssueReason::ImagePull, "ImagePull"),
        (IssueReason::CrashLoop, "CrashLoop"),
    ];
    for (issue, reason) in cases {
        let runtime = Scripted::new();
        let w = World::with_runtime("chat", runtime.clone());
        runtime.script(Some(RuntimeStatus {
            phase: Phase::Failed,
            replicas: 0,
            issues: vec![Issue {
                role: Role::All,
                reason: issue,
                message: "x".to_owned(),
            }],
        }));
        w.settle().await;
        is(&w.status(), "RuntimeReady", "False", reason);
        assert_eq!(w.status()["state"], "Degraded", "{reason}");
    }
}

#[tokio::test]
async fn a_rollout_in_progress_is_degraded_with_the_reason_provisioning() {
    let runtime = Scripted::new();
    let w = World::with_runtime("chat", runtime.clone());
    runtime.script(Some(RuntimeStatus {
        phase: Phase::Provisioning,
        replicas: 0,
        issues: vec![],
    }));
    let next = w.settle().await;
    assert_eq!(w.status()["state"], "Degraded");
    is(&w.status(), "RuntimeReady", "False", "Provisioning");
    assert_eq!(
        requeue_after(&next),
        Duration::from_secs(15),
        "a rollout is looked at soon"
    );
    let last = w.fake.events().pop().unwrap();
    assert_eq!(last["type"], "Normal", "a rollout is not a warning");
}

#[tokio::test]
async fn a_name_held_by_an_object_that_is_not_ours_is_a_blocked_condition() {
    let w = World::new("chat");
    w.runtime.set_foreign(&w.id(), true);
    let next = w.settle().await;
    let status = w.status();
    assert_eq!(status["state"], "Blocked");
    is(&status, "RuntimeReady", "False", "NameConflict");
    is(&status, "Ready", "False", "NameConflict");
    is(&status, "ConfigResolved", "True", "Resolved");
    assert!(
        w.runtime.spec(&w.id()).is_none(),
        "the adoption guard changed nothing"
    );
    assert_eq!(
        requeue_after(&next),
        Duration::from_secs(15),
        "the foreign object is not watched: look again"
    );
    let last = w.fake.events().pop().unwrap();
    assert_eq!(
        (last["type"].as_str(), last["reason"].as_str()),
        (Some("Warning"), Some("NameConflict"))
    );

    // Its owner removes it (a Helm release pruned): the runtime is made, with no help.
    w.runtime.set_foreign(&w.id(), false);
    w.pass().await.unwrap();
    assert_eq!(w.status()["state"], "Ready");
    assert!(w.runtime.spec(&w.id()).is_some());
}

#[tokio::test]
async fn suspend_scales_to_zero_and_resume_wakes() {
    let w = World::new("chat");
    w.settle().await;

    w.edit_service(|s| s["spec"]["suspend"] = json!(true));
    w.pass().await.unwrap();
    assert!(w.runtime.spec(&w.id()).unwrap().suspend);
    let status = w.status();
    assert_eq!(status["state"], "Suspended");
    is(&status, "RuntimeReady", "False", "Suspended");
    assert_eq!(status["observedGeneration"], 2);
    assert_eq!(status["runtime"]["phase"], "Suspended");
    let last = w.fake.events().pop().unwrap();
    assert_eq!(last["type"], "Normal", "Suspended is healthy");

    w.edit_service(|s| s["spec"]["suspend"] = json!(false));
    w.pass().await.unwrap();
    assert_eq!(w.status()["state"], "Ready");
}

#[tokio::test]
async fn a_provider_without_suspend_blocks_a_suspended_service() {
    let w = World::with(
        "chat",
        MemoryRuntime::new().without_suspend(),
        MemoryStore::new(),
    );
    w.edit_service(|s| s["spec"]["suspend"] = json!(true));
    w.settle().await;
    let status = w.status();
    assert_eq!(status["state"], "Blocked");
    is(&status, "ConfigResolved", "False", "ConfigInvalid");
    let message = status["conditions"][0]["message"].as_str().unwrap();
    assert!(message.contains("suspend"), "{message}");
}

// ------------------------------------------------ suspend stops a blocked agent

/// A config that the reconciler refuses: a folder with no instructions.
fn break_config(w: &World) {
    w.edit_config(|c| {
        c["spec"]["harness"]["adam"]["agent"]["folder"]["files"] =
            json!({"README.md": "no instructions"});
    });
}

fn set_suspend(w: &World, on: bool) {
    w.edit_service(|s| s["spec"]["suspend"] = json!(on));
}

/// What the provider reports for a runtime.
async fn phase_at(w: &World, id: &RuntimeId) -> aap_ports::Phase {
    w.runtime.status(id).await.unwrap().phase
}

/// The status says Blocked, for the same reason, and that nothing runs.
fn is_blocked_and_stopped(status: &Value, reason: &str) {
    assert_eq!(status["state"], "Blocked", "{status}");
    is(status, "Ready", "False", reason);
    is(status, "RuntimeReady", "False", "Suspended");
    assert_eq!(status["runtime"]["phase"], "Suspended");
    assert_eq!(status["runtime"]["replicas"], 0);
}

#[tokio::test]
async fn suspend_stops_a_blocked_agent_and_changes_nothing_else() {
    let w = World::new("chat");
    w.settle().await;
    let running = w.runtime.spec(&w.id()).unwrap();

    break_config(&w);
    set_suspend(&w, true);
    w.pass().await.unwrap();

    assert_eq!(phase_at(&w, &w.id()).await, aap_ports::Phase::Suspended);
    assert_eq!(
        w.runtime.spec(&w.id()).unwrap(),
        running,
        "nothing was applied"
    );
    assert_eq!(sorted(w.runtime.ids()), ["chat"], "nothing made or removed");
    let status = w.status();
    is_blocked_and_stopped(&status, "ConfigInvalid");
    is(&status, "ConfigResolved", "False", "ConfigInvalid");
}

#[tokio::test]
async fn suspend_stops_an_agent_whose_store_is_not_ready() {
    let store = MemoryStore::new();
    let w = World::with("chat", MemoryRuntime::new(), store.clone());
    w.edit_service(|s| {
        s["spec"]["store"] =
            json!({"postgres": {"cnpg": {"instances": 1, "storage": {"size": "5Gi"}}}});
    });
    w.settle().await;
    store.set_cluster_ready(false);
    set_suspend(&w, true);
    w.pass().await.unwrap();
    assert_eq!(phase_at(&w, &w.id()).await, aap_ports::Phase::Suspended);
    is_blocked_and_stopped(&w.status(), "ClusterNotReady");
}

#[tokio::test]
async fn suspend_stops_an_agent_whose_spec_the_provider_refuses() {
    let runtime = Scripted::new();
    let w = World::with_runtime("chat", runtime.clone());
    w.settle().await;
    runtime.refuse("a StatefulSet's volumeClaimTemplates cannot change");
    set_suspend(&w, true);
    w.pass().await.unwrap();
    assert_eq!(phase_at(&w, &w.id()).await, aap_ports::Phase::Suspended);
    is_blocked_and_stopped(&w.status(), "ConfigInvalid");
}

#[tokio::test]
async fn suspend_stops_what_is_ours_when_a_name_is_held_by_another_object() {
    let w = World::new("chat");
    w.settle().await;
    w.runtime.set_foreign(&w.id(), true);
    set_suspend(&w, true);
    w.pass().await.unwrap();
    assert_eq!(phase_at(&w, &w.id()).await, aap_ports::Phase::Suspended);
    let status = w.status();
    assert_eq!(status["state"], "Blocked");
    is(&status, "RuntimeReady", "False", "NameConflict");
    assert_eq!(status["runtime"]["phase"], "Suspended");
}

#[tokio::test]
async fn suspend_stops_every_revision_of_a_blocked_release_draining_ones_included() {
    let w = release_world();
    w.settle().await;
    w.edit_service(|s| {
        s["spec"]["release"]["channels"]["production"]["configRef"]["name"] = json!("chat-r51");
    });
    w.pass().await.unwrap();
    assert_eq!(phase_of(&w, "chat-r1"), "Draining");

    w.edit_service(|s| {
        s["spec"]["release"]["channels"]["staging"]["configRef"]["name"] = json!("not-there");
    });
    set_suspend(&w, true);
    w.pass().await.unwrap();

    for n in [1, 2] {
        assert_eq!(
            phase_at(&w, &revision_id(n)).await,
            aap_ports::Phase::Suspended,
            "chat-r{n}"
        );
    }
    assert_eq!(sorted(w.runtime.ids()), ["chat-r1", "chat-r2"]);
    let status = w.status();
    is_blocked_and_stopped(&status, "ConfigReferentMissing");
    for r in status["revisions"].as_array().unwrap() {
        assert_eq!(r["readyReplicas"].as_i64().unwrap_or(0), 0, "{r}");
    }
}

#[tokio::test]
async fn a_blocked_agent_that_is_not_suspended_is_left_running() {
    let runtime = Scripted::new();
    let w = World::with_runtime("chat", runtime.clone());
    w.settle().await;
    break_config(&w);
    w.pass().await.unwrap();
    assert_eq!(phase_at(&w, &w.id()).await, aap_ports::Phase::Ready);
    assert_eq!(runtime.suspends(), 0);
}

#[tokio::test]
async fn a_second_pass_over_a_stopped_blocked_agent_writes_nothing() {
    let runtime = Scripted::new();
    let w = World::with_runtime("chat", runtime.clone());
    w.settle().await;
    break_config(&w);
    set_suspend(&w, true);
    w.pass().await.unwrap();
    assert_eq!(runtime.suspends(), 1);

    w.fake.clear_calls();
    w.pass().await.unwrap();
    assert_eq!(runtime.suspends(), 1, "already at zero");
    assert!(w.fake.writes().is_empty(), "{:?}", w.fake.writes());
}

#[tokio::test]
async fn turning_suspend_off_does_not_resume_a_blocked_agent() {
    let w = World::new("chat");
    w.settle().await;
    break_config(&w);
    set_suspend(&w, true);
    w.pass().await.unwrap();

    set_suspend(&w, false);
    w.pass().await.unwrap();
    assert_eq!(phase_at(&w, &w.id()).await, aap_ports::Phase::Suspended);
    let status = w.status();
    assert_eq!(status["state"], "Blocked");
    is(&status, "RuntimeReady", "False", "Suspended");
    let message = status["conditions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["type"] == "RuntimeReady")
        .and_then(|c| c["message"].as_str())
        .unwrap();
    assert!(!message.contains("spec.suspend"), "{message}");
}

#[tokio::test]
async fn a_provider_that_cannot_suspend_is_reported_and_the_status_is_still_written() {
    let w = World::with(
        "chat",
        MemoryRuntime::new().without_suspend(),
        MemoryStore::new(),
    );
    w.settle().await;
    break_config(&w);
    set_suspend(&w, true);
    let error = w.pass().await.unwrap_err();
    assert!(error.to_string().contains("suspend"), "{error}");
    let status = w.status();
    assert_eq!(status["state"], "Blocked");
    assert_eq!(status["runtime"]["phase"], "Ready", "it still runs");
}

#[tokio::test]
async fn a_spec_the_provider_refuses_is_a_blocked_condition_with_its_words() {
    let runtime = Scripted::new();
    let w = World::with_runtime("chat", runtime.clone());
    runtime.refuse("a StatefulSet's volumeClaimTemplates cannot change");
    w.settle().await;
    let status = w.status();
    assert_eq!(status["state"], "Blocked");
    is(&status, "ConfigResolved", "False", "ConfigInvalid");
    let message = status["conditions"][0]["message"].as_str().unwrap();
    assert!(message.contains("volumeClaimTemplates"), "{message}");
}

#[tokio::test]
async fn a_cluster_store_without_cloudnativepg_is_a_condition() {
    for store in [MemoryStore::new().without_cnpg(), {
        let s = MemoryStore::new();
        s.set_cnpg_installed(false);
        s
    }] {
        let w = World::with("chat", MemoryRuntime::new(), store);
        w.edit_service(|s| {
            s["spec"]["store"] =
                json!({"postgres": {"cnpg": {"instances": 1, "storage": {"size": "5Gi"}}}});
        });
        let next = w.settle().await;
        let status = w.status();
        assert_eq!(status["state"], "Blocked");
        is(&status, "StoreReady", "False", "CNPGNotInstalled");
        is(&status, "Ready", "False", "CNPGNotInstalled");
        assert!(w.runtime.ids().is_empty(), "no workload without its ledger");
        assert_eq!(
            requeue_after(&next),
            Duration::from_secs(60),
            "someone has to install it"
        );
    }
}

#[tokio::test]
async fn a_cluster_that_is_not_ready_holds_the_runtime_back() {
    let store = MemoryStore::new();
    store.set_cluster_ready(false);
    let w = World::with("chat", MemoryRuntime::new(), store.clone());
    w.edit_service(|s| {
        s["spec"]["store"] =
            json!({"postgres": {"cnpg": {"instances": 1, "storage": {"size": "5Gi"}}}});
    });
    let next = w.settle().await;
    is(&w.status(), "StoreReady", "False", "ClusterNotReady");
    assert_eq!(w.status()["state"], "Blocked");
    assert!(w.runtime.ids().is_empty());
    assert_eq!(requeue_after(&next), Duration::from_secs(15));

    store.set_cluster_ready(true);
    w.pass().await.unwrap();
    is(&w.status(), "StoreReady", "True", "ClusterReady");
    assert_eq!(w.status()["state"], "Ready");
}

// ------------------------------------------------------------------ deleting

#[tokio::test]
async fn deleting_under_retain_removes_the_compute_and_keeps_the_volumes() {
    let w = World::new("coder");
    w.settle().await;
    assert!(w.runtime.spec(&w.id()).is_some());

    w.fake.delete(SERVICES, NS, "coder");
    assert!(
        w.fake.get(SERVICES, NS, "coder").is_some(),
        "the finalizer holds the object"
    );
    w.pass().await.unwrap();

    assert!(w.runtime.ids().is_empty(), "the compute is gone");
    assert!(
        w.fake.get(SERVICES, NS, "coder").is_none(),
        "the finalizer was removed and the object went"
    );
    let last = w.fake.events().pop().unwrap();
    assert_eq!(last["reason"], "Deleted");
    let note = last["note"].as_str().unwrap();
    assert!(note.contains("kept the volumes work"), "{note}");
    assert_eq!(w.metrics.get(metric::SERVICES_DELETED, &[]), 1);
}

#[tokio::test]
async fn deleting_under_delete_takes_the_data_too() {
    let w = World::new("coder");
    w.edit_service(|s| s["spec"]["deletionPolicy"] = json!("Delete"));
    w.settle().await;
    assert_eq!(
        w.runtime.spec(&w.id()).unwrap().deletion,
        aap_ports::DeletionPolicy::Delete,
        "the policy reached the provider in its neutral type"
    );
    w.fake.delete(SERVICES, NS, "coder");
    w.pass().await.unwrap();
    assert!(w.fake.get(SERVICES, NS, "coder").is_none());
    let note = w.fake.events().pop().unwrap()["note"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(!note.contains("kept"), "{note}");
}

#[tokio::test]
async fn a_policy_changed_just_before_the_delete_is_the_one_honoured() {
    // Delete -> Retain and a delete in one breath: no pass between them. The data must stay.
    let w = World::new("coder");
    w.edit_service(|s| s["spec"]["deletionPolicy"] = json!("Delete"));
    w.settle().await;
    w.edit_service(|s| s["spec"]["deletionPolicy"] = json!("Retain"));
    w.fake.delete(SERVICES, NS, "coder");
    w.pass().await.unwrap();
    assert!(w.fake.get(SERVICES, NS, "coder").is_none());
    let note = w.fake.events().pop().unwrap()["note"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(note.contains("kept the volumes work"), "{note}");
}

/// The policy the service has NOW is on the object itself and needs no resolving. A person who saves `Retain` over `Delete` and deletes
/// at once has had no pass in between, and whatever kept the next `ensure` from carrying the change (the config is gone, it does not
/// resolve, the provider refuses the spec) must not make the provider drop what the person said to keep: data goes only if the
/// remembered policy and the present one both say `Delete`.
fn assert_kept(w: &World, why: &str) {
    assert!(
        w.fake.get(SERVICES, NS, "coder").is_none(),
        "{why}: released"
    );
    let note = w.fake.events().pop().unwrap()["note"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        note.contains("kept the volumes work"),
        "{why}: the volumes: {note}"
    );
    assert!(
        note.contains("kept the database (deletionPolicy: Retain)"),
        "{why}: the database: {note}"
    );
}

fn delete_then_retain_world() -> World {
    let w = World::new("coder");
    w.edit_service(|s| {
        s["spec"]["deletionPolicy"] = json!("Delete");
        s["spec"]["store"] =
            json!({"postgres": {"cnpg": {"instances": 1, "storage": {"size": "5Gi"}}}});
    });
    w
}

#[tokio::test]
async fn a_present_retain_wins_when_the_config_is_gone_when_the_finalizer_runs() {
    // What a dashboard that deletes the service and its config at once does.
    let w = delete_then_retain_world();
    w.settle().await;
    w.edit_service(|s| s["spec"]["deletionPolicy"] = json!("Retain"));
    w.fake.delete(SERVICES, NS, "coder");
    w.fake.delete(CONFIGS, NS, "coder");
    w.pass().await.unwrap();
    assert_kept(&w, "the config is gone");
}

#[tokio::test]
async fn a_present_retain_wins_when_the_config_does_not_resolve() {
    let w = delete_then_retain_world();
    w.settle().await;
    w.edit_service(|s| s["spec"]["deletionPolicy"] = json!("Retain"));
    // A mistake that someone sets together with the Retain, sees fail, and deletes the agent.
    w.edit_config(|c| {
        // A folder with no instructions: the CRD's schema accepts it, the reconciler's validation does not.
        c["spec"]["harness"]["adam"]["agent"]["folder"]["files"] =
            json!({"README.md": "no instructions"});
    });
    w.fake.delete(SERVICES, NS, "coder");
    w.pass().await.unwrap();
    assert_kept(&w, "the config does not resolve");
}

#[tokio::test]
async fn a_present_retain_wins_when_the_provider_refuses_the_spec() {
    let scripted = Scripted::wrapping(MemoryRuntime::new());
    let store = MemoryStore::new();
    let w = World::build("coder", scripted.clone(), store);
    w.edit_service(|s| {
        s["spec"]["deletionPolicy"] = json!("Delete");
        s["spec"]["store"] =
            json!({"postgres": {"cnpg": {"instances": 1, "storage": {"size": "5Gi"}}}});
    });
    w.settle().await;
    w.edit_service(|s| s["spec"]["deletionPolicy"] = json!("Retain"));
    scripted.refuse("the provider says no");
    w.fake.delete(SERVICES, NS, "coder");
    w.pass().await.unwrap();
    assert_kept(&w, "the provider refuses the spec");
}

#[tokio::test]
async fn kept_data_of_a_present_delete_says_that_it_was_kept_before_and_not_taken_over() {
    let w = World::new("coder");
    w.settle().await; // remembered: Retain
    w.edit_service(|s| s["spec"]["deletionPolicy"] = json!("Delete"));
    w.fake.delete(SERVICES, NS, "coder");
    w.fake.delete(CONFIGS, NS, "coder"); // no ensure carries the change
    w.pass().await.unwrap();
    let note = w.fake.events().pop().unwrap()["note"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(note.contains("kept the volumes work"), "{note}");
    assert!(
        note.contains(
            "the spec says Delete, but this data was kept before and no check of this agent has taken it over"
        ),
        "{note}"
    );
}

#[tokio::test]
async fn deleting_a_service_that_never_got_a_runtime_still_completes() {
    let w = World::new("chat");
    w.fake.delete(CONFIGS, NS, "chat");
    w.settle().await; // blocked: ConfigNotFound
    w.fake.delete(SERVICES, NS, "chat");
    w.pass().await.unwrap();
    assert!(w.fake.get(SERVICES, NS, "chat").is_none());
}

#[tokio::test]
async fn a_failed_delete_keeps_the_finalizer() {
    let w = World::new("chat");
    w.settle().await;
    w.fake.delete(SERVICES, NS, "chat");
    w.runtime.set_unavailable(true);
    let err = w.pass().await.unwrap_err();
    assert_eq!(err.class(), ErrorClass::Transient);
    assert!(
        w.fake.get(SERVICES, NS, "chat").is_some(),
        "the object stays until the compute is gone"
    );
    w.runtime.set_unavailable(false);
    w.pass().await.unwrap();
    assert!(w.fake.get(SERVICES, NS, "chat").is_none());
}

// ------------------------------------------------------------------- failure

#[tokio::test]
async fn an_unreachable_provider_is_a_failed_pass_that_backs_off_by_class() {
    let w = World::new("chat");
    w.settle().await;
    let before = w.status();
    w.runtime.set_unavailable(true);

    let err = w.pass().await.unwrap_err();
    assert_eq!(err.class(), ErrorClass::Transient);
    assert_eq!(
        w.status(),
        before,
        "a failed pass does not rewrite what it did not learn"
    );

    let svc: Arc<AgentService> = Arc::new(serde_json::from_value(w.service()).unwrap());
    let waits: Vec<_> = (0..3)
        .map(|_| requeue_after(&service_error_policy(svc.clone(), &err, w.ctx.clone())))
        .collect();
    assert_eq!(
        waits,
        [5, 10, 20].map(Duration::from_secs),
        "doubling from 5 s"
    );
    assert_eq!(
        w.metrics.get(
            metric::ERRORS,
            &[("controller", "agentservice"), ("class", "transient")]
        ),
        3
    );

    // A pass that succeeds starts the count again.
    w.runtime.set_unavailable(false);
    w.pass().await.unwrap();
    w.runtime.set_unavailable(true);
    let err = w.pass().await.unwrap_err();
    assert_eq!(
        requeue_after(&service_error_policy(svc, &err, w.ctx.clone())),
        Duration::from_secs(5)
    );
}

#[tokio::test]
async fn an_api_server_that_fails_is_a_failed_pass_with_a_class() {
    let w = World::new("chat");
    w.fake.fail_with(Some(503));
    assert_eq!(w.pass().await.unwrap_err().class(), ErrorClass::Transient);
    w.fake.fail_with(Some(403));
    assert_eq!(
        w.pass().await.unwrap_err().class(),
        ErrorClass::Internal,
        "RBAC is a person's to fix"
    );
    w.fake.fail_with(None);
    w.settle().await;
    assert_eq!(w.status()["state"], "Ready");
}

// ------------------------------------------------------------------- configs

/// What the Platform API reads to tell `blocked` from `saving`: a blocked pass keeps `status.config` at the generation
/// that was resolved, and the config's own controller says it has seen the newest one, valid or not.
#[tokio::test]
async fn a_blocked_service_and_the_config_controller_leave_what_the_row_state_reads() {
    let store = MemoryStore::new();
    let w = World::with("chat", MemoryRuntime::new(), store.clone());
    w.edit_service(|s| {
        s["spec"]["store"] =
            json!({"postgres": {"cnpg": {"instances": 1, "storage": {"size": "5Gi"}}}});
    });
    w.settle().await;
    let ctx = Arc::new(
        aap_controller::ConfigContext::new(w.fake.client(), Arc::new(Metrics::new()))
            .with_clock(clock()),
    );
    let config = || w.fake.get(CONFIGS, NS, "chat").unwrap();
    let judge = || async {
        let c: AgentConfig = serde_json::from_value(config()).unwrap();
        reconcile_config(Arc::new(c), ctx.clone()).await.unwrap();
    };
    let holds = |resolved: i64| {
        let status = w.status();
        assert_eq!(status["state"], "Blocked", "{status}");
        assert_eq!(
            status["observedGeneration"],
            w.service()["metadata"]["generation"]
        );
        assert_eq!(status["config"]["observedGeneration"], resolved);
        assert_eq!(
            config()["status"]["observedGeneration"],
            config()["metadata"]["generation"]
        );
    };
    let files = |files: Value| {
        w.edit_config(|c| c["spec"]["harness"]["adam"]["agent"]["folder"]["files"] = files);
    };

    // A good edit while the store is not ready.
    store.set_cluster_ready(false);
    files(json!({"instructions.md": "---\nname: chat\n---\nNew."}));
    judge().await;
    w.pass().await.unwrap();
    holds(1);

    // An edit the operator refuses.
    files(json!({"README.md": "no instructions"}));
    judge().await;
    w.pass().await.unwrap();
    holds(1);
    is(&config()["status"], "Valid", "False", "ConfigInvalid");
}

#[tokio::test]
async fn an_agentconfig_gets_its_valid_condition() {
    let (_, config) = example("chat");
    let fake = Fake::new();
    fake.put(CONFIGS, config);
    let ctx = Arc::new(
        aap_controller::ConfigContext::new(fake.client(), Arc::new(Metrics::new()))
            .with_clock(clock()),
    );
    let pass = || async {
        let c: AgentConfig =
            serde_json::from_value(fake.get(CONFIGS, NS, "chat").unwrap()).unwrap();
        reconcile_config(Arc::new(c), ctx.clone()).await.unwrap()
    };

    pass().await;
    let status = fake.get(CONFIGS, NS, "chat").unwrap()["status"].clone();
    assert_eq!(status["observedGeneration"], 1);
    is(&status, "Valid", "True", "Valid");

    // Nothing changed: nothing is written.
    fake.clear_calls();
    pass().await;
    assert!(fake.writes().is_empty());

    // An invalid config says why, with the field.
    let mut c = fake.get(CONFIGS, NS, "chat").unwrap();
    c["spec"]["harness"]["adam"]["agent"]["folder"]["files"] = json!({"README.md": "x"});
    fake.put(CONFIGS, c);
    pass().await;
    let status = fake.get(CONFIGS, NS, "chat").unwrap()["status"].clone();
    assert_eq!(status["observedGeneration"], 2);
    is(&status, "Valid", "False", "ConfigInvalid");
    assert!(
        status["conditions"][0]["message"]
            .as_str()
            .unwrap()
            .contains("instructions.md")
    );
}

// ------------------------------------------------------------- run pods (D15a)

/// The deployment's settings for run pods, as the operator chart's defaults say them.
fn run_pod_settings() -> aap_domain::RunPodSettings {
    serde_json::from_value(json!({
        "priorityClass": "coder-run",
        "role": "coder-run-pods",
        "classes": {"standard": {"requests": {"cpu": "250m", "memory": "512Mi"}, "limits": {"memory": "2Gi"}}},
        "image": {"repository": "ghcr.io/vymalo/another-agentic-images/workspace", "tag": "1.98.1-e6a528f"},
        "container": "run",
        "cargoBuildJobs": 2,
        "quota": {"limitsMemory": "8Gi", "pods": 4},
        "idleSecs": 900,
        "readyTimeoutSecs": 600,
        "waitSecs": 600,
        "networkPolicy": {"blockedCIDRs": ["10.0.0.0/8"], "dnsNamespace": "kube-system",
                          "dnsPodLabels": {"k8s-app": "kube-dns"}},
        "egressProxy": {"replicas": 2, "ports": [443], "allow": ["registry.npmjs.org"],
                        "resources": {"requests": {"cpu": "25m", "memory": "32Mi"}, "limits": {"memory": "256Mi"}}},
        "gitSandbox": {"resources": {"requests": {"cpu": "100m", "memory": "128Mi"}, "limits": {"memory": "1Gi"}},
                       "tmpSize": "64Mi", "maxCommands": 64},
    }))
    .unwrap()
}

#[tokio::test]
async fn run_pods_the_operator_does_not_have_block_the_service_and_say_so() {
    let w = World::with_options("coder", Options::default());
    w.edit_config(|c| {
        c["spec"]["harness"]["adam"]["coder"]["runPods"] = json!({"sizeClass": "standard"});
    });
    w.settle().await;
    let status = w.status();
    assert_eq!(status["state"], "Blocked");
    is(&status, "ConfigResolved", "False", "ConfigInvalid");
    assert!(
        w.message().contains("this operator has no run pods"),
        "{}",
        w.message()
    );
    assert!(
        w.runtime.ids().is_empty(),
        "nothing is made out of half an agent"
    );
}

#[tokio::test]
async fn run_pods_the_operator_has_reach_the_runtime_and_leave_with_the_field() {
    let w = World::with_options(
        "coder",
        Options {
            run_pods: Some(run_pod_settings()),
            ..Options::default()
        },
    );
    // Not asked for: nothing of it, though the operator could.
    w.settle().await;
    assert_eq!(w.status()["state"], "Ready");
    assert!(w.runtime.spec(&w.id()).unwrap().run_pods.is_none());
    let without = w.digest();

    w.edit_config(|c| {
        c["spec"]["harness"]["adam"]["coder"]["runPods"] = json!({"sizeClass": "standard"});
    });
    w.pass().await.unwrap();
    assert_eq!(w.status()["state"], "Ready");
    let spec = w.runtime.spec(&w.id()).unwrap();
    let rp = spec.run_pods.as_ref().expect("run pods");
    assert_eq!(rp.service_account, "coder");
    assert_eq!(spec.workloads[0].service_account.as_deref(), Some("coder"));
    assert_ne!(
        w.digest(),
        without,
        "the coder is rolled: it reads the template at startup"
    );

    // A size class the operator lacks is refused, and what runs is left as it is.
    w.edit_config(|c| {
        c["spec"]["harness"]["adam"]["coder"]["runPods"] = json!({"sizeClass": "huge"});
    });
    w.pass().await.unwrap();
    assert_eq!(w.status()["state"], "Blocked");
    assert!(
        w.message()
            .contains("\"huge\" is not a size class of this operator"),
        "{}",
        w.message()
    );
    assert!(w.runtime.spec(&w.id()).unwrap().run_pods.is_some());

    // The field goes: so do the run pods, and the digest is what it was.
    w.edit_config(|c| {
        c["spec"]["harness"]["adam"]["coder"]
            .as_object_mut()
            .unwrap()
            .remove("runPods");
    });
    w.pass().await.unwrap();
    assert_eq!(w.status()["state"], "Ready");
    assert!(w.runtime.spec(&w.id()).unwrap().run_pods.is_none());
    assert_eq!(w.digest(), without);
}

// ------------------------------------------- the status of the shared kinds (K2)

use aap_api::{ModelEndpoint, ToolProvider};
use aap_controller::{SharedContext, reconcile_endpoint, reconcile_provider};
use kube::runtime::{reflector, watcher};

/// A cluster of the §60a example with its two shared objects applied, and `others` more services that run the same config.
fn shared_world(others: &[String]) -> World {
    let w = dashboard_world();
    w.put_shared();
    for name in others {
        let mut s = w.service();
        s["metadata"]["name"] = json!(name);
        s["metadata"].as_object_mut().unwrap().remove("uid");
        w.fake.put(SERVICES, s);
    }
    w
}

/// The caches the shared reconcilers read, as the fake has the objects now: every service in `services`, and the config
/// unless `without_config`.
fn shared_ctx(w: &World, services: &[&str], without_config: bool) -> Arc<SharedContext> {
    shared_ctx_probing(
        w,
        services,
        without_config,
        aap_controller::Probe::default(),
    )
}

/// The same context with the MCP probe as the caller sets it (K3b).
fn shared_ctx_probing(
    w: &World,
    services: &[&str],
    without_config: bool,
    probe: aap_controller::Probe,
) -> Arc<SharedContext> {
    shared_ctx_full(w, services, without_config, probe, Duration::from_secs(60))
}

/// The same context with the probe and the pass budget as the caller sets them.
fn shared_ctx_full(
    w: &World,
    services: &[&str],
    without_config: bool,
    probe: aap_controller::Probe,
    pass_timeout: Duration,
) -> Arc<SharedContext> {
    let (configs, mut cw) = reflector::store::<AgentConfig>();
    cw.apply_watcher_event(&watcher::Event::Init);
    if let Some(c) = w.fake.get(CONFIGS, NS, &w.name).filter(|_| !without_config) {
        cw.apply_watcher_event(&watcher::Event::InitApply(
            serde_json::from_value(c).unwrap(),
        ));
    }
    cw.apply_watcher_event(&watcher::Event::InitDone);
    let (svcs, mut sw) = reflector::store::<AgentService>();
    sw.apply_watcher_event(&watcher::Event::Init);
    for name in services {
        if let Some(s) = w.fake.get(SERVICES, NS, name) {
            sw.apply_watcher_event(&watcher::Event::InitApply(
                serde_json::from_value(s).unwrap(),
            ));
        }
    }
    sw.apply_watcher_event(&watcher::Event::InitDone);
    Arc::new(
        SharedContext::new(w.fake.client(), w.metrics.clone(), configs, svcs)
            .with_clock(clock())
            .with_probe(probe)
            .with_pass_timeout(pass_timeout),
    )
}

async fn endpoint_pass(w: &World, ctx: &Arc<SharedContext>) {
    let o: ModelEndpoint =
        serde_json::from_value(w.fake.get(ENDPOINTS, NS, "gateway").unwrap()).unwrap();
    reconcile_endpoint(Arc::new(o), ctx.clone()).await.unwrap();
}

async fn provider_pass(w: &World, ctx: &Arc<SharedContext>) {
    let o: ToolProvider =
        serde_json::from_value(w.fake.get(PROVIDERS, NS, "websearch").unwrap()).unwrap();
    reconcile_provider(Arc::new(o), ctx.clone()).await.unwrap();
}

fn provider_status(w: &World) -> Value {
    w.fake.get(PROVIDERS, NS, "websearch").unwrap()["status"].clone()
}

fn endpoint_status(w: &World) -> Value {
    w.fake.get(ENDPOINTS, NS, "gateway").unwrap()["status"].clone()
}

/// The message of the condition `type_` of a status.
fn message_of(status: &Value, type_: &str) -> String {
    status["conditions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["type"] == type_)
        .unwrap()["message"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn provider_status_lists_users_sorted() {
    let w = shared_world(&["zeta".to_owned(), "alpha".to_owned()]);
    let ctx = shared_ctx(&w, &["zeta", "coder-me", "alpha"], false);
    provider_pass(&w, &ctx).await;
    let status = provider_status(&w);
    assert_eq!(status["usedBy"], json!(["alpha", "coder-me", "zeta"]));
    assert!(status.get("usedByMore").is_none(), "{status}");
    is(&status, "Accepted", "True", "Valid");
    is(&status, "InUse", "True", "Referenced");
    // The endpoint is named by the same config, so by the same three.
    endpoint_pass(&w, &ctx).await;
    assert_eq!(
        endpoint_status(&w)["usedBy"],
        json!(["alpha", "coder-me", "zeta"])
    );
}

#[tokio::test]
async fn invalid_tool_name_is_accepted_false_naming_field() {
    let w = shared_world(&[]);
    w.edit_shared(PROVIDERS, "websearch", |p| {
        p["spec"]["mcp"]["tools"] = json!(["fine_tool", "bad tool"]);
    });
    let ctx = shared_ctx(&w, &["coder-me"], false);
    provider_pass(&w, &ctx).await;
    let status = provider_status(&w);
    is(&status, "Accepted", "False", "Invalid");
    let message = message_of(&status, "Accepted");
    assert!(
        message.contains("ToolProvider websearch spec.mcp.tools[1]")
            && !message.contains("tools[0]"),
        "{message}"
    );
}

#[tokio::test]
async fn a_url_with_credentials_is_invalid_and_leaves_them_out_of_the_status() {
    let w = shared_world(&[]);
    w.edit_shared(PROVIDERS, "websearch", |p| {
        p["spec"]["mcp"]["url"] = json!("https://user:hunter2@search.example/mcp");
    });
    let ctx = shared_ctx(&w, &["coder-me"], false);
    provider_pass(&w, &ctx).await;
    let status = provider_status(&w);
    is(&status, "Accepted", "False", "Invalid");
    let text = status.to_string();
    assert!(
        text.contains("ToolProvider websearch spec.mcp.url") && !text.contains("hunter2"),
        "{text}"
    );
}

#[tokio::test]
async fn unreferenced_endpoint_in_use_false() {
    let w = shared_world(&[]);
    // No config and no service in the caches: nothing names the endpoint.
    let ctx = shared_ctx(&w, &[], true);
    endpoint_pass(&w, &ctx).await;
    let status = endpoint_status(&w);
    assert_eq!(status["usedBy"], json!([]));
    is(&status, "Accepted", "True", "Valid");
    is(&status, "InUse", "False", "Unreferenced");
    is(&status, "AgentsReady", "Unknown", "NoAgents");
}

#[tokio::test]
async fn status_not_patched_when_unchanged() {
    let w = shared_world(&[]);
    let ctx = shared_ctx(&w, &["coder-me"], false);
    provider_pass(&w, &ctx).await;
    endpoint_pass(&w, &ctx).await;
    assert_eq!(w.fake.writes().len(), 2, "one status each");
    w.fake.clear_calls();
    provider_pass(&w, &ctx).await;
    endpoint_pass(&w, &ctx).await;
    assert!(
        w.fake.writes().is_empty(),
        "an unchanged status is not written again: {:?}",
        w.fake.writes()
    );
    // And a change is.
    w.edit_shared(PROVIDERS, "websearch", |p| {
        p["spec"]["mcp"]["tools"] = json!(["bad tool"]);
    });
    provider_pass(&w, &ctx).await;
    assert_eq!(w.fake.writes().len(), 1);
}

#[tokio::test]
async fn deleted_config_leaves_used_by() {
    let w = shared_world(&[]);
    let ctx = shared_ctx(&w, &["coder-me"], false);
    provider_pass(&w, &ctx).await;
    assert_eq!(provider_status(&w)["usedBy"], json!(["coder-me"]));
    // The config is gone: the service is left, naming a config that is not there, and uses nothing.
    w.fake.delete(CONFIGS, NS, &w.name);
    let ctx = shared_ctx(&w, &["coder-me"], false);
    provider_pass(&w, &ctx).await;
    let status = provider_status(&w);
    assert_eq!(status["usedBy"], json!([]), "{status}");
    is(&status, "InUse", "False", "Unreferenced");
}

#[tokio::test]
async fn agents_ready_follows_the_services() {
    let w = shared_world(&["second".to_owned()]);
    w.settle().await; // coder-me is Ready
    let ctx = shared_ctx(&w, &["coder-me", "second"], false);
    provider_pass(&w, &ctx).await;
    // `second` has no status yet: not ready, and named.
    let status = provider_status(&w);
    is(&status, "AgentsReady", "False", "SomeNotReady");
    let message = message_of(&status, "AgentsReady");
    assert!(
        message.contains("second") && !message.contains("coder-me"),
        "{message}"
    );

    // `second` becomes Ready (two passes: the first adds the finalizer).
    for _ in 0..2 {
        let svc: AgentService =
            serde_json::from_value(w.fake.get(SERVICES, NS, "second").unwrap()).unwrap();
        reconcile_service(Arc::new(svc), w.ctx.clone())
            .await
            .unwrap();
    }
    assert_eq!(
        w.fake.get(SERVICES, NS, "second").unwrap()["status"]["state"],
        "Ready"
    );
    let ctx = shared_ctx(&w, &["coder-me", "second"], false);
    provider_pass(&w, &ctx).await;
    is(&provider_status(&w), "AgentsReady", "True", "AllReady");

    // A suspended agent is healthy; a blocked one is not.
    w.edit_service(|s| s["spec"]["suspend"] = json!(true));
    w.pass().await.unwrap();
    assert_eq!(w.status()["state"], "Suspended");
    let ctx = shared_ctx(&w, &["coder-me", "second"], false);
    provider_pass(&w, &ctx).await;
    is(&provider_status(&w), "AgentsReady", "True", "AllReady");
    w.fake.delete(ENDPOINTS, NS, "gateway");
    w.edit_service(|s| s["spec"]["suspend"] = json!(false));
    w.pass().await.unwrap();
    assert_eq!(w.status()["state"], "Blocked");
    let ctx = shared_ctx(&w, &["coder-me", "second"], false);
    provider_pass(&w, &ctx).await;
    is(&provider_status(&w), "AgentsReady", "False", "SomeNotReady");
}

#[tokio::test]
async fn more_than_64_users_are_counted_not_listed() {
    let names: Vec<String> = (0..70).map(|i| format!("svc-{i:02}")).collect();
    let w = shared_world(&names);
    let mut all: Vec<&str> = names.iter().map(String::as_str).collect();
    all.push("coder-me");
    let ctx = shared_ctx(&w, &all, false);
    endpoint_pass(&w, &ctx).await;
    let status = endpoint_status(&w);
    let listed = status["usedBy"].as_array().unwrap();
    assert_eq!(listed.len(), 64, "{status}");
    assert_eq!(status["usedByMore"], 7);
    // Sorted: the first 64 of the 71 names in byte order.
    let mut expect: Vec<String> = all.iter().map(|s| (*s).to_owned()).collect();
    expect.sort();
    expect.truncate(64);
    assert_eq!(status["usedBy"], json!(expect));
    let in_use = message_of(&status, "InUse");
    assert!(
        in_use.contains("71 agents") && in_use.contains("7 are not listed"),
        "{in_use}"
    );
}

/// A clock that is one second later each time it is read, so that a time written on a pass that changed nothing would
/// show.
fn advancing_clock() -> aap_controller::Clock {
    let seconds = std::sync::atomic::AtomicU32::new(1);
    Arc::new(move || {
        let n = seconds.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Time(format!("2026-11-14T10:00:{n:02}Z").parse().unwrap())
    })
}

/// `shared_ctx` over a clock of the caller's.
fn shared_ctx_with(
    w: &World,
    services: &[&str],
    clock: aap_controller::Clock,
) -> Arc<SharedContext> {
    let (configs, mut cw) = reflector::store::<AgentConfig>();
    cw.apply_watcher_event(&watcher::Event::Init);
    cw.apply_watcher_event(&watcher::Event::InitApply(
        serde_json::from_value(w.fake.get(CONFIGS, NS, &w.name).unwrap()).unwrap(),
    ));
    cw.apply_watcher_event(&watcher::Event::InitDone);
    let (svcs, mut sw) = reflector::store::<AgentService>();
    sw.apply_watcher_event(&watcher::Event::Init);
    for name in services {
        sw.apply_watcher_event(&watcher::Event::InitApply(
            serde_json::from_value(w.fake.get(SERVICES, NS, name).unwrap()).unwrap(),
        ));
    }
    sw.apply_watcher_event(&watcher::Event::InitDone);
    Arc::new(
        SharedContext::new(w.fake.client(), w.metrics.clone(), configs, svcs).with_clock(clock),
    )
}

/// The `lastTransitionTime` of the condition `type_` of a status.
fn since(status: &Value, type_: &str) -> String {
    status["conditions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["type"] == type_)
        .unwrap()["lastTransitionTime"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn transition_time_kept_when_truth_unchanged() {
    let w = shared_world(&["second".to_owned()]);
    w.settle().await; // coder-me is Ready; `second` has no status yet
    let clock = advancing_clock();

    // T1: the first status. Every condition is stamped with the time the pass read.
    let ctx = shared_ctx_with(&w, &["coder-me", "second"], clock.clone());
    provider_pass(&w, &ctx).await;
    let first = provider_status(&w);
    let t1 = since(&first, "Accepted");
    is(&first, "AgentsReady", "False", "SomeNotReady");
    assert_eq!(since(&first, "InUse"), t1);
    assert_eq!(since(&first, "AgentsReady"), t1);

    // T2: nothing changed. The pass writes nothing and no time moves, though the clock did.
    w.fake.clear_calls();
    let ctx = shared_ctx_with(&w, &["coder-me", "second"], clock.clone());
    provider_pass(&w, &ctx).await;
    assert!(w.fake.writes().is_empty(), "{:?}", w.fake.writes());
    assert_eq!(provider_status(&w), first);

    // T3: `second` becomes Ready. Only `AgentsReady` changed its truth, so only its time moves.
    for _ in 0..2 {
        let svc: AgentService =
            serde_json::from_value(w.fake.get(SERVICES, NS, "second").unwrap()).unwrap();
        reconcile_service(Arc::new(svc), w.ctx.clone())
            .await
            .unwrap();
    }
    let ctx = shared_ctx_with(&w, &["coder-me", "second"], clock.clone());
    provider_pass(&w, &ctx).await;
    let third = provider_status(&w);
    is(&third, "AgentsReady", "True", "AllReady");
    assert_eq!(since(&third, "Accepted"), t1, "valid all along");
    assert_eq!(since(&third, "InUse"), t1, "in use all along");
    assert_ne!(since(&third, "AgentsReady"), t1, "its truth changed");
}

#[tokio::test]
async fn observed_generation_follows_the_spec() {
    let w = shared_world(&[]);
    let ctx = shared_ctx(&w, &["coder-me"], false);
    let generation = |plural: &str, name: &str| {
        w.fake.get(plural, NS, name).unwrap()["metadata"]["generation"]
            .as_i64()
            .unwrap()
    };
    let observed = |status: &Value| {
        let mut all = vec![status["observedGeneration"].as_i64().unwrap()];
        for c in status["conditions"].as_array().unwrap() {
            all.push(c["observedGeneration"].as_i64().unwrap());
        }
        all
    };
    provider_pass(&w, &ctx).await;
    let g1 = generation(PROVIDERS, "websearch");
    assert_eq!(observed(&provider_status(&w)), vec![g1; 4]);

    // A change of the spec is a new generation, and the status says it judged that one, in every condition.
    w.edit_shared(PROVIDERS, "websearch", |p| {
        p["spec"]["mcp"]["optional"] = json!(false);
    });
    let g2 = generation(PROVIDERS, "websearch");
    assert!(g2 > g1);
    let ctx = shared_ctx(&w, &["coder-me"], false);
    provider_pass(&w, &ctx).await;
    assert_eq!(observed(&provider_status(&w)), vec![g2; 4]);
}

/// Deleting a service is not instant (the operator releases its compute first), and until it is gone it still runs the
/// config and holds the reference: it counts, as it does in the Platform API's own `usedBy`.
#[tokio::test]
async fn a_service_being_deleted_still_counts_as_a_user() {
    let w = shared_world(&[]);
    w.settle().await;
    w.fake.delete(SERVICES, NS, "coder-me");
    assert!(
        w.fake.get(SERVICES, NS, "coder-me").unwrap()["metadata"]["deletionTimestamp"].is_string(),
        "the service stays, with its finalizer"
    );
    let ctx = shared_ctx(&w, &["coder-me"], false);
    provider_pass(&w, &ctx).await;
    assert_eq!(provider_status(&w)["usedBy"], json!(["coder-me"]));
}

// ------------------------------------------- the MCP probe (K3b)

use aap_tool_probe::testkit::{StubConfig, StubMcp};

/// A provider whose server is the stub: no header (so it is probed) and the stub's URL.
fn probed_provider(w: &World, url: &str) {
    w.edit_shared(PROVIDERS, "websearch", |p| {
        p["spec"]["mcp"]["url"] = json!(url);
        p["spec"]["mcp"]["headers"] = json!({});
    });
}

fn probe_on(timeout: Duration) -> aap_controller::Probe {
    aap_controller::Probe {
        enabled: true,
        timeout,
    }
}

#[tokio::test]
async fn a_probe_writes_reachable_and_the_tools_sorted() {
    let w = shared_world(&[]);
    let stub = StubMcp::start(StubConfig {
        tools: vec!["zeta".to_owned(), "alpha".to_owned()],
        ..StubConfig::default()
    })
    .await;
    probed_provider(&w, stub.url());
    let ctx = shared_ctx_probing(&w, &["coder-me"], false, probe_on(Duration::from_secs(2)));
    provider_pass(&w, &ctx).await;
    let status = provider_status(&w);
    is(&status, "Reachable", "True", "Probed");
    assert_eq!(status["probe"]["tools"], json!(["alpha", "zeta"]));
    assert!(status["probe"].get("toolsMore").is_none(), "{status}");
    assert!(status["probe"].get("incomplete").is_none(), "{status}");
    assert_eq!(message_of(&status, "Reachable"), "2 tools");
    // ANR-1520: the outcome is a series too, because `Reachable` is a status and a dashboard cannot query a status.
    assert_eq!(
        w.metrics.get(
            metric::TOOL_PROBE,
            &[("controller", "toolprovider"), ("result", "Probed")]
        ),
        1
    );
    // The endpoint has no MCP server: no `Reachable` condition and no `probe`, even with the probe on.
    endpoint_pass(&w, &ctx).await;
    let endpoint = endpoint_status(&w);
    assert!(
        endpoint["conditions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["type"] != "Reachable"),
        "{endpoint}"
    );
    assert!(endpoint.get("probe").is_none(), "{endpoint}");
}

#[tokio::test]
async fn a_provider_with_a_header_is_unknown_and_is_not_probed() {
    let w = shared_world(&[]);
    let stub = StubMcp::start(StubConfig {
        tools: vec!["x".to_owned()],
        ..StubConfig::default()
    })
    .await;
    probed_provider(&w, stub.url());
    w.edit_shared(PROVIDERS, "websearch", |p| {
        p["spec"]["mcp"]["headers"] = json!({
            "Authorization": {
                "prefix": "Bearer ",
                "secretRef": { "name": "agent-tools", "key": "SEARCH_MCP_TOKEN" }
            }
        });
    });
    let ctx = shared_ctx_probing(&w, &["coder-me"], false, probe_on(Duration::from_secs(2)));
    provider_pass(&w, &ctx).await;
    let status = provider_status(&w);
    is(&status, "Accepted", "True", "Valid");
    is(&status, "Reachable", "Unknown", "NeedsHeader");
    assert!(status.get("probe").is_none(), "{status}");
    assert!(stub.requests().is_empty(), "the server was not called");
    // The message says why, and holds no header name or value.
    let message = message_of(&status, "Reachable");
    assert!(
        !message.contains("Authorization") && !message.contains("SEARCH_MCP_TOKEN"),
        "{message}"
    );
}

#[tokio::test]
async fn probing_off_writes_no_reachable_and_no_probe() {
    let w = shared_world(&[]);
    let stub = StubMcp::start(StubConfig::default()).await;
    probed_provider(&w, stub.url());
    let ctx = shared_ctx(&w, &["coder-me"], false);
    provider_pass(&w, &ctx).await;
    let status = provider_status(&w);
    assert!(
        status["conditions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["type"] != "Reachable"),
        "{status}"
    );
    assert!(status.get("probe").is_none(), "{status}");
    assert!(stub.requests().is_empty(), "off means no request");
}

#[tokio::test]
async fn an_invalid_provider_is_unknown_and_is_not_probed() {
    let w = shared_world(&[]);
    let stub = StubMcp::start(StubConfig::default()).await;
    probed_provider(&w, stub.url());
    w.edit_shared(PROVIDERS, "websearch", |p| {
        p["spec"]["mcp"]["url"] = json!("https://user:hunter2@search.example/mcp");
    });
    let ctx = shared_ctx_probing(&w, &["coder-me"], false, probe_on(Duration::from_secs(2)));
    provider_pass(&w, &ctx).await;
    let status = provider_status(&w);
    is(&status, "Accepted", "False", "Invalid");
    is(&status, "Reachable", "Unknown", "Invalid");
    assert!(status.get("probe").is_none(), "{status}");
    assert!(
        stub.requests().is_empty(),
        "an invalid object is not probed"
    );
}

#[tokio::test]
async fn an_unreachable_server_is_false() {
    let w = shared_world(&[]);
    // Port 1 of the loopback: nothing listens there.
    probed_provider(&w, "http://127.0.0.1:1/mcp");
    let ctx = shared_ctx_probing(&w, &["coder-me"], false, probe_on(Duration::from_secs(1)));
    provider_pass(&w, &ctx).await;
    let status = provider_status(&w);
    is(&status, "Reachable", "False", "Unreachable");
    assert!(status.get("probe").is_none(), "{status}");
}

#[tokio::test]
async fn a_server_that_does_not_answer_in_time_is_false() {
    let w = shared_world(&[]);
    let stub = StubMcp::start(StubConfig {
        delay: Some(Duration::from_secs(5)),
        ..StubConfig::default()
    })
    .await;
    probed_provider(&w, stub.url());
    let ctx = shared_ctx_probing(
        &w,
        &["coder-me"],
        false,
        probe_on(Duration::from_millis(100)),
    );
    provider_pass(&w, &ctx).await;
    is(&provider_status(&w), "Reachable", "False", "Timeout");
}

#[tokio::test]
async fn a_server_that_lists_more_than_64_tools_is_counted() {
    let w = shared_world(&[]);
    let tools: Vec<String> = (0..70).map(|i| format!("tool_{i:03}")).collect();
    let stub = StubMcp::start(StubConfig {
        tools,
        ..StubConfig::default()
    })
    .await;
    probed_provider(&w, stub.url());
    let ctx = shared_ctx_probing(&w, &["coder-me"], false, probe_on(Duration::from_secs(2)));
    provider_pass(&w, &ctx).await;
    let status = provider_status(&w);
    is(&status, "Reachable", "True", "Probed");
    assert_eq!(status["probe"]["tools"].as_array().unwrap().len(), 64);
    assert_eq!(status["probe"]["toolsMore"], 6);
    assert_eq!(message_of(&status, "Reachable"), "70 tools");
}

#[tokio::test]
async fn a_probe_that_changes_nothing_is_not_written_again() {
    let w = shared_world(&[]);
    let stub = StubMcp::start(StubConfig {
        tools: vec!["one".to_owned()],
        ..StubConfig::default()
    })
    .await;
    probed_provider(&w, stub.url());
    let ctx = shared_ctx_probing(&w, &["coder-me"], false, probe_on(Duration::from_secs(2)));
    provider_pass(&w, &ctx).await;
    assert_eq!(w.fake.writes().len(), 1);
    w.fake.clear_calls();
    provider_pass(&w, &ctx).await;
    assert!(
        w.fake.writes().is_empty(),
        "the same probe result writes nothing: {:?}",
        w.fake.writes()
    );
    // It did probe again (a server's answer may change without a spec change): three requests more.
    assert_eq!(stub.requests().len(), 6);
}

#[tokio::test]
async fn a_probe_that_hits_the_page_bound_says_at_least() {
    let w = shared_world(&[]);
    let tools: Vec<String> = (0..100).map(|i| format!("tool_{i:03}")).collect();
    let stub = StubMcp::start(StubConfig {
        tools,
        page_size: Some(1),
        ..StubConfig::default()
    })
    .await;
    probed_provider(&w, stub.url());
    let ctx = shared_ctx_probing(&w, &["coder-me"], false, probe_on(Duration::from_secs(2)));
    provider_pass(&w, &ctx).await;
    let status = provider_status(&w);
    is(&status, "Reachable", "True", "Probed");
    assert_eq!(status["probe"]["tools"].as_array().unwrap().len(), 5);
    assert_eq!(status["probe"]["incomplete"], true, "{status}");
    assert_eq!(message_of(&status, "Reachable"), "at least 5 tools");
}

#[tokio::test]
async fn a_probe_does_not_outlive_the_pass_budget() {
    let w = shared_world(&[]);
    let stub = StubMcp::start(StubConfig {
        delay: Some(Duration::from_secs(5)),
        ..StubConfig::default()
    })
    .await;
    probed_provider(&w, stub.url());
    // The probe's own deadline is 60 s; the pass has 2 s, so the probe is cut at 1 s (five seconds of the pass are kept
    // for the status write) and the status says `Timeout`, rather than the pass being dropped with no status at all.
    let ctx = shared_ctx_full(
        &w,
        &["coder-me"],
        false,
        probe_on(Duration::from_secs(60)),
        Duration::from_secs(2),
    );
    provider_pass(&w, &ctx).await;
    is(&provider_status(&w), "Reachable", "False", "Timeout");
}

#[test]
fn the_probe_and_the_status_agree_on_the_tool_bound() {
    assert_eq!(aap_api::MAX_PROBED_TOOLS, aap_tool_probe::MAX_TOOLS);
}

/// A status that cannot be written because the API server does not serve the subresource (the operator was upgraded before
/// the CRDs chart) is a logged, backed-off failure: the error says what to do, its class is not the 5 s retry of an object
/// that is simply gone, and the wait grows.
#[tokio::test]
async fn a_status_subresource_the_api_server_does_not_serve_is_backed_off_and_says_what_to_do() {
    use aap_controller::{backoff, endpoint_error_policy};
    use aap_ports::{Classify, ErrorClass};
    let w = shared_world(&[]);
    let ctx = shared_ctx(&w, &["coder-me"], false);
    let o: ModelEndpoint =
        serde_json::from_value(w.fake.get(ENDPOINTS, NS, "gateway").unwrap()).unwrap();
    let o = Arc::new(o);
    w.fake.absent(&["modelendpoints/status"]);
    let error = reconcile_endpoint(o.clone(), ctx.clone())
        .await
        .unwrap_err();
    assert_eq!(error.class(), ErrorClass::Internal, "{error}");
    let text = error.to_string();
    assert!(
        text.contains("deploy/operator-crds") && text.contains("status"),
        "{text}"
    );
    let first = requeue_after(&endpoint_error_policy(o.clone(), &error, ctx.clone()));
    let second = requeue_after(&endpoint_error_policy(o.clone(), &error, ctx.clone()));
    assert_eq!(first, backoff(ErrorClass::Internal, 1));
    assert!(first >= Duration::from_secs(30), "{first:?}");
    assert!(second > first, "{first:?} then {second:?}");
}

// ------------------------------------------------------------------ release channels (AD-059, R3b)

/// `examples/release.yaml`: the service `chat` with `production` on `chat-r47` and `staging` on `chat-r51`.
fn release_world() -> World {
    release_world_with(Options::default())
}

fn release_world_with(options: Options) -> World {
    let w = World::with_options("release", options);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/release.yaml");
    let text = std::fs::read_to_string(path).unwrap();
    for doc in serde_yaml::Deserializer::from_str(&text) {
        let d: Value = serde::Deserialize::deserialize(doc).unwrap();
        if d["kind"] == "AgentConfig" {
            w.fake.put(CONFIGS, d);
        }
    }
    w
}

fn revision_id(n: u32) -> RuntimeId {
    RuntimeId::new(NS, format!("chat-r{n}"))
}

fn sorted(ids: Vec<RuntimeId>) -> Vec<String> {
    let mut names: Vec<String> = ids.iter().map(|i| i.name().to_owned()).collect();
    names.sort();
    names
}

#[tokio::test]
async fn each_live_revision_gets_its_own_workload_and_the_service_has_none() {
    let w = release_world();
    w.settle().await;

    assert_eq!(
        sorted(w.runtime.ids()),
        ["chat-r1", "chat-r2"],
        "one workload per live revision and none for the service: the default channel's revision is its workload"
    );
    let (r1, r2) = (
        w.runtime.spec(&revision_id(1)).unwrap(),
        w.runtime.spec(&revision_id(2)).unwrap(),
    );
    assert_ne!(r1.digest, r2.digest, "two configs, two revisions");
    assert_eq!(r1.owner.token(), "owner:uid-chat", "owned by the service");
    assert_eq!(r2.owner.token(), "owner:uid-chat");
    assert!(
        w.store.spec(&aap_ports::StoreId::new(NS, "chat")).is_some(),
        "the store is the service's"
    );
    assert!(
        w.store
            .spec(&aap_ports::StoreId::new(NS, "chat-r1"))
            .is_none(),
        "a revision has no store of its own"
    );
    assert_eq!(w.status()["state"], "Ready");
}

#[tokio::test]
async fn the_default_channels_revision_is_the_workload_of_the_service_name() {
    let w = release_world();
    w.settle().await;

    // No second set of pods: `chat` is not a workload, and the revision `production` names fronts the name.
    assert!(w.runtime.spec(&RuntimeId::new(NS, "chat")).is_none());
    let status = w.status();
    let default = status["channels"]["production"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(default, "chat-r1");
    let r1 = w.runtime.spec(&revision_id(1)).unwrap();
    let r2 = w.runtime.spec(&revision_id(2)).unwrap();
    assert_eq!(r1.network.front.as_deref(), Some("chat"));
    assert_eq!(
        r2.network.front, None,
        "only the default revision fronts the name"
    );
    // The name callers know answers, and it is the service's, not the revision's.
    assert_eq!(
        status["endpoints"]["a2a"],
        format!("http://chat.{NS}.svc:8080/")
    );
    assert_eq!(status["state"], "Ready");
}

#[tokio::test]
async fn a_service_with_neither_channels_nor_a_sleep_policy_keeps_its_name_on_its_pods() {
    let w = World::with_options(
        "chat",
        Options {
            activator: Some(aap_controller::Activator {
                selector: aap_ports::Selector {
                    match_labels: std::collections::BTreeMap::from([(
                        "app.kubernetes.io/name".to_owned(),
                        "aap-activator".to_owned(),
                    )]),
                    match_expressions: Vec::new(),
                },
            }),
            ..Options::default()
        },
    );
    w.settle().await;
    let spec = w.runtime.spec(&RuntimeId::new(NS, "chat")).unwrap();
    assert!(spec.network.direct, "the activator may still forward to it");
    assert_eq!(
        spec.network.route_to, None,
        "nothing to wake, nothing to route"
    );
}

#[tokio::test]
async fn every_live_revision_has_its_ready_pods_in_the_status_for_the_activators_wake() {
    let w = release_world();
    w.settle().await;
    let status = w.status();
    let revisions = status["revisions"].as_array().unwrap();
    assert_eq!(revisions.len(), 2);
    for r in revisions {
        assert!(
            r["readyReplicas"].as_i64().unwrap_or(0) > 0,
            "a live revision that runs says so: {r}"
        );
    }
}

#[tokio::test]
async fn moving_the_default_channel_moves_the_front_and_the_old_revision_drains() {
    let w = release_world();
    w.settle().await;
    let r1_before = w.runtime.spec(&revision_id(1)).unwrap();

    // `production` now points at the config `staging` has: one digest, so `chat-r2` serves both, and `chat-r1` leaves the
    // release with the workload it has.
    w.edit_service(|s| {
        s["spec"]["release"]["channels"]["production"]["configRef"]["name"] = json!("chat-r51");
    });
    w.pass().await.unwrap();

    let status = w.status();
    assert_eq!(status["channels"]["production"], "chat-r2");
    assert_eq!(
        w.runtime
            .spec(&revision_id(2))
            .unwrap()
            .network
            .front
            .as_deref(),
        Some("chat"),
        "the name follows the default channel"
    );
    assert_eq!(
        w.runtime.spec(&revision_id(1)).unwrap(),
        r1_before,
        "the old default is not applied again: it keeps its pods while it drains"
    );
    assert!(w.runtime.spec(&RuntimeId::new(NS, "chat")).is_none());
    assert_eq!(phase_of(&w, "chat-r1"), "Draining");
    assert_eq!(
        status["endpoints"]["a2a"],
        format!("http://chat.{NS}.svc:8080/")
    );
}

#[tokio::test]
async fn a_service_that_gains_a_release_gives_up_the_workload_it_had_under_its_own_name() {
    let w = release_world();
    let released = w.service();
    w.edit_service(|s| {
        s["spec"].as_object_mut().unwrap().remove("release");
    });
    w.settle().await;
    assert_eq!(sorted(w.runtime.ids()), ["chat"], "one workload, as before");

    w.fake.put(SERVICES, {
        let mut s = w.service();
        s["spec"]["release"] = released["spec"]["release"].clone();
        s
    });
    w.pass().await.unwrap();

    assert_eq!(
        sorted(w.runtime.ids()),
        ["chat-r1", "chat-r2"],
        "no workload of the service's own beside the revisions: no double pods"
    );
    assert_eq!(
        w.runtime
            .spec(&revision_id(1))
            .unwrap()
            .network
            .front
            .as_deref(),
        Some("chat")
    );
    assert_eq!(w.status()["state"], "Ready");
    // And it stays so.
    w.fake.clear_calls();
    w.pass().await.unwrap();
    assert!(w.fake.writes().is_empty(), "{:?}", w.fake.writes());
    assert_eq!(sorted(w.runtime.ids()), ["chat-r1", "chat-r2"]);
}

#[tokio::test]
async fn the_activator_forwards_to_every_revision_and_the_name_is_permanently_on_it() {
    let w = release_world_with(Options {
        activator: Some(aap_controller::Activator {
            selector: aap_ports::Selector {
                match_labels: std::collections::BTreeMap::from([(
                    "app.kubernetes.io/name".to_owned(),
                    "aap-activator".to_owned(),
                )]),
                match_expressions: Vec::new(),
            },
        }),
        ..Options::default()
    });
    w.settle().await;
    for n in [1, 2] {
        let spec = w.runtime.spec(&revision_id(n)).unwrap();
        assert!(
            spec.network.direct,
            "r{n}: `<revision>-direct` is what the activator forwards to"
        );
        assert!(
            spec.network.activator.is_some(),
            "r{n}: its policy admits the activator"
        );
        // The front is the default revision's: the activator holds the name, awake or asleep, and only that revision carries it.
        let front = spec.network.front.is_some();
        assert_eq!(
            spec.network.route_to.is_some(),
            front,
            "r{n}: the name routes to the activator, on the default revision only"
        );
    }
    let fronts = [1, 2]
        .iter()
        .filter(|n| {
            w.runtime
                .spec(&revision_id(**n))
                .unwrap()
                .network
                .front
                .is_some()
        })
        .count();
    assert_eq!(fronts, 1, "exactly one revision fronts the name");
}

#[tokio::test]
async fn a_second_pass_changes_nothing_in_a_released_service() {
    let w = release_world();
    w.settle().await;
    let before = (
        w.runtime.spec(&revision_id(1)),
        w.runtime.spec(&revision_id(2)),
    );
    w.fake.clear_calls();
    w.pass().await.unwrap();
    assert!(w.fake.writes().is_empty(), "{:?}", w.fake.writes());
    assert_eq!(
        before,
        (
            w.runtime.spec(&revision_id(1)),
            w.runtime.spec(&revision_id(2))
        )
    );
}

#[tokio::test]
async fn a_revision_that_leaves_the_live_set_keeps_its_workload() {
    let w = release_world();
    w.settle().await;
    let staging_before = w.runtime.spec(&revision_id(2)).unwrap();

    // `staging` goes back to the config `production` has: one digest, so one live revision.
    w.edit_service(|s| {
        s["spec"]["release"]["channels"]["staging"]["configRef"]["name"] = json!("chat-r47");
    });
    w.pass().await.unwrap();

    assert_eq!(
        sorted(w.runtime.ids()),
        ["chat-r1", "chat-r2"],
        "nothing is deleted: retiring a revision is the drain controller's"
    );
    assert_eq!(
        w.runtime.spec(&revision_id(2)).unwrap(),
        staging_before,
        "and the one that left is not touched"
    );
}

#[tokio::test]
async fn a_channel_that_names_a_missing_config_blocks_the_service_and_creates_nothing() {
    let w = release_world();
    w.fake.delete(CONFIGS, NS, "chat-r51");
    w.settle().await;
    let status = w.status();
    assert_eq!(status["state"], "Blocked");
    let (truth, _) = cond(&status, "ConfigResolved");
    assert_eq!(truth, "False");
    assert!(
        status["conditions"].to_string().contains("chat-r51"),
        "the message names the config: {status}"
    );
    assert!(w.runtime.ids().is_empty(), "no channel runs alone");
}

#[tokio::test]
async fn a_channel_that_stops_resolving_leaves_the_revisions_as_they_are() {
    let w = release_world();
    w.settle().await;
    let before = sorted(w.runtime.ids());
    w.fake.delete(CONFIGS, NS, "chat-r51");
    w.pass().await.unwrap();
    assert_eq!(w.status()["state"], "Blocked");
    assert_eq!(sorted(w.runtime.ids()), before);
}

#[tokio::test]
async fn suspending_a_released_service_holds_every_revision_at_zero() {
    let w = release_world();
    w.settle().await;
    assert!(!w.runtime.spec(&revision_id(1)).unwrap().suspend);

    w.edit_service(|s| s["spec"]["suspend"] = json!(true));
    w.pass().await.unwrap();
    for n in [1, 2] {
        assert!(w.runtime.spec(&revision_id(n)).unwrap().suspend, "r{n}");
    }

    w.edit_service(|s| s["spec"]["suspend"] = json!(false));
    w.pass().await.unwrap();
    assert!(!w.runtime.spec(&revision_id(1)).unwrap().suspend);
}

#[tokio::test]
async fn a_revision_name_held_by_a_foreign_object_blocks_the_service_and_names_it() {
    let w = release_world();
    w.runtime.set_foreign(&revision_id(2), true);
    w.settle().await;
    let status = w.status();
    assert_eq!(status["state"], "Blocked");
    assert!(
        status["conditions"].to_string().contains("chat-r2"),
        "{status}"
    );
    assert!(
        w.runtime.spec(&revision_id(1)).is_some(),
        "the other revision was still applied"
    );
    assert!(w.runtime.spec(&revision_id(2)).is_none(), "nothing adopted");
}

#[tokio::test]
async fn deleting_a_released_service_removes_the_workload_of_every_revision() {
    let w = release_world();
    w.settle().await;
    assert_eq!(w.runtime.ids().len(), 2);

    w.fake.delete(SERVICES, NS, "chat");
    w.pass().await.unwrap();

    assert!(w.runtime.ids().is_empty(), "{:?}", w.runtime.ids());
    assert!(w.fake.get(SERVICES, NS, "chat").is_none());
}

#[tokio::test]
async fn a_channel_moved_to_a_new_config_never_overwrites_the_workload_of_another_revision() {
    let w = release_world();
    w.settle().await;
    let (r1, r2) = (
        w.runtime.spec(&revision_id(1)).unwrap(),
        w.runtime.spec(&revision_id(2)).unwrap(),
    );

    // `staging` moves to a config no revision has run. With no `status.revisions` to remember the numbers, it would
    // be numbered `r2` again, and `chat-r2` would be replaced in place.
    let mut next = w.fake.get(CONFIGS, NS, "chat-r51").unwrap();
    next["metadata"]["name"] = json!("chat-r52");
    next["metadata"].as_object_mut().unwrap().remove("uid");
    next["spec"]["harness"]["adam"]["agent"]["folder"]["files"]["instructions.md"] =
        json!("---\nname: chat\n---\nA third set of instructions.");
    w.fake.put(CONFIGS, next);
    w.edit_service(|s| {
        s["spec"]["release"]["channels"]["staging"]["configRef"]["name"] = json!("chat-r52");
    });
    w.pass().await.unwrap();

    assert_eq!(
        w.runtime.spec(&revision_id(2)).unwrap(),
        r2,
        "the workload of r2 is as it was, byte for byte"
    );
    assert_eq!(w.runtime.spec(&revision_id(1)).unwrap(), r1);
    let r3 = w.runtime.spec(&revision_id(3)).expect("a new number");
    assert_ne!(r3.digest, r2.digest);
    assert_eq!(sorted(w.runtime.ids()), ["chat-r1", "chat-r2", "chat-r3"]);

    // The next pass finds the same numbers: r3 keeps its number, and nothing is written.
    w.fake.clear_calls();
    w.pass().await.unwrap();
    assert_eq!(w.runtime.spec(&revision_id(3)).unwrap(), r3);
    assert_eq!(sorted(w.runtime.ids()).len(), 3, "no r4");
    assert!(w.fake.writes().is_empty(), "{:?}", w.fake.writes());

    // The old config comes back: its workload is still r2, and no new one is made.
    w.edit_service(|s| {
        s["spec"]["release"]["channels"]["staging"]["configRef"]["name"] = json!("chat-r51");
    });
    w.pass().await.unwrap();
    assert_eq!(w.runtime.spec(&revision_id(2)).unwrap(), r2);
    assert_eq!(sorted(w.runtime.ids()).len(), 3);
}

#[tokio::test]
async fn status_revisions_remembers_each_live_revision_newest_first() {
    let w = release_world();
    w.settle().await;
    let revisions = w.status()["revisions"].clone();
    let list = revisions.as_array().expect("status.revisions is written");
    let names: Vec<_> = list.iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["chat-r2", "chat-r1"], "newest first");
    for r in list {
        assert!(r["digest"].as_str().unwrap().starts_with("sha256:"), "{r}");
        assert_eq!(r["phase"], "Current", "{r}");
        // Deprecated (R4b): never written.
        assert!(r.get("epochs").is_none(), "{r}");
        assert!(r.get("openRuns").is_none(), "{r}");
    }
    assert_ne!(list[0]["digest"], list[1]["digest"]);
}

#[tokio::test]
async fn status_channels_names_the_revision_each_channel_serves() {
    let w = release_world();
    w.settle().await;
    let status = w.status();
    assert_eq!(
        status["channels"],
        json!({ "production": "chat-r1", "staging": "chat-r2" }),
        "{status}"
    );
    // Every value is a revision that status.revisions lists.
    let names: Vec<_> = status["revisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["name"].clone())
        .collect();
    for target in status["channels"].as_object().unwrap().values() {
        assert!(names.contains(target), "{target} is not in {names:?}");
    }
}

#[tokio::test]
async fn a_channel_that_moves_is_rewritten_and_one_that_stops_resolving_keeps_the_last_answer() {
    let w = release_world();
    w.settle().await;
    w.edit_service(|s| {
        s["spec"]["release"]["channels"]["staging"]["configRef"]["name"] = json!("chat-r47");
    });
    w.pass().await.unwrap();
    assert_eq!(
        w.status()["channels"],
        json!({ "production": "chat-r1", "staging": "chat-r1" })
    );

    // A pass that blocks does not know the channels: what the activator was told stays.
    w.fake.delete(CONFIGS, NS, "chat-r51");
    w.edit_service(|s| {
        s["spec"]["release"]["channels"]["staging"]["configRef"]["name"] = json!("chat-r51");
    });
    w.pass().await.unwrap();
    assert_eq!(w.status()["state"], "Blocked");
    assert_eq!(
        w.status()["channels"],
        json!({ "production": "chat-r1", "staging": "chat-r1" })
    );
}

#[tokio::test]
async fn a_service_that_drops_spec_release_loses_status_channels() {
    let w = release_world();
    w.settle().await;
    assert!(w.status()["channels"].is_object());
    w.edit_service(|s| {
        s["spec"].as_object_mut().unwrap().remove("release");
    });
    w.pass().await.unwrap();
    assert!(
        w.status().get("channels").is_none(),
        "no channel is named once there is no release: {}",
        w.status()
    );
}

#[tokio::test]
async fn a_second_pass_writes_nothing_once_status_revisions_is_there() {
    let w = release_world();
    w.settle().await;
    let before = w.status()["revisions"].clone();
    w.fake.clear_calls();
    w.pass().await.unwrap();
    assert!(w.fake.writes().is_empty(), "{:?}", w.fake.writes());
    assert_eq!(w.status()["revisions"], before);
}

#[tokio::test]
async fn a_revision_that_left_the_live_set_stays_in_status_as_draining_while_nothing_answers() {
    let w = release_world();
    w.settle().await;
    let staging = w.status()["revisions"][0].clone();
    assert_eq!(staging["name"], "chat-r2");

    w.edit_service(|s| {
        s["spec"]["release"]["channels"]["staging"]["configRef"]["name"] = json!("chat-r47");
    });
    w.pass().await.unwrap();

    let list = w.status()["revisions"].as_array().unwrap().clone();
    let r2 = list.iter().find(|r| r["name"] == "chat-r2").expect("kept");
    assert_eq!(r2["phase"], "Draining");
    assert_eq!(r2["digest"], staging["digest"], "its digest is as it was");
    let r1 = list.iter().find(|r| r["name"] == "chat-r1").unwrap();
    assert_eq!(r1["phase"], "Current");
    assert!(
        w.runtime.spec(&revision_id(2)).is_some(),
        "nothing says it is drained, so its workload stays"
    );

    // The channel goes back: the revision is live again, under its own number.
    w.edit_service(|s| {
        s["spec"]["release"]["channels"]["staging"]["configRef"]["name"] = json!("chat-r51");
    });
    w.pass().await.unwrap();
    let list = w.status()["revisions"].as_array().unwrap().clone();
    assert_eq!(list.len(), 2, "{list:?}");
    assert!(list.iter().all(|r| r["phase"] == "Current"), "{list:?}");
}

#[tokio::test]
async fn a_number_is_not_given_again_after_its_workload_was_deleted_by_hand() {
    let w = release_world();
    w.settle().await;
    let r2 = w.runtime.spec(&revision_id(2)).unwrap();
    // Without `status.revisions` the provider's answer is all the pass has: nothing holds `chat-r2` any more, so the
    // number would go to the next new digest.
    w.runtime
        .delete(&revision_id(2), aap_ports::DeletionPolicy::Delete)
        .await
        .unwrap();

    let mut next = w.fake.get(CONFIGS, NS, "chat-r51").unwrap();
    next["metadata"]["name"] = json!("chat-r52");
    next["metadata"].as_object_mut().unwrap().remove("uid");
    next["spec"]["harness"]["adam"]["agent"]["folder"]["files"]["instructions.md"] =
        json!("---\nname: chat\n---\nA third set of instructions.");
    w.fake.put(CONFIGS, next);
    w.edit_service(|s| {
        s["spec"]["release"]["channels"]["staging"]["configRef"]["name"] = json!("chat-r52");
    });
    w.pass().await.unwrap();

    assert!(
        w.runtime.spec(&revision_id(3)).is_some(),
        "the new digest takes r3: r2 is remembered"
    );
    assert_ne!(w.runtime.spec(&revision_id(3)).unwrap().digest, r2.digest);
    assert!(
        w.runtime.spec(&revision_id(2)).is_none(),
        "r2 is not made again for another digest"
    );
}

#[tokio::test]
async fn deleting_a_service_whose_release_no_longer_resolves_still_removes_every_revision() {
    // The channels' configs are gone when the finalizer runs, and `status.revisions` is empty (R4 writes it): the
    // plan cannot say which revisions exist, but the provider can. A claim has no owner reference, so a revision
    // that is not passed to `delete` leaks its volumes.
    let w = release_world();
    w.settle().await;
    assert_eq!(w.runtime.ids().len(), 2);
    w.fake.delete(CONFIGS, NS, "chat-r47");
    w.fake.delete(CONFIGS, NS, "chat-r51");

    w.fake.delete(SERVICES, NS, "chat");
    w.pass().await.unwrap();

    assert!(w.runtime.ids().is_empty(), "{:?}", w.runtime.ids());
    assert!(w.fake.get(SERVICES, NS, "chat").is_none());
}

#[tokio::test]
async fn deleting_a_service_never_removes_the_workload_of_another_service_named_like_a_revision() {
    let w = release_world();
    w.settle().await;
    // Another service of the namespace is called `chat-r9`: its name looks like a revision of `chat`.
    let mut other = w.service();
    other["metadata"]["name"] = json!("chat-r9");
    other["metadata"]["uid"] = json!("uid-chat-r9");
    other["spec"].as_object_mut().unwrap().remove("release");
    other.as_object_mut().unwrap().remove("status");
    w.fake.put(SERVICES, other);
    let theirs = RuntimeId::new(NS, "chat-r9");
    w.runtime
        .ensure(&theirs, &w.runtime.spec(&revision_id(1)).unwrap())
        .await
        .unwrap();
    w.fake.delete(CONFIGS, NS, "chat-r47");
    w.fake.delete(CONFIGS, NS, "chat-r51");

    w.fake.delete(SERVICES, NS, "chat");
    w.pass().await.unwrap();

    assert_eq!(sorted(w.runtime.ids()), ["chat-r9"], "only chat's own went");
}

// ------------------------------------------------------------------ the drain controller (R4b)

/// `chat-r2` (staging) left the live set: its channel now names r1's config. It is `Draining`, and the
/// activity port has not been told anything.
async fn draining_world() -> World {
    let w = release_world();
    w.settle().await;
    w.edit_service(|s| {
        s["spec"]["release"]["channels"]["staging"]["configRef"]["name"] = json!("chat-r47");
    });
    w.pass().await.unwrap();
    assert_eq!(phase_of(&w, "chat-r2"), "Draining");
    w
}

fn phase_of(w: &World, revision: &str) -> String {
    w.status()["revisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == revision)
        .unwrap_or_else(|| panic!("no {revision} in {}", w.status()))["phase"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn a_drained_revision_is_retired_and_only_its_workload_is_deleted() {
    let w = draining_world().await;
    w.activity.set(&revision_id(2), aap_ports::Drain::Drained);
    w.pass().await.unwrap();

    assert_eq!(phase_of(&w, "chat-r2"), "Retired");
    assert_eq!(phase_of(&w, "chat-r1"), "Current");
    assert_eq!(
        sorted(w.runtime.ids()),
        ["chat-r1"],
        "only the retired revision's workload went"
    );
    assert!(w.runtime.spec(&revision_id(1)).is_some());
}

#[tokio::test]
async fn a_revision_nobody_answers_for_is_kept() {
    let w = draining_world().await;
    w.pass().await.unwrap();
    assert_eq!(phase_of(&w, "chat-r2"), "Draining");
    assert!(w.runtime.spec(&revision_id(2)).is_some());
    assert!(w.activity.asked().contains(&revision_id(2)), "it was asked");
}

#[tokio::test]
async fn a_revision_with_open_runs_is_kept() {
    let w = draining_world().await;
    w.activity
        .set(&revision_id(2), aap_ports::Drain::Open { runs: 3 });
    w.pass().await.unwrap();
    assert_eq!(phase_of(&w, "chat-r2"), "Draining");
    assert!(w.runtime.spec(&revision_id(2)).is_some());
}

#[tokio::test]
async fn an_error_from_the_activity_port_keeps_the_revision() {
    let w = draining_world().await;
    w.activity.set(&revision_id(2), aap_ports::Drain::Drained);
    w.activity.break_source(&revision_id(2));
    w.pass().await.expect("the pass itself does not fail");
    assert_eq!(phase_of(&w, "chat-r2"), "Draining");
    assert!(w.runtime.spec(&revision_id(2)).is_some());
}

#[tokio::test]
async fn the_current_revision_is_never_retired_nor_asked_about() {
    let w = draining_world().await;
    // The port says every revision is drained, r1 (live) included.
    w.activity.set(&revision_id(1), aap_ports::Drain::Drained);
    w.activity.set(&revision_id(2), aap_ports::Drain::Drained);
    w.settle().await;
    assert_eq!(phase_of(&w, "chat-r1"), "Current");
    assert!(w.runtime.spec(&revision_id(1)).is_some());
    assert!(
        w.runtime.spec(&RuntimeId::new(NS, "chat")).is_none(),
        "no workload of the service's own"
    );
    assert!(
        !w.activity.asked().contains(&revision_id(1)),
        "a live revision is not asked about"
    );
}

#[tokio::test]
async fn retiring_twice_changes_nothing_and_asks_no_more() {
    let w = draining_world().await;
    w.activity.set(&revision_id(2), aap_ports::Drain::Drained);
    w.pass().await.unwrap();
    let asked = w.activity.asked().len();
    let before = w.status()["revisions"].clone();

    w.fake.clear_calls();
    w.pass().await.unwrap();
    assert!(w.fake.writes().is_empty(), "{:?}", w.fake.writes());
    assert_eq!(w.status()["revisions"], before);
    assert_eq!(
        w.activity.asked().len(),
        asked,
        "a retired one is not asked"
    );
    assert_eq!(sorted(w.runtime.ids()), ["chat-r1"]);
}

#[tokio::test]
async fn a_retired_revision_does_not_come_back_as_a_workload() {
    let w = draining_world().await;
    w.activity.set(&revision_id(2), aap_ports::Drain::Drained);
    w.pass().await.unwrap();
    w.pass().await.unwrap();
    assert!(w.runtime.spec(&revision_id(2)).is_none());
    assert_eq!(
        w.status()["channels"],
        json!({ "production": "chat-r1", "staging": "chat-r1" })
    );
}

#[tokio::test]
async fn old_epochs_and_open_runs_in_status_are_dropped() {
    let w = release_world();
    w.settle().await;
    w.edit_service(|s| {
        let r = &mut s["status"]["revisions"][0];
        r["epochs"] = json!({ "min": 1, "max": 2 });
        r["openRuns"] = json!({ "1": 4 });
    });
    w.pass().await.unwrap();
    for r in w.status()["revisions"].as_array().unwrap() {
        assert!(r.get("epochs").is_none(), "{r}");
        assert!(r.get("openRuns").is_none(), "{r}");
    }
}

// ------------------------------------------------------------------ the drain keeps a draining revision up

/// A draining revision at zero replicas (the service was asleep when it left the release) refuses the drain controller's
/// question, so it would never drain. The pass raises it to one replica, and says how many are ready.
#[tokio::test]
async fn a_draining_revision_at_zero_is_raised_to_one_replica() {
    let w = draining_world().await;
    w.runtime.suspend(&revision_id(2)).await.unwrap();
    assert!(w.runtime.spec(&revision_id(2)).is_some());

    w.pass().await.unwrap();
    assert_eq!(
        w.runtime.status(&revision_id(2)).await.unwrap().phase,
        aap_ports::Phase::Ready,
        "it can answer again"
    );
    assert_eq!(phase_of(&w, "chat-r2"), "Draining");
    let r2 = w.status()["revisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "chat-r2")
        .unwrap()
        .clone();
    assert!(r2["readyReplicas"].as_i64().unwrap() >= 1, "{r2}");
    assert!(
        w.activity.asked().contains(&revision_id(2)),
        "and it is asked"
    );
}

#[tokio::test]
async fn a_draining_revision_that_runs_is_not_touched() {
    let w = draining_world().await;
    let before = w.runtime.spec(&revision_id(2)).unwrap();
    w.pass().await.unwrap();
    assert_eq!(w.runtime.spec(&revision_id(2)).unwrap(), before);
}

/// A person's `suspend` holds every revision at zero, a draining one too: it waits for the service to resume.
#[tokio::test]
async fn a_person_who_suspends_the_service_keeps_a_draining_revision_at_zero() {
    let w = draining_world().await;
    w.edit_service(|s| s["spec"]["suspend"] = json!(true));
    w.runtime.suspend(&revision_id(2)).await.unwrap();
    w.pass().await.unwrap();
    assert_eq!(
        w.runtime.status(&revision_id(2)).await.unwrap().phase,
        aap_ports::Phase::Suspended
    );
}

/// The drain has its own switch. Without a source (the default) nothing is woken, nothing is written for the replicas and
/// the timer is the settled one.
#[tokio::test]
async fn with_the_drain_off_a_draining_revision_is_left_at_zero_and_the_timer_is_the_settled_one() {
    let mut w = release_world();
    w.settle().await;
    w.ctx = Arc::new(
        Context::new(
            w.fake.client(),
            Scripted::wrapping(w.runtime.clone()),
            w.store.clone(),
            owner(),
            Options::default(),
        )
        .with_clock(clock())
        .with_metrics(w.metrics.clone()),
    );
    w.edit_service(|s| {
        s["spec"]["release"]["channels"]["staging"]["configRef"]["name"] = json!("chat-r47");
    });
    w.pass().await.unwrap();
    assert_eq!(phase_of(&w, "chat-r2"), "Draining");
    w.runtime.suspend(&revision_id(2)).await.unwrap();
    let action = w.pass().await.unwrap();
    assert_eq!(
        w.runtime.status(&revision_id(2)).await.unwrap().phase,
        aap_ports::Phase::Suspended
    );
    assert_eq!(requeue_after(&action), Options::default().resync.settled);
}

/// Q77.2: while a revision drains, the service is looked at again soon, not at the settled period.
#[tokio::test]
async fn a_service_with_a_draining_revision_is_looked_at_again_at_the_pending_period() {
    let w = draining_world().await;
    let action = w.pass().await.unwrap();
    assert_eq!(phase_of(&w, "chat-r2"), "Draining");
    assert_eq!(requeue_after(&action), Options::default().resync.pending);

    // Retired: nothing drains any more, and the timer is the settled one again.
    w.activity.set(&revision_id(2), aap_ports::Drain::Drained);
    w.pass().await.unwrap();
    let action = w.pass().await.unwrap();
    assert_eq!(phase_of(&w, "chat-r2"), "Retired");
    assert_eq!(requeue_after(&action), Options::default().resync.settled);
}

// ------------------------------------------------ a GitHub identity (ADR 0131, decision 8)

/// A directory that holds one App, and counts the questions.
struct Apps {
    app: Option<aap_ports::GithubAppRef>,
    down: bool,
    asked: tokio::sync::Mutex<Vec<(String, String)>>,
}

impl aap_ports::GithubAppSource for Apps {
    fn app_of<'a>(
        &'a self,
        person: &'a str,
        kombi: &'a str,
    ) -> futures::future::BoxFuture<
        'a,
        Result<Option<aap_ports::GithubAppRef>, aap_ports::GithubAppSourceError>,
    > {
        self.asked
            .try_lock()
            .unwrap()
            .push((person.to_owned(), kombi.to_owned()));
        let answer = if self.down {
            Err(aap_ports::GithubAppSourceError::Unavailable("down".into()))
        } else {
            Ok(self.app.clone())
        };
        Box::pin(async move { answer })
    }
}

fn app_of_alice() -> aap_ports::GithubAppRef {
    aap_ports::GithubAppRef {
        id: "1001".into(),
        owners: vec!["alice".into()],
        secret_name: "github-app-1001".into(),
        secret_key: "private-key".into(),
    }
}

/// A coder that asks for an identity, owned by `Alice` (the account is stored as the API writes it: lower-cased by the
/// API, but a hand-made object may not be, so the operator lower-cases too).
fn asking(account: Option<&str>, apps: Apps) -> (World, Arc<Apps>) {
    let w = World::new("coder");
    let apps = Arc::new(apps);
    let ctx = Arc::new(
        Context::new(
            w.fake.client(),
            Scripted::wrapping(w.runtime.clone()),
            w.store.clone(),
            owner(),
            Options::default(),
        )
        .with_clock(clock())
        .with_github_apps(apps.clone()),
    );
    w.edit_config(|c| {
        let github = &mut c["spec"]["harness"]["adam"]["coder"]["github"];
        github.as_object_mut().unwrap().remove("app");
        github["identity"] = json!({});
    });
    w.edit_service(|s| {
        if let Some(a) = account {
            s["spec"]["account"] = json!(a);
        }
    });
    (World { ctx, ..w }, apps)
}

#[tokio::test]
async fn a_coder_that_asks_for_an_identity_runs_as_the_app_the_directory_found() {
    let (w, apps) = asking(
        Some("Alice"),
        Apps {
            app: Some(app_of_alice()),
            down: false,
            asked: Default::default(),
        },
    );
    w.settle().await;
    let status = w.status();
    assert_ne!(status["state"], "Blocked", "{status}");
    is(&status, "ConfigResolved", "True", "Resolved");
    let spec = w.runtime.spec(&w.id()).expect("the agent was applied");
    // The App's key is mounted from the Secret the directory named.
    assert!(
        format!("{spec:?}").contains("github-app-1001"),
        "the key's Secret is in the pod"
    );
    let asked = apps.asked.lock().await.clone();
    assert_eq!(asked.first(), Some(&("alice".to_owned(), w.name.clone())));
}

#[tokio::test]
async fn an_identity_with_no_app_or_no_account_blocks_the_service_and_says_why() {
    for (account, apps) in [
        (
            Some("alice"),
            Apps {
                app: None,
                down: false,
                asked: Default::default(),
            },
        ),
        (
            None,
            Apps {
                app: Some(app_of_alice()),
                down: false,
                asked: Default::default(),
            },
        ),
    ] {
        let (w, asks) = asking(account, apps);
        w.settle().await;
        let status = w.status();
        assert_eq!(status["state"], "Blocked", "{status}");
        is(&status, "ConfigResolved", "False", "ConfigInvalid");
        let message = status["conditions"][0]["message"].as_str().unwrap();
        assert!(
            message.contains("github.identity") && message.contains("no GitHub App"),
            "{message}"
        );
        if account.is_none() {
            assert!(
                asks.asked.lock().await.is_empty(),
                "no account: nobody is asked"
            );
        }
    }
}

#[tokio::test]
async fn a_directory_that_is_down_fails_the_pass_it_does_not_invalidate_the_config() {
    let (w, _) = asking(
        Some("alice"),
        Apps {
            app: None,
            down: true,
            asked: Default::default(),
        },
    );
    w.pass().await.unwrap(); // the finalizer
    let err = w.pass().await.unwrap_err();
    assert_eq!(err.class(), ErrorClass::Transient, "{err}");
    assert_ne!(w.service()["status"]["state"], "Blocked");
}

// ------------------------------------------------------------------ AgentRevision snapshots (AD-088)

const REVISIONS: &str = "agentrevisions";

fn snapshot_of(w: &World, name: &str) -> Option<Value> {
    w.fake.get(REVISIONS, NS, name)
}

fn revision_names(w: &World) -> Vec<String> {
    let mut names: Vec<String> = [
        "chat-r1", "chat-r2", "chat-r3", "chat-r4", "chat-r5", "chat-r6",
    ]
    .iter()
    .filter(|n| snapshot_of(w, n).is_some())
    .map(|n| (*n).to_owned())
    .collect();
    names.sort();
    names
}

/// A stored `AgentRevision` as an earlier operator would have written it: the spec of the snapshot the first revision made, under
/// `name` and `number`.
fn stored_revision(w: &World, name: &str, number: u32, digest: &str) -> Value {
    let mut object = snapshot_of(w, "chat-r1").expect("the first revision has a snapshot");
    object["metadata"] = json!({ "name": name, "namespace": NS });
    object["spec"]["number"] = json!(number);
    object["spec"]["resolved"]["digest"] = json!(digest);
    object.as_object_mut().unwrap().remove("status");
    object
}

#[tokio::test]
async fn each_live_revision_of_a_released_service_gets_one_snapshot_the_service_owns() {
    let w = release_world();
    w.settle().await;

    assert_eq!(revision_names(&w), ["chat-r1", "chat-r2"]);
    let status = w.status();
    for (name, number) in [("chat-r1", 1), ("chat-r2", 2)] {
        let object = snapshot_of(&w, name).unwrap();
        let spec = &object["spec"];
        assert_eq!(spec["serviceRef"]["name"], "chat");
        assert_eq!(spec["number"], number);
        let recorded = status["revisions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["name"] == name)
            .unwrap();
        assert_eq!(
            spec["resolved"]["digest"], recorded["digest"],
            "the snapshot records the digest status.revisions has"
        );
        let owner = &object["metadata"]["ownerReferences"][0];
        assert_eq!(owner["kind"], "AgentService");
        assert_eq!(owner["name"], "chat");
        assert_eq!(owner["uid"], "uid-chat");
        assert!(
            spec["config"]["harness"].is_object(),
            "the config is written down: {spec}"
        );
    }
    assert_ne!(
        snapshot_of(&w, "chat-r1").unwrap()["spec"]["source"]["configRef"]["name"],
        snapshot_of(&w, "chat-r2").unwrap()["spec"]["source"]["configRef"]["name"]
    );
}

#[tokio::test]
async fn a_snapshot_says_it_is_reproducible_and_a_pass_that_finds_nothing_new_writes_nothing() {
    let w = release_world();
    w.settle().await;
    w.pass().await.unwrap();
    for name in ["chat-r1", "chat-r2"] {
        let object = snapshot_of(&w, name).unwrap();
        is(&object["status"], "Reproducible", "True", "Reproduced");
    }
    w.fake.clear_calls();
    w.pass().await.unwrap();
    assert!(
        w.fake.writes().is_empty(),
        "no second create, no delete, no status write: {:?}",
        w.fake.writes()
    );
}

#[tokio::test]
async fn the_snapshot_of_a_revision_does_not_move_when_its_config_is_edited() {
    let w = release_world();
    w.settle().await;
    let before = snapshot_of(&w, "chat-r1").unwrap();

    // `production` names `chat-r47`: an edit of it is a new digest, so a new revision, and the old one is the snapshot.
    w.fake.put(CONFIGS, {
        let mut c = w.fake.get(CONFIGS, NS, "chat-r47").unwrap();
        c["spec"]["harness"]["adam"]["agent"]["folder"]["files"]["instructions.md"] = json!(
            "---\nname: chat\ndescription: A chat assistant.\n---\nYour name is Chat, edited.\n"
        );
        c
    });
    w.pass().await.unwrap();
    w.pass().await.unwrap();

    assert_eq!(
        snapshot_of(&w, "chat-r1").unwrap()["spec"],
        before["spec"],
        "an AgentRevision is created and never patched"
    );
    assert!(
        snapshot_of(&w, "chat-r3").is_some(),
        "the edit made revision 3: {:?}",
        revision_names(&w)
    );
    assert_eq!(phase_of(&w, "chat-r1"), "Draining");
}

#[tokio::test]
async fn an_object_that_is_there_is_left_as_it_is_and_a_digest_that_differs_is_said_not_repaired() {
    let w = release_world();
    w.settle().await;
    w.fake.put(
        REVISIONS,
        stored_revision(&w, "chat-r1", 1, "sha256:somethingelse"),
    );
    w.fake.clear_calls();
    w.pass().await.unwrap();
    let object = snapshot_of(&w, "chat-r1").unwrap();
    assert_eq!(object["spec"]["resolved"]["digest"], "sha256:somethingelse");
    assert!(
        w.fake
            .writes()
            .iter()
            .all(|c| !(c.method == "POST" || c.method == "DELETE")),
        "{:?}",
        w.fake.writes()
    );
    is(&object["status"], "Reproducible", "False", "DigestDiffers");
}

#[tokio::test]
async fn a_channel_pinned_to_a_revision_runs_it_from_the_record_with_its_config_gone() {
    let w = release_world();
    w.settle().await;
    let before = w.runtime.spec(&revision_id(1)).unwrap();

    // The config `production` came from is deleted, and the channel is pinned to the revision that config made. The service's
    // own `configRef` still has to name a config, so it moves to the one that exists.
    w.fake.delete(CONFIGS, NS, "chat-r47");
    w.edit_service(|s| {
        s["spec"]["configRef"]["name"] = json!("chat-r51");
        s["spec"]["release"]["channels"]["production"] =
            json!({ "revisionRef": { "name": "chat-r1" } });
    });
    w.pass().await.unwrap();
    w.pass().await.unwrap();

    let status = w.status();
    assert_eq!(status["state"], "Ready", "{status}");
    assert_eq!(status["channels"]["production"], "chat-r1");
    assert_eq!(
        w.runtime.spec(&revision_id(1)).unwrap(),
        before,
        "the same revision, the same pods"
    );
    assert_eq!(phase_of(&w, "chat-r1"), "Current");
    assert!(
        snapshot_of(&w, "chat-r1").is_some(),
        "the record the channel pins is kept"
    );
}

#[tokio::test]
async fn a_channel_pinned_to_a_revision_that_does_not_exist_blocks_the_service_and_says_which() {
    let w = release_world();
    w.settle().await;
    w.edit_service(|s| {
        s["spec"]["release"]["channels"]["production"] =
            json!({ "revisionRef": { "name": "chat-r9" } });
    });
    w.pass().await.unwrap();
    let status = w.status();
    is(&status, "ConfigResolved", "False", "ConfigReferentMissing");
    let message = status["conditions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["type"] == "ConfigResolved")
        .unwrap()["message"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        message.contains("channels[production].revisionRef.name") && message.contains("chat-r9"),
        "{message}"
    );
}

#[tokio::test]
async fn a_record_that_does_not_resolve_is_not_reproducible_and_does_not_stop_the_service() {
    let w = release_world();
    w.settle().await;
    let mut object = stored_revision(&w, "chat-r1", 1, "sha256:x");
    object["spec"]["config"] = json!({ "harness": { "type": "a2a" } });
    w.fake.put(REVISIONS, object);
    w.pass().await.unwrap();
    is(
        &snapshot_of(&w, "chat-r1").unwrap()["status"],
        "Reproducible",
        "False",
        "NotResolvable",
    );
    assert_eq!(w.status()["state"], "Ready");
}

#[tokio::test]
async fn retention_keeps_the_newest_the_live_the_named_and_the_draining() {
    let w = release_world_with(Options {
        revisions_keep: 1,
        ..Options::default()
    });
    w.settle().await;
    // Four more snapshots, of revisions that are no longer live: 3 and 4 are old and unnamed, 5 is draining, 6 is the newest.
    for (name, number) in [
        ("chat-r3", 3),
        ("chat-r4", 4),
        ("chat-r5", 5),
        ("chat-r6", 6),
    ] {
        w.fake
            .put(REVISIONS, stored_revision(&w, name, number, "sha256:old"));
    }
    let mut status = w.status();
    status["revisions"].as_array_mut().unwrap().push(json!({
        "name": "chat-r5", "digest": "sha256:old", "phase": "Draining", "readyReplicas": 0
    }));
    w.fake.put_status(SERVICES, NS, "chat", status);
    w.pass().await.unwrap();

    assert_eq!(
        revision_names(&w),
        ["chat-r1", "chat-r2", "chat-r5", "chat-r6"],
        "the newest (6), the two live (1, 2: a channel names each) and the draining one (5) stay; 3 and 4 go"
    );
    // A second pass has nothing more to delete.
    w.fake.clear_calls();
    w.pass().await.unwrap();
    assert!(
        w.fake.writes().iter().all(|c| c.method != "DELETE"),
        "{:?}",
        w.fake.writes()
    );
}

#[test]
fn by_default_twenty_are_kept() {
    assert_eq!(Options::default().revisions_keep, 20);
    assert_eq!(aap_controller::REVISIONS_KEEP, 20);
}

#[tokio::test]
async fn a_service_without_a_release_has_no_snapshot_and_is_never_asked_about_them() {
    let w = World::new("chat");
    w.settle().await;
    assert_eq!(revision_names(&w), Vec::<String>::new());
    assert!(
        asked_for(&w, &[REVISIONS]).is_empty(),
        "{:?}",
        asked_for(&w, &[REVISIONS])
    );
}

#[tokio::test]
async fn a_cluster_that_does_not_serve_the_kind_makes_no_snapshot_and_the_service_still_runs() {
    let w = release_world();
    w.fake.absent(&[REVISIONS]);
    w.settle().await;
    assert_eq!(w.status()["state"], "Ready");
    assert_eq!(sorted(w.runtime.ids()), ["chat-r1", "chat-r2"]);
    assert!(snapshot_of(&w, "chat-r1").is_none());
    // The CRDs arrive: the next pass makes them.
    w.fake.absent(&[]);
    w.pass().await.unwrap();
    assert_eq!(revision_names(&w), ["chat-r1", "chat-r2"]);
}

#[tokio::test]
async fn a_refused_create_does_not_stop_the_service() {
    let w = release_world();
    w.fake.fail_path(Some("POST"), "/agentrevisions", 403);
    w.settle().await;
    assert_eq!(w.status()["state"], "Ready");
    assert!(revision_names(&w).is_empty());
}
