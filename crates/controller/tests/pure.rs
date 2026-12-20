//! The parts of the controller that touch no API: the status a pass derives, the back-off, the
//! counters and the directory over a reflector's cache.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use aap_api::{
    AgentConfig, AgentService, ConfigStatus, Endpoints, ModelEndpoint, ServiceState, ToolProvider,
};
use aap_controller::derive::{ConfigOutcome, Observed, StoreOutcome, derive};
use aap_controller::{
    Metrics, ReflectorDirectory, RegistryMode, backoff, services_of_endpoint, services_of_provider,
};
use aap_ports::{
    AgentDirectory, DirectoryError, ErrorClass, Issue, IssueReason, Phase, Role, RuntimeStatus,
    StoreState,
};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;
use kube::runtime::{reflector, watcher};
use serde_json::json;

fn at(text: &str) -> Time {
    Time(text.parse().unwrap())
}

fn observed() -> Observed {
    Observed {
        generation: Some(3),
        suspend: false,
        sleep: None,
        wake_timed_out: false,
        sleep_recheck: None,
        a2a_enabled: true,
        registry: RegistryMode::Disabled,
        registry_full: false,
        provider: "memory",
        config: ConfigOutcome::Resolved,
        store: StoreOutcome::Answered(StoreState::SecretReferenced),
        runtime: Some(RuntimeStatus {
            phase: Phase::Ready,
            replicas: 2,
            issues: vec![],
        }),
        config_status: Some(ConfigStatus {
            name: "c".to_owned(),
            observed_generation: Some(1),
            digest: Some("sha256:x".to_owned()),
        }),
        endpoints: Some(Endpoints {
            a2a: Some("http://a/".to_owned()),
            agent_card: Some("http://a/.well-known/agent-card.json".to_owned()),
        }),
        revisions: Vec::new(),
        channels: std::collections::BTreeMap::new(),
        routes: Vec::new(),
    }
}

fn types(status: &aap_api::AgentServiceStatus) -> Vec<(&str, &str, &str)> {
    status
        .conditions
        .iter()
        .map(|c| (c.type_.as_str(), c.status.as_str(), c.reason.as_str()))
        .collect()
}

#[test]
fn a_healthy_service_has_the_five_conditions_of_the_status_table_in_order() {
    let status = derive(&observed(), &[], &at("2026-10-05T10:00:00Z"));
    assert_eq!(status.state, Some(ServiceState::Ready));
    assert_eq!(status.observed_generation, Some(3));
    assert_eq!(
        types(&status),
        [
            ("ConfigResolved", "True", "Resolved"),
            ("StoreReady", "True", "SecretReferenced"),
            ("RuntimeReady", "True", "Ready"),
            ("Listed", "False", "RegistryDisabled"),
            ("Ready", "True", "Reconciled"),
        ]
    );
    assert_eq!(status.runtime.as_ref().unwrap().replicas, 2);
    assert!(
        status
            .conditions
            .iter()
            .all(|c| c.observed_generation == Some(3))
    );
}

#[test]
fn a_condition_keeps_its_transition_time_until_its_status_changes() {
    let t0 = at("2026-10-05T10:00:00Z");
    let t1 = at("2026-10-05T10:05:00Z");
    let first = derive(&observed(), &[], &t0);

    // Same facts, later: nothing moves.
    let again = derive(&observed(), &first.conditions, &t1);
    assert_eq!(again, first);

    // The runtime stops being ready: RuntimeReady and Ready transition, the others do not.
    let mut o = observed();
    o.runtime = Some(RuntimeStatus {
        phase: Phase::Provisioning,
        replicas: 0,
        issues: vec![],
    });
    let later = derive(&o, &first.conditions, &t1);
    let time = |s: &aap_api::AgentServiceStatus, t: &str| {
        s.conditions
            .iter()
            .find(|c| c.type_ == t)
            .unwrap()
            .last_transition_time
            .clone()
    };
    assert_eq!(time(&later, "ConfigResolved"), t0);
    assert_eq!(time(&later, "RuntimeReady"), t1);
    assert_eq!(time(&later, "Ready"), t1);
}

