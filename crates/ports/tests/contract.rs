//! What the types promise, and that the suites would fail a provider that breaks the promise.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use aap_ports::memory::{MemoryDirectory, MemoryRuntime, MemoryStore};
use aap_ports::testkit::{
    self, RuntimeUnderTest, SENTINEL, sample_spec, sample_spec_with_run_pods,
};
use aap_ports::{
    AgentDirectory, AudienceToken, Capabilities, Classify, CnpgSpec, DeleteOutcome, DeletionPolicy,
    DirectoryEntry, DirectoryError, Endpoint, EnvValue, ErrorClass, IssueReason, OwnerHandle,
    Phase, Role, RuntimeError, RuntimeId, RuntimeProvider, RuntimeSpec, RuntimeStatus, SecretRef,
    StoreError, StoreId, StoreKind, StoreProvisioner, StoreSpec, Surface, VolumeSource, VolumeSpec,
};
use aap_ports::{Mount, NetworkActivity, Peer, ScratchVolume, Selector};
use futures::StreamExt;
use futures::stream::BoxStream;

type Break = Box<dyn Fn(&mut RuntimeSpec)>;

fn id() -> RuntimeId {
    RuntimeId::new("ns", testkit::unique("rt"))
}

// ------------------------------------------------------------- the spec

#[test]
fn the_sample_spec_is_valid() {
    sample_spec(&id()).check().unwrap();
}

#[test]
fn check_names_the_broken_invariant() {
    let base = sample_spec(&id());
    let broken: Vec<(&str, Break)> = vec![
        ("no workload", Box::new(|s| s.workloads.clear())),
        ("selects", Box::new(|s| s.network.selects = "nope".into())),
        ("port", Box::new(|s| s.network.port = 0)),
        (
            "image",
            Box::new(|s| s.workloads[0].container.image.clear()),
        ),
        (
            "mounts",
            Box::new(|s| s.workloads[0].container.mounts[0].volume = "ghost".into()),
        ),
        (
            "file set",
            Box::new(|s| {
                s.workloads[0].volumes[1].source = VolumeSource::Files {
                    file_set: "ghost".into(),
                    mode: 0o444,
                }
            }),
        ),
        (
            "twice",
            Box::new(|s| {
                let again = s.workloads[0].container.env[0].clone();
                s.workloads[0].container.env.push(again);
            }),
        ),
        (
            "empty secret reference",
            Box::new(|s| {
                s.workloads[0].container.env[1].value = EnvValue::Secret(SecretRef::new("", "k"));
            }),
        ),
        (
            "appears twice",
            Box::new(|s| {
                let again = s.workloads[0].clone();
                s.workloads.push(again);
            }),
        ),
    ];
    for (needle, break_it) in broken {
        let mut spec = base.clone();
        break_it(&mut spec);
        let err = spec.check().unwrap_err();
        assert_eq!(err.class(), ErrorClass::Invalid);
        assert!(err.to_string().contains(needle), "{needle}: {err}");
    }
}

/// The sample spec with an activity listener (ANR-1030a) on the selected workload.
fn with_activity() -> RuntimeSpec {
    let mut s = sample_spec(&id());
    s.network.activity = Some(NetworkActivity {
        port: 8081,
        from: Peer {
            namespaces: Some(Selector {
                match_labels: [("kubernetes.io/metadata.name".to_owned(), "ops".to_owned())].into(),
                match_expressions: Vec::new(),
            }),
            pods: Some(Selector {
                match_labels: [("app".to_owned(), "operator".to_owned())].into(),
                match_expressions: Vec::new(),
            }),
            cidr: None,
        },
    });
    let selects = s.network.selects.clone();
    for w in &mut s.workloads {
        if w.name == selects {
            w.container.activity_port = Some(8081);
        }
    }
    s
}

#[test]
fn the_sample_spec_with_activity_is_valid() {
    with_activity().check().unwrap();
}