#[test]
fn the_state_follows_the_rule_of_the_reconciliation_section() {
    let case = |change: fn(&mut Observed)| {
        let mut o = observed();
        change(&mut o);
        derive(&o, &[], &at("2026-10-05T10:00:00Z")).state.unwrap()
    };
    use ServiceState::{Blocked, Degraded, Ready, Suspended};
    assert_eq!(case(|_| {}), Ready);
    assert_eq!(
        case(|o| o.config = ConfigOutcome::NotFound { name: "c".into() }),
        Blocked
    );
    assert_eq!(
        case(|o| o.config = ConfigOutcome::Invalid {
            message: "m".into()
        }),
        Blocked
    );
    assert_eq!(
        case(|o| o.config = ConfigOutcome::ReferentMissing {
            message: "m".into()
        }),
        Blocked
    );
    assert_eq!(
        case(|o| o.store = StoreOutcome::Answered(StoreState::ClusterNotReady)),
        Blocked
    );
    assert_eq!(
        case(|o| o.store = StoreOutcome::NotInstalled {
            message: "m".into()
        }),
        Blocked
    );
    assert_eq!(
        case(|o| o.runtime = Some(RuntimeStatus {
            phase: Phase::Ready,
            replicas: 1,
            issues: vec![Issue {
                role: Role::All,
                reason: IssueReason::NameConflict,
                message: "m".into()
            }],
        })),
        Blocked,
        "a conflict blocks even when something of ours runs"
    );
    assert_eq!(
        case(|o| o.runtime = Some(RuntimeStatus {
            phase: Phase::Provisioning,
            replicas: 0,
            issues: vec![]
        })),
        Degraded
    );
    assert_eq!(
        case(|o| o.runtime = Some(RuntimeStatus {
            phase: Phase::Failed,
            replicas: 0,
            issues: vec![]
        })),
        Degraded
    );
    assert_eq!(
        case(|o| {
            o.suspend = true;
            o.runtime = Some(RuntimeStatus {
                phase: Phase::Suspended,
                replicas: 0,
                issues: vec![],
            });
        }),
        Suspended
    );
    // Suspended without having asked for it is not "Suspended is healthy".
    assert_eq!(
        case(|o| o.runtime = Some(RuntimeStatus {
            phase: Phase::Suspended,
            replicas: 0,
            issues: vec![]
        })),
        Degraded
    );
}

#[test]
fn the_ready_reason_is_that_of_the_first_condition_that_is_not_true() {
    let mut o = observed();
    o.config = ConfigOutcome::Invalid {
        message: "bad".into(),
    };
    o.store = StoreOutcome::NotEvaluated;
    o.runtime = Some(RuntimeStatus {
        phase: Phase::Provisioning,
        replicas: 0,
        issues: vec![],
    });
    let status = derive(&o, &[], &at("2026-10-05T10:00:00Z"));
    let ready = status.conditions.last().unwrap();
    assert_eq!(
        (
            ready.status.as_str(),
            ready.reason.as_str(),
            ready.message.as_str()
        ),
        ("False", "ConfigInvalid", "bad")
    );
}

#[test]
fn of_several_issues_the_most_actionable_speaks() {
    let issue = |reason| Issue {
        role: Role::All,
        reason,
        message: "m".into(),
    };
    let mut o = observed();
    o.runtime = Some(RuntimeStatus {
        phase: Phase::Failed,
        replicas: 0,
        issues: vec![
            issue(IssueReason::CrashLoop),
            issue(IssueReason::ImagePull),
            issue(IssueReason::MissingSecret { name: "s".into() }),
        ],
    });
    let status = derive(&o, &[], &at("2026-10-05T10:00:00Z"));
    assert_eq!(
        types(&status)[2],
        ("RuntimeReady", "False", "MissingSecret")
    );
}

#[test]
fn listed_is_decided_when_a_registry_is_served() {
    let reason = |change: fn(&mut Observed)| {
        let mut o = observed();
        o.registry = RegistryMode::Enabled;
        change(&mut o);
        let s = derive(&o, &[], &at("2026-10-05T10:00:00Z"));
        let c = s
            .conditions
            .iter()
            .find(|c| c.type_ == "Listed")
            .unwrap()
            .clone();
        (c.status, c.reason)
    };
    assert_eq!(reason(|_| {}), ("True".into(), "Listed".into()));
    assert_eq!(
        reason(|o| o.a2a_enabled = false),
        ("False".into(), "A2ADisabled".into())
    );
    assert_eq!(
        reason(|o| o.config = ConfigOutcome::NotFound { name: "c".into() }),
        ("False".into(), "ServiceBlocked".into())
    );
    // A full registry lists nothing, and says so on the services it would have listed.
    assert_eq!(
        reason(|o| o.registry_full = true),
        ("False".into(), "RegistryFull".into())
    );
    // A service that is not listable anyway keeps its own, more specific reason.
    assert_eq!(
        reason(|o| {
            o.registry_full = true;
            o.a2a_enabled = false;
        }),
        ("False".into(), "A2ADisabled".into())
    );
    assert_eq!(
        reason(|o| {
            o.registry_full = true;
            o.config = ConfigOutcome::NotFound { name: "c".into() };
        }),
        ("False".into(), "ServiceBlocked".into())
    );
    // `Listed` informs: it never makes a ready agent unready.
    let mut o = observed();
    o.registry = RegistryMode::Enabled;
    o.a2a_enabled = false;
    let s = derive(&o, &[], &at("2026-10-05T10:00:00Z"));
    assert_eq!(s.state, Some(ServiceState::Ready));
    assert_eq!(types(&s)[4], ("Ready", "True", "Reconciled"));
}