#[test]
fn check_names_the_broken_invariant_of_the_activity_listener() {
    let broken: Vec<(&str, Break)> = vec![
        (
            "the activity port is 0",
            Box::new(|s| s.network.activity.as_mut().unwrap().port = 0),
        ),
        (
            "is the network port",
            Box::new(|s| {
                let p = s.network.port;
                s.network.activity.as_mut().unwrap().port = p;
                for w in &mut s.workloads {
                    w.container.activity_port = Some(p);
                }
            }),
        ),
        (
            "does not listen on the activity port",
            Box::new(|s| {
                let i = s
                    .workloads
                    .iter()
                    .position(|w| w.name == s.network.selects)
                    .unwrap();
                s.workloads[i].container.activity_port = None;
            }),
        ),
        (
            "does not listen on the activity port",
            Box::new(|s| s.workloads[0].container.activity_port = Some(9999)),
        ),
        (
            "sidecar",
            Box::new(|s| {
                // Even on the right port: only the agent container listens.
                let mut side = s.workloads[0].container.clone();
                side.name = "helper".into();
                s.workloads[0].sidecars.push(side);
            }),
        ),
        (
            "does not select it",
            Box::new(|s| {
                // A workload the Service does not select, of any role (not only a worker), with the right port.
                let mut other = s.workloads[0].clone();
                other.name = "other".into();
                other.role = Role::All;
                s.workloads.push(other);
            }),
        ),
        (
            "no activity listener",
            Box::new(|s| {
                s.network.activity = None;
            }),
        ),
        (
            "names nothing",
            Box::new(|s| s.network.activity.as_mut().unwrap().from = Peer::default()),
        ),
        (
            "empty selector",
            Box::new(|s| {
                s.network.activity.as_mut().unwrap().from.pods = Some(Selector::default());
            }),
        ),
    ];
    for (needle, break_it) in broken {
        let mut spec = with_activity();
        break_it(&mut spec);
        let err = spec.check().unwrap_err();
        assert_eq!(err.class(), ErrorClass::Invalid);
        assert!(err.to_string().contains(needle), "{needle}: {err}");
    }
}

#[test]
fn the_sample_spec_with_run_pods_is_valid() {
    sample_spec_with_run_pods(&id()).check().unwrap();
}

#[test]
fn check_names_the_broken_invariant_of_run_pods() {
    let base = sample_spec_with_run_pods(&id());
    let broken: Vec<(&str, Break)> = vec![
        (
            "runs as an account, and the spec has no run pods",
            Box::new(|s| s.run_pods = None),
        ),
        (
            "and the run pods are for",
            Box::new(|s| s.workloads[0].service_account = Some("another".into())),
        ),
        (
            "no workload runs as it",
            Box::new(|s| {
                // Without the account, the credentials of the account are no volume of the workload either.
                let w = &mut s.workloads[0];
                w.service_account = None;
                w.volumes.retain(|v| v.name != "kube-api-access");
                w.container.mounts.retain(|m| m.volume != "kube-api-access");
            }),
        ),
        (
            "the service account is empty",
            Box::new(|s| s.run_pods.as_mut().unwrap().service_account = " ".into()),
        ),
        (
            "the role is empty",
            Box::new(|s| s.run_pods.as_mut().unwrap().role.clear()),
        ),
        (
            "the priority class is empty",
            Box::new(|s| s.run_pods.as_mut().unwrap().priority_class.clear()),
        ),
        (
            "the memory limit of the quota is empty",
            Box::new(|s| s.run_pods.as_mut().unwrap().quota.limits_memory.clear()),
        ),
        (
            "the quota allows no pod",
            Box::new(|s| s.run_pods.as_mut().unwrap().quota.pods = 0),
        ),
        (
            "the label that marks a pod managed is empty",
            Box::new(|s| s.run_pods.as_mut().unwrap().pods.managed_by.clear()),
        ),
        (
            "the label that carries the run is empty",
            Box::new(|s| s.run_pods.as_mut().unwrap().pods.run_label.clear()),
        ),
        (
            "the work claim is empty",
            Box::new(|s| s.run_pods.as_mut().unwrap().guard.claim.clear()),
        ),
        (
            "the cache claim",
            Box::new(|s| s.run_pods.as_mut().unwrap().guard.cache_claim = Some(" ".into())),
        ),
        (
            "names no claim",
            Box::new(|s| {
                s.workloads[0].volumes[6].source = VolumeSource::ExistingClaim {
                    name: String::new(),
                }
            }),
        ),
        (
            "the guard allows no image",
            Box::new(|s| s.run_pods.as_mut().unwrap().guard.images.clear()),
        ),
        (
            "the guard allows no image, or an empty one",
            Box::new(|s| s.run_pods.as_mut().unwrap().guard.images.push(" ".into())),
        ),
    ];
    for (needle, break_it) in broken {
        let mut spec = base.clone();
        break_it(&mut spec);
        let err = spec.check().unwrap_err();
        assert_eq!(err.class(), ErrorClass::Invalid, "{needle}");
        assert!(err.to_string().contains(needle), "{needle}: {err}");
    }
}

#[test]
fn check_names_the_broken_invariant_of_the_accounts_credentials_and_the_scratch_volumes() {
    let base = sample_spec_with_run_pods(&id());
    // The sample has the credentials mounted by the agent container alone.
    base.check().unwrap();
    let token_mount = || Mount {
        volume: "kube-api-access".to_owned(),
        path: "/var/run/secrets/kubernetes.io/serviceaccount".to_owned(),
        read_only: true,
        sub_path: None,
    };
    let broken: Vec<(&str, Break)> = vec![
        (
            "which only the agent container may hold",
            Box::new(move |s| s.workloads[0].sidecars[0].mounts.push(token_mount())),
        ),
        (
            "runs as none",
            // Another workload with the credentials and no account: the pod would hold the default account's.
            Box::new(|s| {
                let mut w = s.workloads[0].clone();
                w.name = "other".into();
                w.service_account = None;
                s.workloads.push(w);
            }),
        ),
        (
            "has an empty size limit",
            Box::new(|s| {
                s.workloads[0].volumes[4].source = VolumeSource::Scratch(ScratchVolume {
                    in_memory: true,
                    size_limit: Some(" ".into()),
                });
            }),
        ),
    ];
    for (needle, break_it) in broken {
        let mut spec = base.clone();
        break_it(&mut spec);
        let err = spec.check().unwrap_err();
        assert_eq!(err.class(), ErrorClass::Invalid, "{needle}");
        assert!(err.to_string().contains(needle), "{needle}: {err}");
    }
}