#[test]
fn a_missing_secret_is_named_in_the_condition_and_the_providers_words_are_kept() {
    // A Secret's *name* is a reference, not a value; the provider's message never holds the name.
    let mut o = observed();
    o.runtime = Some(RuntimeStatus {
        phase: Phase::Failed,
        replicas: 0,
        issues: vec![Issue {
            role: Role::All,
            reason: IssueReason::MissingSecret {
                name: "coder-secrets".into(),
            },
            message: "CreateContainerConfigError".into(),
        }],
    });
    let status = derive(&o, &[], &at("2026-10-05T10:00:00Z"));
    let message = &status.conditions[2].message;
    assert!(
        message.contains("\"coder-secrets\"") && message.contains("CreateContainerConfigError"),
        "{message}"
    );
}

// ------------------------------------------------------------------ back-off

#[test]
fn the_back_off_is_by_class() {
    let secs = |c, n| backoff(c, n).as_secs();
    assert_eq!(
        (1..=8)
            .map(|n| secs(ErrorClass::Transient, n))
            .collect::<Vec<_>>(),
        [5, 10, 20, 40, 80, 160, 300, 300]
    );
    assert_eq!(secs(ErrorClass::Conflict, 1), 5);
    assert_eq!(secs(ErrorClass::NotFound, 9), 5);
    assert_eq!(
        (1..=7)
            .map(|n| secs(ErrorClass::Internal, n))
            .collect::<Vec<_>>(),
        [30, 60, 120, 240, 480, 600, 600]
    );
    assert_eq!(
        secs(ErrorClass::Invalid, 1),
        600,
        "the same input never succeeds"
    );
    assert_eq!(secs(ErrorClass::Unsupported, 1), 600);
    assert_eq!(
        backoff(ErrorClass::Transient, u32::MAX),
        Duration::from_secs(300),
        "no overflow"
    );
}

// ------------------------------------------------------------------- metrics

#[test]
fn the_counters_render_as_prometheus_text() {
    let m = Metrics::new();
    m.inc(
        "aap_reconcile_total",
        &[("controller", "agentservice"), ("result", "ok")],
    );
    m.inc(
        "aap_reconcile_total",
        &[("controller", "agentservice"), ("result", "ok")],
    );
    m.inc(
        "aap_reconcile_total",
        &[("controller", "agentservice"), ("result", "error")],
    );
    m.inc("aap_runtime_signals_total", &[]);
    m.inc("aap_service_state_changes_total", &[("state", "a\"b\\c")]);
    assert_eq!(
        m.get(
            "aap_reconcile_total",
            &[("controller", "agentservice"), ("result", "ok")]
        ),
        2
    );
    assert_eq!(
        m.get("aap_reconcile_total", &[("controller", "nothing")]),
        0
    );
    let text = m.render();
    assert!(
        text.contains("# TYPE aap_reconcile_total counter\n"),
        "{text}"
    );
    assert!(
        text.contains("aap_reconcile_total{controller=\"agentservice\",result=\"ok\"} 2\n"),
        "{text}"
    );
    assert!(text.contains("aap_runtime_signals_total 1\n"), "{text}");
    assert!(
        text.contains(r#"state="a\"b\\c""#),
        "label values are escaped: {text}"
    );
    assert_eq!(
        text.matches("# TYPE aap_reconcile_total").count(),
        1,
        "one header per series name"
    );
}

#[test]
fn the_gauges_render_as_prometheus_text_and_clear() {
    let m = Metrics::new();
    m.set("aap_leader_lease_transitions", &[], 3);
    m.set("aap_run_pods_quota", &[("state", "used")], 2);
    m.set("aap_run_pods_quota", &[("state", "hard")], 8);
    assert_eq!(m.gauge("aap_leader_lease_transitions", &[]), Some(3));
    let text = m.render();
    assert!(
        text.contains("# TYPE aap_leader_lease_transitions gauge\n"),
        "{text}"
    );
    assert!(text.contains("aap_leader_lease_transitions 3\n"), "{text}");
    assert!(
        text.contains("aap_run_pods_quota{state=\"used\"} 2\n"),
        "{text}"
    );
    assert_eq!(
        text.matches("# TYPE aap_run_pods_quota").count(),
        1,
        "one header per series name, however many labels: {text}"
    );
    m.clear("aap_leader_lease_transitions", &[]);
    assert_eq!(m.gauge("aap_leader_lease_transitions", &[]), None);
    assert!(!m.render().contains("aap_leader_lease_transitions"));
}

// ----------------------------------------------------------------- directory

fn service(ns: &str, name: &str, extra: serde_json::Value) -> AgentService {
    let mut v = json!({
        "apiVersion": "agents.vymalo.com/v1alpha1",
        "kind": "AgentService",
        "metadata": {"name": name, "namespace": ns},
        "spec": {
            "description": format!("{name} does things"),
            "configRef": {"name": "c"},
            "interfaces": {"a2a": {"enabled": true, "bearerTokensSecretRef": {"name": "s", "key": "k"}}},
            "store": {"postgres": {"secretRef": {"name": "db", "key": "uri"}}},
            "registry": {"title": name.to_uppercase(), "tags": ["x"]},
        },
    });
    if let (Some(extra), Some(obj)) = (extra.as_object(), v.as_object_mut()) {
        for (k, e) in extra {
            obj.insert(k.clone(), e.clone());
        }
    }
    serde_json::from_value(v).unwrap()
}

fn ready(card: &str) -> serde_json::Value {
    json!({"status": {"state": "Ready", "endpoints": {"agentCard": card}, "conditions": []}})
}

#[tokio::test]
async fn the_directory_is_not_ready_before_the_first_sync_and_lists_in_order_after() {
    let (reader, mut writer) = reflector::store::<AgentService>();
    let directory = ReflectorDirectory::new(reader);
    assert!(!directory.is_synced());
    assert!(
        matches!(directory.list().await, Err(DirectoryError::NotReady)),
        "never an empty list that looks true"
    );

    writer.apply_watcher_event(&watcher::Event::Init);
    writer.apply_watcher_event(&watcher::Event::InitApply(service(
        "b",
        "zed",
        ready("http://zed/card"),
    )));
    writer.apply_watcher_event(&watcher::Event::InitApply(service(
        "a",
        "beta",
        ready("http://beta/card"),
    )));
    writer.apply_watcher_event(&watcher::Event::InitApply(service("a", "alpha", json!({}))));
    writer.apply_watcher_event(&watcher::Event::InitApply(service(
        "a",
        "gone",
        json!({"metadata": {"name": "gone", "namespace": "a", "deletionTimestamp": "2026-10-05T10:00:00Z"}}),
    )));
    writer.apply_watcher_event(&watcher::Event::InitDone);
    assert!(directory.is_synced());

    let entries = directory.list().await.unwrap();
    let names: Vec<_> = entries
        .iter()
        .map(|e| format!("{}/{}", e.scope, e.name))
        .collect();
    assert_eq!(
        names,
        ["a/alpha", "a/beta", "b/zed"],
        "by scope and name, and not a service being deleted"
    );

    let beta = directory.get("a", "beta").await.unwrap().unwrap();
    assert_eq!(beta.title.as_deref(), Some("BETA"));
    assert_eq!(beta.description.as_deref(), Some("beta does things"));
    assert_eq!(beta.tags, ["x"]);
    assert_eq!(beta.agent_card.as_deref(), Some("http://beta/card"));
    assert!(beta.a2a_enabled && !beta.blocked && beta.listed());

    // A service the controller has not reconciled is blocked: a registry lists nothing unapplied.
    let alpha = directory.get("a", "alpha").await.unwrap().unwrap();
    assert!(alpha.blocked && !alpha.listed());
    assert!(directory.get("a", "nothing").await.unwrap().is_none());
}

#[tokio::test]
async fn the_audience_travels_from_the_service_to_its_entry_as_the_service_states_it() {
    // `spec.access.audience` (AD-028) is copied, not interpreted: absent and `[]` are both empty, and the
    // order and the repeats are the service's own (the registry normalises what it publishes).
    let (reader, mut writer) = reflector::store::<AgentService>();
    let directory = ReflectorDirectory::new(reader);
    writer.apply_watcher_event(&watcher::Event::Init);
    let cases: [(&str, Option<serde_json::Value>, &[&str]); 5] = [
        ("absent", None, &[]),
        ("empty", Some(json!([])), &[]),
        ("star", Some(json!(["*"])), &["*"]),
        (
            "one",
            Some(json!(["agent.use:coder-me"])),
            &["agent.use:coder-me"],
        ),
        (
            "unordered",
            Some(json!(["agent.use:ops", "agent.use:admin", "agent.use:ops"])),
            &["agent.use:ops", "agent.use:admin", "agent.use:ops"],
        ),
    ];
    for (name, audience, _) in &cases {
        let mut svc = serde_json::to_value(service("a", name, ready("http://x/card"))).unwrap();
        if let Some(audience) = audience {
            svc["spec"]["access"] = json!({ "audience": audience });
        }
        let svc: AgentService = serde_json::from_value(svc).unwrap();
        writer.apply_watcher_event(&watcher::Event::InitApply(svc));
    }
    writer.apply_watcher_event(&watcher::Event::InitDone);
    for (name, _, expected) in cases {
        let entry = directory.get("a", name).await.unwrap().unwrap();
        assert_eq!(entry.audience, expected, "{name}");
        assert!(entry.listed(), "{name}: an audience does not gate listing");
    }

    // An edit of the service reaches the entry through the cache.
    let mut edited = serde_json::to_value(service("a", "absent", ready("http://x/card"))).unwrap();
    edited["spec"]["access"] = json!({ "audience": ["agent.use:absent"] });
    writer.apply_watcher_event(&watcher::Event::Apply(
        serde_json::from_value(edited).unwrap(),
    ));
    let entry = directory.get("a", "absent").await.unwrap().unwrap();
    assert_eq!(entry.audience, ["agent.use:absent"]);
}

/// K6b: a directory over several caches (one per namespace watched) is synced only when **every** one of them has
/// listed, and it lists their union in one order.
#[tokio::test]
async fn a_directory_over_several_caches_needs_every_one_and_lists_their_union_in_order() {
    // No cache at all has listed nothing, so it is not synced: never an empty list that looks true.
    assert!(!ReflectorDirectory::from_stores(Vec::new()).is_synced());

    let (first, mut first_writer) = reflector::store::<AgentService>();
    let (second, mut second_writer) = reflector::store::<AgentService>();
    let directory = ReflectorDirectory::from_stores(vec![first, second]);
    assert!(!directory.is_synced());

    first_writer.apply_watcher_event(&watcher::Event::Init);
    first_writer.apply_watcher_event(&watcher::Event::InitApply(service(
        "a",
        "zed",
        ready("http://zed/card"),
    )));
    first_writer.apply_watcher_event(&watcher::Event::InitDone);
    assert!(!directory.is_synced(), "the second cache has not listed");
    assert!(
        matches!(directory.list().await, Err(DirectoryError::NotReady)),
        "one cache that has not listed is the whole directory not ready"
    );

    second_writer.apply_watcher_event(&watcher::Event::Init);
    second_writer.apply_watcher_event(&watcher::Event::InitApply(service(
        "b",
        "alpha",
        ready("http://alpha/card"),
    )));
    second_writer.apply_watcher_event(&watcher::Event::InitDone);
    assert!(directory.is_synced());
    let names: Vec<_> = directory
        .list()
        .await
        .unwrap()
        .iter()
        .map(|e| format!("{}/{}", e.scope, e.name))
        .collect();
    assert_eq!(names, ["a/zed", "b/alpha"], "the union, by scope and name");
    assert!(directory.get("b", "alpha").await.unwrap().is_some());
    assert!(
        directory.get("a", "alpha").await.unwrap().is_none(),
        "an entry of one cache is not found in the other"
    );

    // An entry that is going — a deletion timestamp, its finalizer still running — is listed by no cache: the filter
    // is the directory's, whichever cache the entry came from.
    second_writer.apply_watcher_event(&watcher::Event::Apply(service(
        "b",
        "going",
        json!({
            "metadata": {
                "name": "going",
                "namespace": "b",
                "deletionTimestamp": "2026-11-18T00:00:00Z",
            },
            "status": {"state": "Ready", "endpoints": {"agentCard": "http://going/card"}, "conditions": []},
        }),
    )));
    let names: Vec<_> = directory
        .list()
        .await
        .unwrap()
        .iter()
        .map(|e| format!("{}/{}", e.scope, e.name))
        .collect();
    assert_eq!(
        names,
        ["a/zed", "b/alpha"],
        "an entry being deleted is not listed, from whichever cache it came"
    );
    // And the same in the other cache: the filter is the union's, not one store's.
    first_writer.apply_watcher_event(&watcher::Event::Apply(service(
        "a",
        "going",
        json!({
            "metadata": {
                "name": "going",
                "namespace": "a",
                "deletionTimestamp": "2026-11-18T00:00:00Z",
            },
            "status": {"state": "Ready", "endpoints": {"agentCard": "http://going/card"}, "conditions": []},
        }),
    )));
    let names: Vec<_> = directory
        .list()
        .await
        .unwrap()
        .iter()
        .map(|e| format!("{}/{}", e.scope, e.name))
        .collect();
    assert_eq!(
        names,
        ["a/zed", "b/alpha"],
        "an entry being deleted in the first cache is not listed either"
    );
}

#[tokio::test]
async fn the_directory_follows_the_cache() {
    let (reader, mut writer) = reflector::store::<AgentService>();
    let directory = ReflectorDirectory::new(reader);
    writer.apply_watcher_event(&watcher::Event::Init);
    writer.apply_watcher_event(&watcher::Event::InitDone);
    assert!(directory.list().await.unwrap().is_empty());

    writer.apply_watcher_event(&watcher::Event::Apply(service(
        "a",
        "x",
        ready("http://x/card"),
    )));
    assert_eq!(directory.list().await.unwrap().len(), 1);
    let blocked = json!({"status": {"state": "Blocked", "conditions": []}});
    writer.apply_watcher_event(&watcher::Event::Apply(service("a", "x", blocked)));
    assert!(directory.get("a", "x").await.unwrap().unwrap().blocked);
    writer.apply_watcher_event(&watcher::Event::Delete(service("a", "x", json!({}))));
    assert!(directory.list().await.unwrap().is_empty());
}

#[test]
fn a_finalizer_patch_that_loses_its_race_is_a_conflict_not_bad_input() {
    use aap_controller::Error;
    use aap_ports::Classify;
    use kube::runtime::finalizer;

    let status = |code: u16| {
        kube::Error::Api(Box::new(
            kube::core::Status::failure("x", "Invalid").with_code(code),
        ))
    };
    let add = |code| Error::Finalizer(Box::new(finalizer::Error::AddFinalizer(status(code))));
    let remove = |code| Error::Finalizer(Box::new(finalizer::Error::RemoveFinalizer(status(code))));
    // The `test` operation of the patch failed: somebody changed the finalizers first.
    assert_eq!(add(422).class(), ErrorClass::Conflict);
    assert_eq!(remove(422).class(), ErrorClass::Conflict);
    assert_eq!(add(409).class(), ErrorClass::Conflict);
    // The rest of the classes stand.
    assert_eq!(add(503).class(), ErrorClass::Transient);
    assert_eq!(add(403).class(), ErrorClass::Internal);
    // A 422 of the status patch is the operator's own bug: it is not a race.
    assert_eq!(Error::Kube(status(422)).class(), ErrorClass::Invalid);
}

// ------------------------------------------------------- which services a referent concerns

fn linked_service(ns: &str, name: &str, config: &str) -> AgentService {
    let mut s = service(ns, name, json!({}));
    s.spec.config_ref.name = config.to_owned();
    s
}

/// A config in `ns` with the references given; nothing else is needed to map a referent.
fn config_with(ns: &str, name: &str, endpoint: Option<&str>, providers: &[&str]) -> AgentConfig {
    let model = match endpoint {
        Some(e) => json!({"model": "m", "endpointRef": {"name": e}}),
        None => json!({"model": "m", "baseUrl": {"value": "https://x.example.invalid/v1"},
                       "apiKeySecretRef": {"name": "s", "key": "K"}}),
    };
    let servers: serde_json::Map<String, serde_json::Value> = providers
        .iter()
        .map(|p| ((*p).to_owned(), json!({"providerRef": {"name": p}})))
        .collect();
    serde_json::from_value(json!({
        "apiVersion": "agents.vymalo.com/v1alpha1", "kind": "AgentConfig",
        "metadata": {"name": name, "namespace": ns},
        "spec": {
            "harness": {"type": "adam-rs", "adam": {"binary": "adam-agent", "agent": {"folder": {"files": {}}}}},
            "model": model,
            "tools": {"mcpServers": servers},
            "environment": {},
        },
    }))
    .unwrap()
}

fn endpoint(ns: Option<&str>, name: &str) -> ModelEndpoint {
    let mut meta = json!({"name": name});
    if let Some(ns) = ns {
        meta["namespace"] = json!(ns);
    }
    serde_json::from_value(json!({
        "apiVersion": "agents.vymalo.com/v1alpha1", "kind": "ModelEndpoint", "metadata": meta,
        "spec": {"title": "t", "baseUrl": {"value": "https://x.example.invalid/v1"},
                 "apiKeySecretRef": {"name": "s", "key": "K"}},
    }))
    .unwrap()
}

fn provider(ns: Option<&str>, name: &str) -> ToolProvider {
    let mut meta = json!({"name": name});
    if let Some(ns) = ns {
        meta["namespace"] = json!(ns);
    }
    serde_json::from_value(json!({
        "apiVersion": "agents.vymalo.com/v1alpha1", "kind": "ToolProvider", "metadata": meta,
        "spec": {"title": "t", "mcp": {"url": "https://x.example.invalid/mcp"}},
    }))
    .unwrap()
}

#[test]
fn a_referent_maps_to_the_services_whose_config_references_it_and_to_no_other() {
    let (services, mut sw) = reflector::store::<AgentService>();
    let (configs, mut cw) = reflector::store::<AgentConfig>();
    sw.apply_watcher_event(&watcher::Event::Init);
    cw.apply_watcher_event(&watcher::Event::Init);
    // Namespace `a`: c1 references the endpoint e1 and the provider p1, c2 only the endpoint e1, c3 and c4
    // nothing (c4 has a provider of another name). Namespace `b` has a c1 of its own that references e1,
    // and a c9 that exists nowhere else: a service of `a` that names c9 has no config, and must not be
    // mapped through the one of `b`.
    for c in [
        config_with("a", "c1", Some("e1"), &["p1"]),
        config_with("a", "c2", Some("e1"), &[]),
        config_with("a", "c3", None, &[]),
        config_with("a", "c4", None, &["p9"]),
        config_with("b", "c1", Some("e1"), &["p1"]),
        config_with("b", "c9", Some("e1"), &["p1"]),
    ] {
        cw.apply_watcher_event(&watcher::Event::InitApply(c));
    }
    for s in [
        linked_service("a", "s1", "c1"),
        linked_service("a", "s2", "c1"),
        linked_service("a", "s3", "c2"),
        linked_service("a", "s4", "c3"),
        linked_service("a", "s5", "c4"),
        linked_service("a", "s6", "no-such-config"),
        linked_service("a", "s7", "c9"),
        linked_service("b", "sb", "c1"),
        // A service of `b` that names c2, which is `a`'s config: `b` has none of that name.
        linked_service("b", "sb2", "c2"),
    ] {
        sw.apply_watcher_event(&watcher::Event::InitApply(s));
    }
    sw.apply_watcher_event(&watcher::Event::InitDone);
    cw.apply_watcher_event(&watcher::Event::InitDone);

    let names = |found: Vec<kube::runtime::reflector::ObjectRef<AgentService>>| {
        let mut v: Vec<String> = found
            .iter()
            .map(|r| format!("{}/{}", r.namespace.clone().unwrap_or_default(), r.name))
            .collect();
        v.sort();
        v
    };

    // e1 of `a`: the services of c1 and c2 in `a`, not `b`'s, whatever else their config holds.
    assert_eq!(
        names(services_of_endpoint(
            &services,
            &configs,
            &endpoint(Some("a"), "e1")
        )),
        ["a/s1", "a/s2", "a/s3"]
    );
    assert_eq!(
        names(services_of_endpoint(
            &services,
            &configs,
            &endpoint(Some("b"), "e1")
        )),
        ["b/sb"]
    );
    // p1 of `a`: c1's services only. It is not an endpoint, and an endpoint of that name is not a provider.
    assert_eq!(
        names(services_of_provider(
            &services,
            &configs,
            &provider(Some("a"), "p1")
        )),
        ["a/s1", "a/s2"]
    );
    assert_eq!(
        names(services_of_provider(
            &services,
            &configs,
            &provider(Some("a"), "e1")
        )),
        Vec::<String>::new()
    );
    assert_eq!(
        names(services_of_endpoint(
            &services,
            &configs,
            &endpoint(Some("a"), "p1")
        )),
        Vec::<String>::new()
    );
    // Nobody references these, and an object with no namespace belongs to nobody.
    assert!(services_of_endpoint(&services, &configs, &endpoint(Some("a"), "unused")).is_empty());
    assert!(services_of_provider(&services, &configs, &provider(Some("a"), "unused")).is_empty());
    assert!(services_of_endpoint(&services, &configs, &endpoint(None, "e1")).is_empty());
    assert!(services_of_provider(&services, &configs, &provider(None, "p1")).is_empty());
}

#[test]
fn a_missing_referent_says_so_and_an_invalid_config_says_invalid() {
    // ANR-1159: the words are the same, the reason is not, so a client can tell "wait" (the operator looks again soon and
    // the service unblocks by itself) from "refused" (waiting will not fix it).
    let status = |config| {
        let mut o = observed();
        o.config = config;
        derive(&o, &[], &at("2026-10-05T10:00:00Z"))
    };
    let invalid = status(ConfigOutcome::Invalid {
        message: "ModelEndpoint \"gateway\" was not found".into(),
    });
    let missing = status(ConfigOutcome::ReferentMissing {
        message: "ModelEndpoint \"gateway\" was not found".into(),
    });
    assert_eq!(invalid.conditions[0].reason, "ConfigInvalid");
    assert_eq!(missing.conditions[0].reason, "ConfigReferentMissing");
    assert_eq!(invalid.conditions[0].status, "False");
    assert_eq!(missing.conditions[0].status, "False");
    assert_eq!(
        invalid.conditions[0].message, missing.conditions[0].message,
        "a person reads the same words either way"
    );
    assert_ne!(missing, invalid);
}

#[test]
fn a_runtime_the_idle_loop_scaled_to_zero_is_sleeping_not_suspended() {
    let now = at("2026-10-05T10:00:00Z");
    let mut sleeping = observed();
    sleeping.runtime = Some(RuntimeStatus {
        phase: Phase::Suspended,
        replicas: 0,
        issues: vec![],
    });
    sleeping.sleep = Some(asleep());
    let status = derive(&sleeping, &[], &now);
    assert_eq!(
        status.runtime.as_ref().unwrap().phase,
        aap_api::RuntimePhase::Sleeping
    );
    assert!(
        types(&status).contains(&("Ready", "False", "Sleeping")),
        "{:?}",
        types(&status)
    );

    // A person's suspend stays a Suspended, with its own reason.
    let mut suspended = sleeping.clone();
    suspended.sleep = None;
    suspended.suspend = true;
    let status = derive(&suspended, &[], &now);
    assert_eq!(
        status.runtime.as_ref().unwrap().phase,
        aap_api::RuntimePhase::Suspended
    );
    assert!(types(&status).contains(&("Ready", "False", "Suspended")));
}

fn asleep() -> aap_api::SleepStatus {
    aap_api::SleepStatus {
        since: at("2026-10-05T09:00:00Z"),
        next_due_at: None,
        wake_at_seen: None,
        waking: None,
    }
}

fn waking() -> aap_api::SleepStatus {
    aap_api::SleepStatus {
        waking: Some(aap_api::WakingStatus {
            since: at("2026-10-05T10:00:00Z"),
            cause: aap_api::WakeCause::Request,
        }),
        ..asleep()
    }
}

fn runtime_in(phase: Phase) -> Option<RuntimeStatus> {
    Some(RuntimeStatus {
        phase,
        replicas: 0,
        issues: vec![],
    })
}

#[test]
fn a_woken_runtime_that_is_not_ready_is_waking_and_a_late_one_says_so() {
    let now = at("2026-10-05T10:00:30Z");
    for phase in [Phase::Provisioning, Phase::Suspended] {
        let mut o = observed();
        o.runtime = runtime_in(phase);
        o.sleep = Some(waking());
        let status = derive(&o, &[], &now);
        assert_eq!(
            status.runtime.as_ref().unwrap().phase,
            aap_api::RuntimePhase::Waking
        );
        assert!(
            types(&status).contains(&("Ready", "False", "Waking")),
            "{:?}",
            types(&status)
        );
        assert_eq!(status.state, Some(aap_api::ServiceState::Degraded));
        assert_eq!(
            status.sleep,
            Some(waking()),
            "the record is written as it is"
        );

        o.wake_timed_out = true;
        let status = derive(&o, &[], &now);
        assert!(types(&status).contains(&("Ready", "False", "WakeTimedOut")));
        assert_eq!(
            status.runtime.as_ref().unwrap().phase,
            aap_api::RuntimePhase::Waking
        );
    }
}

#[test]
fn a_sleeping_record_is_sleeping_only_while_the_workload_is_at_zero() {
    let now = at("2026-10-05T10:00:30Z");
    let mut o = observed();
    o.sleep = Some(asleep());
    o.runtime = runtime_in(Phase::Suspended);
    assert_eq!(
        derive(&o, &[], &now).state,
        Some(aap_api::ServiceState::Suspended)
    );
    // A Ready runtime with a waking record is over: the reconcile removes the record, derive reports Ready.
    let mut o = observed();
    o.sleep = None;
    assert_eq!(derive(&o, &[], &now).sleep, None);
    assert_eq!(
        derive(&o, &[], &now).state,
        Some(aap_api::ServiceState::Ready)
    );
}

#[test]
fn the_sleep_record_round_trips_in_the_status_with_its_camel_case_names() {
    let mut o = observed();
    o.sleep = Some(waking());
    let status = derive(&o, &[], &at("2026-10-05T10:00:30Z"));
    let json = serde_json::to_value(&status).unwrap();
    assert_eq!(json["sleep"]["waking"]["cause"], "Request");
    assert!(json["sleep"]["since"].is_string());
    let back: aap_api::AgentServiceStatus = serde_json::from_value(json).unwrap();
    assert_eq!(back, status);
    // None is no field at all: an awake agent's status is what it always was.
    o.sleep = None;
    let json = serde_json::to_value(derive(&o, &[], &at("2026-10-05T10:00:30Z"))).unwrap();
    assert!(json.get("sleep").is_none());
}