#[test]
fn check_names_the_broken_invariant_of_an_audience_token() {
    // AD-063: the token a run's signer presents to the broker is one projected token, for one audience, held by the
    // container that signs and by no other.
    let with_token = || {
        let mut spec = sample_spec_with_run_pods(&id());
        let w = &mut spec.workloads[0];
        w.volumes.push(VolumeSpec {
            name: "run-cert-token".to_owned(),
            source: VolumeSource::AudienceToken(AudienceToken {
                audience: "https://broker.aap.svc".to_owned(),
                expiration_secs: 3600,
            }),
        });
        // The sidecar signs, so it is the container that mounts it.
        w.sidecars[0].mounts.push(Mount {
            volume: "run-cert-token".to_owned(),
            path: "/var/run/secrets/run-cert".to_owned(),
            read_only: true,
            sub_path: None,
        });
        spec
    };
    with_token().check().unwrap();

    fn token_source(s: &mut RuntimeSpec) -> &mut VolumeSource {
        &mut s.workloads[0]
            .volumes
            .iter_mut()
            .find(|v| v.name == "run-cert-token")
            .unwrap()
            .source
    }
    let broken: Vec<(&str, Break)> = vec![
        (
            "mounted by no container, so nothing in it can sign",
            Box::new(|s| {
                s.workloads[0].sidecars[0]
                    .mounts
                    .retain(|m| m.volume != "run-cert-token");
            }),
        ),
        (
            "is the signer's alone, and 2 containers mount it",
            Box::new(|s| {
                let mount = s.workloads[0].sidecars[0]
                    .mounts
                    .iter()
                    .find(|m| m.volume == "run-cert-token")
                    .cloned()
                    .unwrap();
                s.workloads[0].container.mounts.push(mount);
            }),
        ),
        (
            "names no audience, or one with white space",
            Box::new(move |s| {
                if let VolumeSource::AudienceToken(t) = token_source(s) {
                    t.audience = " https://broker.aap.svc".to_owned();
                }
            }),
        ),
        (
            "outside 600 to 86400",
            Box::new(move |s| {
                if let VolumeSource::AudienceToken(t) = token_source(s) {
                    t.expiration_secs = 60;
                }
            }),
        ),
        (
            "is a projected token of the workload's service account, and it runs as none",
            Box::new(|s| {
                // Without the account's own credentials, so that this rule and not theirs is the one that fires.
                s.workloads[0].service_account = None;
                s.workloads[0]
                    .volumes
                    .retain(|v| !matches!(v.source, VolumeSource::AccountToken));
                s.workloads[0]
                    .container
                    .mounts
                    .retain(|m| m.volume != "kube-api-access");
            }),
        ),
    ];
    for (needle, break_it) in broken {
        let mut spec = with_token();
        break_it(&mut spec);
        let err = spec.check().unwrap_err();
        assert_eq!(err.class(), ErrorClass::Invalid, "{needle}");
        assert!(err.to_string().contains(needle), "{needle}: {err}");
    }
}

#[test]
fn a_container_that_never_sets_the_new_flag_serialises_as_before() {
    // `read_only_root_filesystem` is absent when off: the digest of every spec written before the flag existed is what it was.
    let value = serde_json::to_value(sample_spec(&id())).unwrap();
    assert!(
        value["workloads"][0]["container"]
            .get("read_only_root_filesystem")
            .is_none()
    );
    let on = serde_json::to_value(sample_spec_with_run_pods(&id())).unwrap();
    assert_eq!(
        on["workloads"][0]["sidecars"][0]["read_only_root_filesystem"],
        true
    );
}

#[test]
fn a_spec_without_run_pods_is_the_json_it_was_before_they_existed() {
    // The fields are absent, not null: a stored spec and a digest written before run pods read the same, and a spec written before them reads back.
    let spec = sample_spec(&id());
    let value = serde_json::to_value(&spec).unwrap();
    assert!(value.get("run_pods").is_none(), "{value}");
    assert!(value["workloads"][0].get("service_account").is_none());
    assert_eq!(serde_json::from_value::<RuntimeSpec>(value).unwrap(), spec);
    // With them, the fields are there and the spec round-trips.
    let with = sample_spec_with_run_pods(&id());
    let value = serde_json::to_value(&with).unwrap();
    assert!(value.get("run_pods").is_some());
    assert!(value["workloads"][0].get("service_account").is_some());
    assert_eq!(serde_json::from_value::<RuntimeSpec>(value).unwrap(), with);
}

#[test]
fn an_activator_that_names_no_pod_is_refused() {
    let mut spec = sample_spec(&id());
    spec.network.activator = Some(aap_ports::Selector {
        match_labels: Default::default(),
        match_expressions: Vec::new(),
    });
    let err = spec.check().unwrap_err();
    assert!(
        matches!(err, RuntimeError::InvalidSpec(ref what) if what.contains("activator")),
        "{err:?}"
    );
}

#[test]
fn a_front_that_is_not_a_service_name_is_refused_and_the_field_is_absent_when_unset() {
    let mut spec = sample_spec(&id());
    let value = serde_json::to_value(&spec).unwrap();
    assert!(value["network"].get("front").is_none(), "{value}");
    for bad in ["", "Chat", "-a", "a-", "a_b", "0agent", &"a".repeat(64)] {
        spec.network.front = Some(bad.to_owned());
        assert!(
            matches!(spec.check(), Err(RuntimeError::InvalidSpec(ref w)) if w.contains("front")),
            "{bad:?}"
        );
    }
    spec.network.front = Some("chat".to_owned());
    spec.check().unwrap();
    let value = serde_json::to_value(&spec).unwrap();
    assert_eq!(serde_json::from_value::<RuntimeSpec>(value).unwrap(), spec);
}

#[tokio::test]
async fn the_endpoint_of_a_service_name_is_answered_by_the_revision_that_fronts_it() {
    let runtime = MemoryRuntime::new();
    let revision = RuntimeId::new("ns", "chat-r1");
    let mut spec = sample_spec(&revision);
    spec.network.front = Some("chat".to_owned());
    runtime.ensure(&revision, &spec).await.unwrap();
    let url = runtime
        .endpoint(&RuntimeId::new("ns", "chat"), Surface::A2a)
        .await
        .unwrap()
        .url;
    assert_eq!(url, "http://chat.ns.svc:8080/");
    assert!(
        runtime
            .endpoint(&RuntimeId::new("other", "chat"), Surface::A2a)
            .await
            .is_err(),
        "another namespace's name is not this one's"
    );
}

#[test]
fn worker_replicas_counts_the_roles_that_step_runs() {
    use aap_ports::Role;
    let mut spec = sample_spec(&id());
    spec.workloads[0].role = Role::Worker;
    spec.workloads[0].replicas = 4;
    let mut front = spec.workloads[0].clone();
    front.name = "front".into();
    front.role = Role::ControlPlane;
    front.replicas = 2;
    spec.workloads.push(front);
    assert_eq!(spec.worker_replicas(), 4);
}

#[test]
fn a_spec_round_trips_through_json() {
    let spec = sample_spec(&id());
    let json = serde_json::to_string(&spec).unwrap();
    assert_eq!(serde_json::from_str::<RuntimeSpec>(&json).unwrap(), spec);
}

// ----------------------------------------------------------- the errors

#[test]
fn every_error_has_a_class_and_only_the_right_ones_retry() {
    let boxed = || -> aap_ports::BoxError { "x".into() };
    let cases = [
        (
            RuntimeError::InvalidSpec("x".into()).class(),
            ErrorClass::Invalid,
            false,
        ),
        (
            RuntimeError::NotFound(id()).class(),
            ErrorClass::NotFound,
            false,
        ),
        (
            RuntimeError::Unsupported("x").class(),
            ErrorClass::Unsupported,
            false,
        ),
        (
            RuntimeError::Unavailable(boxed()).class(),
            ErrorClass::Transient,
            true,
        ),
        (
            RuntimeError::Conflict("x".into()).class(),
            ErrorClass::Conflict,
            true,
        ),
        (
            RuntimeError::Internal(boxed()).class(),
            ErrorClass::Internal,
            false,
        ),
        (
            StoreError::NotInstalled { what: "x" }.class(),
            ErrorClass::Unsupported,
            false,
        ),
        (
            StoreError::Unavailable(boxed()).class(),
            ErrorClass::Transient,
            true,
        ),
        (
            DirectoryError::NotReady.class(),
            ErrorClass::Transient,
            true,
        ),
    ];
    for (class, expected, retry) in cases {
        assert_eq!(class, expected);
        assert_eq!(class.is_retryable(), retry);
    }
}

// ------------------------------------------- the suites catch a bad provider

/// A provider that writes the name of a Secret into plain text, as a careless one would when it
/// resolves a reference.
#[derive(Clone)]
struct Leaky(MemoryRuntime);

impl RuntimeProvider for Leaky {
    fn name(&self) -> &'static str {
        "leaky"
    }
    fn capabilities(&self) -> Capabilities {
        self.0.capabilities()
    }
    async fn ensure(&self, i: &RuntimeId, s: &RuntimeSpec) -> Result<RuntimeStatus, RuntimeError> {
        self.0.ensure(i, s).await
    }
    async fn suspend(&self, i: &RuntimeId) -> Result<RuntimeStatus, RuntimeError> {
        self.0.suspend(i).await
    }
    async fn delete(
        &self,
        i: &RuntimeId,
        present: aap_ports::DeletionPolicy,
    ) -> Result<DeleteOutcome, RuntimeError> {
        self.0.delete(i, present).await
    }
    async fn status(&self, i: &RuntimeId) -> Result<RuntimeStatus, RuntimeError> {
        self.0.status(i).await
    }
    async fn endpoint(&self, i: &RuntimeId, s: Surface) -> Result<Endpoint, RuntimeError> {
        self.0.endpoint(i, s).await
    }
    fn watch(&self) -> BoxStream<'static, RuntimeId> {
        self.0.watch()
    }
}

impl RuntimeUnderTest for Leaky {
    async fn materialised(&self, _: &RuntimeId) -> Vec<String> {
        vec![format!("MODEL_API_KEY={SENTINEL}-secrets")]
    }
}

#[tokio::test]
#[should_panic(expected = "reached plain text")]
async fn the_suite_fails_a_provider_that_materialises_a_secret() {
    testkit::runtime::no_secret_value_materialises(Leaky(MemoryRuntime::new())).await;
}

/// A provider that never says a change happened.
#[derive(Clone)]
struct Silent(MemoryRuntime);

impl RuntimeProvider for Silent {
    fn name(&self) -> &'static str {
        "silent"
    }
    fn capabilities(&self) -> Capabilities {
        self.0.capabilities()
    }
    async fn ensure(&self, i: &RuntimeId, s: &RuntimeSpec) -> Result<RuntimeStatus, RuntimeError> {
        self.0.ensure(i, s).await
    }
    async fn suspend(&self, i: &RuntimeId) -> Result<RuntimeStatus, RuntimeError> {
        self.0.suspend(i).await
    }
    async fn delete(
        &self,
        i: &RuntimeId,
        present: aap_ports::DeletionPolicy,
    ) -> Result<DeleteOutcome, RuntimeError> {
        self.0.delete(i, present).await
    }
    async fn status(&self, i: &RuntimeId) -> Result<RuntimeStatus, RuntimeError> {
        self.0.status(i).await
    }
    async fn endpoint(&self, i: &RuntimeId, s: Surface) -> Result<Endpoint, RuntimeError> {
        self.0.endpoint(i, s).await
    }
    fn watch(&self) -> BoxStream<'static, RuntimeId> {
        futures::stream::pending().boxed()
    }
}

impl RuntimeUnderTest for Silent {
    async fn materialised(&self, i: &RuntimeId) -> Vec<String> {
        self.0.materialised(i).await
    }
}

#[tokio::test(start_paused = true)]
#[should_panic(expected = "was not reported by watch()")]
async fn the_suite_fails_a_provider_whose_watch_is_silent() {
    testkit::runtime::watch_reports_a_change(Silent(MemoryRuntime::new())).await;
}

// -------------------------------------------------------- memory runtime

#[tokio::test]
async fn a_name_that_is_not_ours_is_an_issue_and_nothing_is_made() {
    let rt = MemoryRuntime::new();
    let id = id();
    rt.set_foreign(&id, true);
    let status = rt.ensure(&id, &sample_spec(&id)).await.unwrap();
    assert!(status.is_name_conflict(), "{status:?}");
    assert_eq!(status.issues[0].reason, IssueReason::NameConflict);
    assert_eq!(status.phase, Phase::Absent);
    assert!(rt.spec(&id).is_none(), "the adoption guard changes nothing");
    rt.set_foreign(&id, false);
    assert!(
        !rt.ensure(&id, &sample_spec(&id))
            .await
            .unwrap()
            .is_name_conflict()
    );
}

#[tokio::test]
async fn a_forced_status_is_what_status_reports() {
    let rt = MemoryRuntime::new();
    let id = id();
    rt.ensure(&id, &sample_spec(&id)).await.unwrap();
    let issue = aap_ports::Issue {
        role: aap_ports::Role::All,
        reason: IssueReason::MissingSecret {
            name: "coder-secrets".into(),
        },
        message: "a Secret is missing".into(),
    };
    rt.force_status(&id, Some((Phase::Provisioning, vec![issue.clone()])));
    let status = rt.status(&id).await.unwrap();
    assert_eq!(
        (status.phase, status.issues),
        (Phase::Provisioning, vec![issue])
    );
    rt.force_status(&id, None);
    assert_eq!(rt.status(&id).await.unwrap().phase, Phase::Ready);
}

#[tokio::test]
async fn an_unreachable_backend_is_a_transient_error_everywhere() {
    let rt = MemoryRuntime::new();
    let id = id();
    rt.set_unavailable(true);
    let spec = sample_spec(&id);
    for err in [
        rt.ensure(&id, &spec).await.unwrap_err(),
        rt.status(&id).await.unwrap_err(),
        rt.delete(&id, aap_ports::DeletionPolicy::Delete)
            .await
            .map(|_| ())
            .unwrap_err(),
    ] {
        assert_eq!(err.class(), ErrorClass::Transient);
    }
}

#[tokio::test]
async fn the_owner_is_kept_and_opaque() {
    let rt = MemoryRuntime::new();
    let id = id();
    let mut spec = sample_spec(&id);
    spec.owner = OwnerHandle::new("whatever the provider understands");
    rt.ensure(&id, &spec).await.unwrap();
    assert_eq!(
        rt.spec(&id).unwrap().owner.token(),
        "whatever the provider understands"
    );
}

// ---------------------------------------------------------- memory store

#[tokio::test]
async fn a_missing_cnpg_api_is_reported_not_swallowed() {
    let store = MemoryStore::new();
    store.set_cnpg_installed(false);
    let spec = StoreSpec {
        owner: OwnerHandle::none(),
        deletion: DeletionPolicy::Retain,
        kind: StoreKind::Cnpg(CnpgSpec {
            instances: 1,
            size: "5Gi".into(),
            storage_class: None,
            ..Default::default()
        }),
    };
    let err = store
        .ensure(&StoreId::new("ns", "coder"), &spec)
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            StoreError::NotInstalled {
                what: "CloudNativePG"
            }
        ),
        "{err}"
    );
    store.set_cnpg_installed(true);
    store.set_cluster_ready(false);
    let status = store
        .ensure(&StoreId::new("ns", "coder"), &spec)
        .await
        .unwrap();
    assert_eq!(status.state, aap_ports::StoreState::ClusterNotReady);
    assert_eq!(status.connection, aap_ports::cnpg_connection("coder"));
    assert_eq!(status.connection, SecretRef::new("coder-db-app", "uri"));
}

// ------------------------------------------------------ memory directory

#[test]
fn an_entry_is_listed_when_a2a_is_on_it_is_not_blocked_and_has_a_card() {
    let base = DirectoryEntry {
        scope: "ns".into(),
        name: "coder".into(),
        title: None,
        description: None,
        tags: Vec::new(),
        audience: Vec::new(),
        agent_card: Some("http://coder.ns.svc:8080/.well-known/agent-card.json".into()),
        a2a_enabled: true,
        blocked: false,
    };
    assert!(base.listed());
    assert!(
        !DirectoryEntry {
            a2a_enabled: false,
            ..base.clone()
        }
        .listed()
    );
    assert!(
        !DirectoryEntry {
            blocked: true,
            ..base.clone()
        }
        .listed()
    );
    assert!(
        !DirectoryEntry {
            agent_card: None,
            ..base
        }
        .listed()
    );
}

#[tokio::test]
async fn a_directory_that_has_not_synced_is_not_an_empty_list() {
    let d = MemoryDirectory::new();
    d.set_ready(false);
    assert!(matches!(d.list().await, Err(DirectoryError::NotReady)));
    assert!(matches!(
        d.get("ns", "x").await,
        Err(DirectoryError::NotReady)
    ));
    d.set_ready(true);
    assert!(d.list().await.unwrap().is_empty());
}
