//! Conformance suites for the traits, in the style of adam-rs's `adam-store-testkit`: every
//! implementation runs the same cases, so "passes the testkit" means "behaves like every other
//! one".
//!
//! ```ignore
//! async fn make() -> Option<MyProvider> {
//!     // None skips the suite; with AAP_TEST_REQUIRE_BACKEND=1 it fails instead
//!     let backend = aap_ports::testkit::backend("MY_BACKEND_URL")?;
//!     Some(MyProvider::connect(&backend).await)
//! }
//! aap_ports::runtime_provider_conformance!(make);
//! ```
//!
//! The macros expand to `#[tokio::test]` functions, so the crate that uses them needs `tokio` with
//! `macros` and `rt` as a dev-dependency. Cases name everything with a fresh id, so they run in
//! parallel against one backend and need no cleanup between them.

// A conformance suite is test code: a failed unwrap is a failed assertion.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::missing_panics_doc)]

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::{
    Classify, Container, DeletionPolicy, DirectoryEntry, EgressProxy, EnvVar, ErrorClass, FileSet,
    FsGroupChangePolicy, Mount, Network, OwnerHandle, Peer, PersistentVolume, Phase, Probe,
    ProbeAction, Probes, Resources, Role, RunPodGuard, RunPodLabels, RunPodNetwork, RunPodQuota,
    RunPods, RuntimeId, RuntimeProvider, RuntimeSpec, ScratchVolume, SecretRef, Security, Selector,
    Sharing, StoreId, StoreProvisioner, VolumeSource, VolumeSpec, Workload,
};

/// The environment variable that turns a skipped suite into a failure (CI sets it).
pub const REQUIRE_BACKEND_VAR: &str = "AAP_TEST_REQUIRE_BACKEND";

/// A string no spec may let reach plain text: the cases put it in the names of Secrets.
pub const SENTINEL: &str = "aap-sentinel-never-a-value-8f3c1d";

/// Report a skipped suite: a note on stderr, or a panic when [`REQUIRE_BACKEND_VAR`] is `1` or
/// `true`.
///
/// # Panics
///
/// When skipping is forbidden.
pub fn skipped(reason: &str) {
    let forbidden = matches!(
        std::env::var(REQUIRE_BACKEND_VAR).as_deref(),
        Ok("1" | "true")
    );
    assert!(
        !forbidden,
        "test would be skipped ({reason}) but {REQUIRE_BACKEND_VAR}=1 forbids skipping"
    );
    eprintln!("skipped: {reason}");
}

/// The value of an environment variable that names a backend, or `None` (and a skip note, or a
/// panic under [`REQUIRE_BACKEND_VAR`]).
pub fn backend(var: &str) -> Option<String> {
    match std::env::var(var) {
        Ok(v) if !v.is_empty() => Some(v),
        _ => {
            skipped(&format!("{var} is not set"));
            None
        }
    }
}

/// A name no other case, process or run uses.
pub fn unique(prefix: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    // DNS-label safe and short: a Kubernetes name is at most 63 characters.
    format!("{prefix}-{:x}{nanos:x}{n:x}", std::process::id())
}

/// A [`RuntimeProvider`] the suite can inspect.
pub trait RuntimeUnderTest: RuntimeProvider + 'static {
    /// Every plain-text value the provider wrote to its backend for `id`: literal variables,
    /// commands, file contents, names, labels, annotations. A secret *reference* (the name and key
    /// of a Secret) is how a secret travels and is not plain text; a value read from a Secret is.
    /// The case "no secret value materialises" fails when the sentinel is in the result.
    fn materialised(&self, id: &RuntimeId) -> impl Future<Output = Vec<String>> + Send;
}

/// A [`StoreProvisioner`](crate::StoreProvisioner) the suite can inspect.
pub trait StoreUnderTest: StoreProvisioner + 'static {
    /// Every plain-text value written to the backend for `id`, as for [`RuntimeUnderTest`].
    fn materialised(&self, id: &StoreId) -> impl Future<Output = Vec<String>> + Send;
}

/// An [`AgentDirectory`](crate::AgentDirectory) the suite can feed: the source of its entries.
pub trait DirectoryUnderTest: crate::AgentDirectory + 'static {
    /// Add or replace an entry in the source the directory reads.
    fn put(&self, entry: DirectoryEntry) -> impl Future<Output = ()> + Send;
    /// Remove an entry from the source.
    fn remove(&self, scope: &str, name: &str) -> impl Future<Output = ()> + Send;
}

/// An [`ActivitySource`](crate::ActivitySource) the suite can script: what each service reports, and whether
/// it can be reached.
pub trait ActivityUnderTest: crate::ActivitySource + 'static {
    /// From now on `id` reports `activity` and is reachable.
    fn set(&self, id: &RuntimeId, activity: crate::Activity) -> impl Future<Output = ()> + Send;
    /// From now on `id` cannot be reached (until the next `set`).
    fn break_source(&self, id: &RuntimeId) -> impl Future<Output = ()> + Send;
}

/// A [`RevisionActivity`](crate::RevisionActivity) the suite can script: what each revision answers, and whether it
/// can be reached.
pub trait RevisionActivityUnderTest: crate::RevisionActivity + 'static {
    /// From now on `revision` answers `drain` and is reachable.
    fn set(&self, revision: &RuntimeId, drain: crate::Drain) -> impl Future<Output = ()> + Send;
    /// From now on `revision` cannot be reached (until the next `set`).
    fn break_source(&self, revision: &RuntimeId) -> impl Future<Output = ()> + Send;
}

/// How an object that is not the dashboard's came to be (AD-031): the two ways §60a names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Foreign {
    /// Applied by something else: it does not carry the dashboard's label (`kubectl`, Flux, Argo CD
    /// before it tracks).
    Unlabelled,
    /// Tracked by Argo CD: it carries the Argo CD tracking annotation, and the dashboard's label as well
    /// (an agent defined in both places, or adopted and not yet released by Argo).
    ArgoTracked,
}

/// An event as the cases plant it in a backend: raw, as a cluster writes one, so that the suite can show what the port does
/// with a message that is too long or holds control characters.
#[derive(Clone, Debug)]
pub struct EventSeed {
    /// The kind of the object it is about (`AgentService`, `Deployment`, `Pod`).
    pub object_kind: String,
    /// The object's name. **A name the backend attributes to the agent**: the agent's own name is one for every backend
    /// (its service, its config and its workload are named so).
    pub object_name: String,
    /// `Normal` or `Warning`.
    pub event_type: String,
    /// The reason.
    pub reason: String,
    /// The message, as written.
    pub message: String,
    /// How many times.
    pub count: u32,
    /// `YYYY-MM-DDTHH:MM:SSZ`.
    pub first_seen: String,
    /// `YYYY-MM-DDTHH:MM:SSZ`.
    pub last_seen: String,
    /// The `uid` the event names for its object (`involvedObject.uid`), or none.
    pub object_uid: Option<String>,
}

/// An [`AgentObjects`](crate::AgentObjects) the suite can set up and inspect: what the cases need of
/// a backend that the port itself does not offer (the dashboard writes no foreign object, no status and
/// no ExternalSecret, and reads no Secret).
pub trait ObjectsUnderTest: crate::AgentObjects + 'static {
    /// Put an object in the backend that the dashboard does not own, as `how` says. A Kubernetes backend
    /// applies it with another field manager. **An object of that kind and name that is there is taken over
    /// by it** (the cases use that to make an agent whose two objects have two owners).
    fn seed_foreign(
        &self,
        kind: crate::Kind,
        name: &str,
        spec: serde_json::Value,
        how: Foreign,
    ) -> impl Future<Output = ()> + Send;

    /// What a create of an agent that failed between its two writes leaves behind: an `AgentConfig` named
    /// `name`, with `spec`, owned by the dashboard (its label, no tracking annotation), and no
    /// `AgentService`. A Kubernetes backend applies it with the dashboard's field manager.
    fn seed_orphan_config(
        &self,
        name: &str,
        spec: serde_json::Value,
    ) -> impl Future<Output = ()> + Send;

    /// The operator's finalizer is on the `AgentService` `name`: a delete of it leaves it terminating
    /// ([`Stored::deleting`](crate::Stored::deleting)) until [`run_finalizer`](Self::run_finalizer). A Kubernetes backend
    /// adds `agents.vymalo.com/runtime` to `metadata.finalizers` with another field manager.
    fn seed_finalizer(&self, name: &str) -> impl Future<Output = ()> + Send;

    /// The service `name` is being deleted by somebody other than the port, `kubectl delete` for one: it has the
    /// operator's finalizer (put on if it has none) and is terminating.
    fn seed_terminating(&self, name: &str) -> impl Future<Output = ()> + Send;

    /// The operator's finalizer on the service `name` has run: the finalizer is gone, and a service that was being
    /// deleted goes with it. Nothing else is touched, **the config is left**.
    fn run_finalizer(&self, name: &str) -> impl Future<Output = ()> + Send;

    /// Write `status` as the operator would.
    fn set_status(
        &self,
        kind: crate::Kind,
        name: &str,
        status: serde_json::Value,
    ) -> impl Future<Output = ()> + Send;

    /// Make `key` of the Secret `secret` offered: an ExternalSecret `external_secret` with the offer
    /// label and that key in its `data`.
    fn offer(
        &self,
        secret: &str,
        key: &str,
        external_secret: &str,
    ) -> impl Future<Output = ()> + Send;

    /// An ExternalSecret that carries the offer label and fetches with `dataFrom`: `secret` is offered, and none of
    /// its keys is listed.
    fn offer_any_key(&self, secret: &str, external_secret: &str)
    -> impl Future<Output = ()> + Send;

    /// An ExternalSecret that makes the key and does **not** carry the offer label.
    fn decline(
        &self,
        secret: &str,
        key: &str,
        external_secret: &str,
    ) -> impl Future<Output = ()> + Send;

    /// A Secret that holds `value` under `key`. The port has no right to read it, and the case "no read
    /// carries a secret value" fails when a value reaches an answer.
    fn plant_secret_value(
        &self,
        secret: &str,
        key: &str,
        value: &str,
    ) -> impl Future<Output = ()> + Send;

    /// An event about an object of the agent `agent` (see [`EventSeed::object_name`]).
    fn seed_event(&self, agent: &str, event: &EventSeed) -> impl Future<Output = ()> + Send;

    /// The same backend, made unreachable, or `None` when this one cannot be (the case is then
    /// skipped).
    fn unreachable(&self) -> impl Future<Output = Option<Self>> + Send
    where
        Self: Sized,
    {
        async { None }
    }

    /// A `spec` of `kind` that the backend refuses as invalid, and a text the refused field's path
    /// contains. The default is a `spec` that is not an object, which every backend refuses, at the path
    /// `spec`; a backend with rules of its own (the CEL of the CRDs) gives one that breaks one of them.
    fn refused_spec(&self, _kind: crate::Kind) -> Option<(serde_json::Value, String)> {
        Some((
            serde_json::Value::String("a spec is an object".to_owned()),
            "spec".to_owned(),
        ))
    }
}

/// An [`Authenticator`](crate::Authenticator) the suite can give people tokens to.
pub trait AuthenticatorUnderTest: crate::Authenticator + 'static {
    /// A token that the authenticator accepts and that belongs to `subject`, who holds `permissions`
    /// (the values of the roles claim). A different token every time.
    fn issue(&self, subject: &str, permissions: &[&str]) -> impl Future<Output = String> + Send;

    /// An authenticator of the same kind that cannot fetch the keys it verifies with, and a token it
    /// would have to verify with them. `None` when this one cannot be made so (the case is then skipped).
    fn without_keys(&self) -> impl Future<Output = Option<(Self, String)>> + Send
    where
        Self: Sized,
    {
        async { None }
    }
}

/// A [`LeaderElection`](crate::LeaderElection) the suite can run more than one candidate of (K7a).
///
/// [`candidate`](Self::candidate) has the name of [`LeaderElection::candidate`], which takes no argument: with
/// both traits in scope, write `LeaderElectionUnderTest::candidate(&election, "b")`.
pub trait LeaderElectionUnderTest: crate::LeaderElection + Clone + 'static {
    /// Another candidate of **the same** election, named `id`: the second replica of the operator.
    fn candidate(&self, id: &str) -> Self;

    /// A second election of the same backend, under another name: the operator of another deployment.
    fn another(&self) -> Self;

    /// Who holds the election now, by candidate name; `None` when nobody does.
    fn holder(&self) -> impl Future<Output = Option<String>> + Send;

    /// This candidate is gone (its process was killed): its lease is left as it is, and nobody renews it. A
    /// campaign that is running must step down.
    fn kill(&self) -> impl Future<Output = ()> + Send;
}

/// A resolved-looking spec that uses every kind of thing a provider must handle: a workload with a
/// sidecar, literal and secret variables, a pod-name variable, a per-replica volume `work`, a file
/// set mounted read-only, a secret file, probes and resources. Secret names carry [`SENTINEL`].
pub fn sample_spec(id: &RuntimeId) -> RuntimeSpec {
    let name = id.name().to_owned();
    let mut files = BTreeMap::new();
    files.insert(
        "instructions.md".to_owned(),
        "Your name is Sample.\n".to_owned(),
    );
    files.insert("skills/review/SKILL.md".to_owned(), "# Review\n".to_owned());
    let probe = |path: &str, period| Probe {
        action: ProbeAction::Http {
            path: path.to_owned(),
        },
        period_secs: period,
        timeout_secs: Some(3),
        failure_threshold: Some(4),
    };
    let mut requests = BTreeMap::new();
    requests.insert("cpu".to_owned(), "100m".to_owned());
    requests.insert("memory".to_owned(), "256Mi".to_owned());
    let mut limits = BTreeMap::new();
    limits.insert("memory".to_owned(), "512Mi".to_owned());
    RuntimeSpec {
        owner: OwnerHandle::new("sample-owner"),
        deletion: DeletionPolicy::Retain,
        digest: "sha256:0000000000000000000000000000000000000000000000000000000000000000"
            .to_owned(),
        suspend: false,
        workloads: vec![Workload {
            name: name.clone(),
            role: Role::All,
            replicas: 2,
            stable_identity: true,
            container: Container {
                name: "agent".to_owned(),
                image: "registry.example/agent:sha-0000000".to_owned(),
                command: vec!["tini".to_owned(), "--".to_owned(), "adam-agent".to_owned()],
                args: Vec::new(),
                env: vec![
                    EnvVar::literal("LISTEN_ADDR", "0.0.0.0:8080"),
                    EnvVar::secret(
                        "MODEL_API_KEY",
                        SecretRef::new(format!("{SENTINEL}-secrets"), "MODEL_API_KEY"),
                    ),
                    EnvVar {
                        name: "WORKER_ID".to_owned(),
                        value: crate::EnvValue::PodName,
                    },
                ],
                port: Some(8080),
                mounts: vec![
                    Mount {
                        volume: "work".to_owned(),
                        path: "/work".to_owned(),
                        read_only: false,
                        sub_path: None,
                    },
                    Mount {
                        volume: "folder".to_owned(),
                        path: "/etc/adam/agent".to_owned(),
                        read_only: true,
                        sub_path: None,
                    },
                    Mount {
                        volume: "key".to_owned(),
                        path: "/var/run/secrets/key".to_owned(),
                        read_only: true,
                        sub_path: None,
                    },
                ],
                probes: Probes {
                    startup: Some(probe("/healthz", 3)),
                    liveness: Some(probe("/healthz", 15)),
                    readiness: Some(probe("/healthz", 5)),
                },
                resources: Resources { requests, limits },
                read_only_root_filesystem: false,
                activity_port: None,
            },
            sidecars: vec![Container {
                name: "helper".to_owned(),
                image: "registry.example/agent:sha-0000000".to_owned(),
                command: vec!["helper".to_owned()],
                args: vec!["--port".to_owned(), "8082".to_owned()],
                env: Vec::new(),
                port: None,
                mounts: Vec::new(),
                probes: Probes {
                    startup: Some(Probe {
                        action: ProbeAction::Exec {
                            command: vec!["true".to_owned()],
                        },
                        period_secs: 2,
                        timeout_secs: None,
                        failure_threshold: Some(30),
                    }),
                    liveness: None,
                    readiness: None,
                },
                resources: Resources::default(),
                read_only_root_filesystem: false,
                activity_port: None,
            }],
            volumes: vec![
                VolumeSpec {
                    name: "work".to_owned(),
                    source: VolumeSource::Persistent(PersistentVolume {
                        size: "20Gi".to_owned(),
                        storage_class: None,
                        sharing: Sharing::PerReplica,
                    }),
                },
                VolumeSpec {
                    name: "folder".to_owned(),
                    source: VolumeSource::Files {
                        file_set: format!("{name}-agent-0a1b2c3d"),
                        mode: 0o444,
                    },
                },
                VolumeSpec {
                    name: "key".to_owned(),
                    source: VolumeSource::SecretFile {
                        secret: SecretRef::new(format!("{SENTINEL}-key"), "private-key.pem"),
                        file: "private-key.pem".to_owned(),
                        mode: 0o440,
                    },
                },
            ],
            security: Security {
                run_as_user: 10001,
                run_as_group: 10001,
                fs_group: 10001,
                fs_group_change_policy: Some(FsGroupChangePolicy::OnRootMismatch),
            },
            termination_grace_secs: Some(120),
            min_available: None,
            service_account: None,
            runtime_class_name: None,
            placement: None,
        }],
        file_sets: vec![FileSet {
            name: format!("{name}-agent-0a1b2c3d"),
            files,
            immutable: true,
        }],
        network: Network {
            port: 8080,
            selects: name,
            allow_from: Vec::new(),
            card_path: None,
            activity: None,
            route_to: None,
            direct: false,
            activator: None,
            front: None,
        },
        run_pods: None,
    }
}

/// [`sample_spec`] with run pods (slice D15a): its workload runs as the account that makes them, and the spec says what the account may
/// have, what the pods may use in all, where they may go, how they are labelled and what the guard lets one be.
pub fn sample_spec_with_run_pods(id: &RuntimeId) -> RuntimeSpec {
    let mut spec = sample_spec(id);
    let account = id.name().to_owned();
    let w = &mut spec.workloads[0];
    w.service_account = Some(account.clone());
    // What the git sandbox of a coder with run pods is made of: the account's credentials for the agent container alone, a
    // scratch directory the two containers share and a read-only sidecar with a scratch `/tmp` of its own.
    w.volumes.extend([
        VolumeSpec {
            name: "kube-api-access".to_owned(),
            source: VolumeSource::AccountToken,
        },
        VolumeSpec {
            name: "sandbox".to_owned(),
            source: VolumeSource::Scratch(ScratchVolume {
                in_memory: false,
                size_limit: None,
            }),
        },
        VolumeSpec {
            name: "sandbox-tmp".to_owned(),
            source: VolumeSource::Scratch(ScratchVolume {
                in_memory: true,
                size_limit: Some("64Mi".to_owned()),
            }),
        },
        // The package cache (K1): a claim that someone else owns, which a provider mounts and never makes or deletes.
        VolumeSpec {
            name: "cache".to_owned(),
            source: VolumeSource::ExistingClaim {
                name: "package-cache".to_owned(),
            },
        },
    ]);
    w.container.mounts.extend([
        Mount {
            volume: "cache".to_owned(),
            path: "/cache".to_owned(),
            read_only: false,
            sub_path: None,
        },
        Mount {
            volume: "kube-api-access".to_owned(),
            path: "/var/run/secrets/kubernetes.io/serviceaccount".to_owned(),
            read_only: true,
            sub_path: None,
        },
        Mount {
            volume: "sandbox".to_owned(),
            path: "/run/sandbox".to_owned(),
            read_only: false,
            sub_path: None,
        },
    ]);
    w.sidecars[0].read_only_root_filesystem = true;
    w.sidecars[0].mounts = vec![
        Mount {
            volume: "work".to_owned(),
            path: "/work".to_owned(),
            read_only: false,
            sub_path: None,
        },
        Mount {
            volume: "sandbox".to_owned(),
            path: "/run/sandbox".to_owned(),
            read_only: false,
            sub_path: None,
        },
        Mount {
            volume: "sandbox-tmp".to_owned(),
            path: "/tmp".to_owned(),
            read_only: false,
            sub_path: None,
        },
    ];
    spec.run_pods = Some(RunPods {
        service_account: account,
        role: "run-pods".to_owned(),
        priority_class: "run".to_owned(),
        runtime_class_name: None,
        node_type: None,
        quota: RunPodQuota {
            pods: 4,
            limits_memory: "8Gi".to_owned(),
        },
        network: RunPodNetwork {
            dns: Peer {
                namespaces: Some(Selector {
                    match_labels: BTreeMap::from([(
                        "kubernetes.io/metadata.name".to_owned(),
                        "kube-system".to_owned(),
                    )]),
                    ..Selector::default()
                }),
                pods: Some(Selector {
                    match_labels: BTreeMap::from([("k8s-app".to_owned(), "kube-dns".to_owned())]),
                    ..Selector::default()
                }),
                cidr: None,
            },
            proxy: EgressProxy {
                image: "registry.invalid/sample:1".to_owned(),
                command: vec!["sample-egress".to_owned()],
                env: vec![EnvVar::literal("EGRESS_LISTEN", "0.0.0.0:3128")],
                port: 3128,
                health_path: "/healthz".to_owned(),
                replicas: 2,
                allow: FileSet {
                    name: format!("{}-egress-allow", id.name()),
                    files: BTreeMap::from([(
                        "allow.txt".to_owned(),
                        "registry.example.com\n".to_owned(),
                    )]),
                    immutable: false,
                },
                allow_dir: "/etc/sample-egress".to_owned(),
                egress_ports: vec![443],
                deny_cidrs: vec!["10.0.0.0/8".to_owned()],
                run_as: 10001,
                resources: Resources::default(),
                placement: None,
            },
            extra_egress: Vec::new(),
        },
        pods: RunPodLabels {
            managed_by: "sample-coder".to_owned(),
            run_label: "sample.example/run".to_owned(),
        },
        guard: RunPodGuard {
            images: vec!["registry.invalid/run:1".to_owned()],
            claim: "work-sample-0".to_owned(),
            cache_claim: Some("package-cache".to_owned()),
        },
    });
    spec
}

pub mod auth;
pub mod client_auth;
pub mod leader;
pub mod objects;
pub mod route;
pub mod workload_identity;

pub use objects::{
    SECRET_VALUE, edit, event_seed, sample_agent, sample_agent_naming, sample_agent_using,
    sample_revision, sample_shared,
};
pub use route::RouteProviderUnderTest;

/// Cases of the runtime suite, as plain async functions for harnesses that do not use the macro.
#[allow(missing_docs)] // each case is named for what it asserts
pub mod runtime {
    use futures::StreamExt;

    use super::*;

    fn id() -> RuntimeId {
        RuntimeId::new("aap-test", unique("rt"))
    }

    async fn ready_or_rolling<R: RuntimeUnderTest>(p: &R, id: &RuntimeId, spec: &RuntimeSpec) {
        let status = p.ensure(id, spec).await.unwrap();
        assert!(
            matches!(status.phase, Phase::Provisioning | Phase::Ready),
            "a running spec is Provisioning or Ready, got {:?}",
            status.phase
        );
    }

    pub async fn ensure_makes_the_runtime<R: RuntimeUnderTest>(p: R) {
        let id = id();
        let spec = sample_spec(&id);
        let status = p.ensure(&id, &spec).await.unwrap();
        assert!(
            matches!(status.phase, Phase::Provisioning | Phase::Ready),
            "{:?}",
            status.phase
        );
        assert!(!status.is_name_conflict());
        assert!(status.replicas <= spec.worker_replicas());
        let again = p.status(&id).await.unwrap();
        assert_ne!(
            again.phase,
            Phase::Absent,
            "an ensured runtime is not absent"
        );
        p.delete(&id, DeletionPolicy::Delete).await.unwrap();
    }

    pub async fn status_of_an_unknown_runtime_is_absent<R: RuntimeUnderTest>(p: R) {
        let status = p.status(&id()).await.unwrap();
        assert_eq!(status.phase, Phase::Absent);
        assert_eq!(status.replicas, 0);
        assert!(status.issues.is_empty());
    }

    pub async fn ensure_twice_is_one_runtime<R: RuntimeUnderTest>(p: R) {
        let id = id();
        let spec = sample_spec(&id);
        ready_or_rolling(&p, &id, &spec).await;
        ready_or_rolling(&p, &id, &spec).await;
        p.delete(&id, DeletionPolicy::Delete).await.unwrap();
        assert_eq!(
            p.status(&id).await.unwrap().phase,
            Phase::Absent,
            "one delete removes it"
        );
    }

    pub async fn ensure_accepts_a_changed_spec<R: RuntimeUnderTest>(p: R) {
        let id = id();
        let mut spec = sample_spec(&id);
        ready_or_rolling(&p, &id, &spec).await;
        spec.digest =
            "sha256:1111111111111111111111111111111111111111111111111111111111111111".to_owned();
        spec.workloads[0].container.image = "registry.example/agent:sha-1111111".to_owned();
        spec.workloads[0].replicas = 3;
        ready_or_rolling(&p, &id, &spec).await;
        p.delete(&id, DeletionPolicy::Delete).await.unwrap();
    }

    pub async fn ensure_rejects_a_malformed_spec<R: RuntimeUnderTest>(p: R) {
        let id = id();
        let mut spec = sample_spec(&id);
        spec.network.selects = "no-such-workload".to_owned();
        let err = p.ensure(&id, &spec).await.unwrap_err();
        assert_eq!(err.class(), ErrorClass::Invalid, "{err}");
        assert_eq!(
            p.status(&id).await.unwrap().phase,
            Phase::Absent,
            "nothing was made"
        );

        let mut spec = sample_spec(&id);
        spec.workloads.clear();
        let err = p.ensure(&id, &spec).await.unwrap_err();
        assert_eq!(err.class(), ErrorClass::Invalid, "{err}");
    }

    pub async fn suspend_scales_to_zero_and_ensure_wakes<R: RuntimeUnderTest>(p: R) {
        let id = id();
        let spec = sample_spec(&id);
        if !p.capabilities().suspend {
            let err = p.suspend(&id).await.unwrap_err();
            assert_eq!(err.class(), ErrorClass::Unsupported, "{err}");
            let mut spec = spec;
            spec.suspend = true;
            let err = p.ensure(&id, &spec).await.unwrap_err();
            assert_eq!(err.class(), ErrorClass::Unsupported, "{err}");
            return;
        }
        ready_or_rolling(&p, &id, &spec).await;
        let status = p.suspend(&id).await.unwrap();
        assert_eq!(status.phase, Phase::Suspended);
        assert_eq!(status.replicas, 0);
        assert_eq!(p.status(&id).await.unwrap().phase, Phase::Suspended);
        // Ensuring a suspended runtime wakes it: there is no separate activate.
        ready_or_rolling(&p, &id, &spec).await;
        // A spec that is suspended is suspended by ensure alone.
        let mut asleep = spec;
        asleep.suspend = true;
        let status = p.ensure(&id, &asleep).await.unwrap();
        assert_eq!(status.phase, Phase::Suspended);
        p.delete(&id, DeletionPolicy::Delete).await.unwrap();
    }

    pub async fn suspend_of_an_unknown_runtime_is_not_found<R: RuntimeUnderTest>(p: R) {
        let err = p.suspend(&id()).await.unwrap_err();
        let expected = if p.capabilities().suspend {
            ErrorClass::NotFound
        } else {
            ErrorClass::Unsupported
        };
        assert_eq!(err.class(), expected, "{err}");
    }

    pub async fn delete_retains_data_under_retain<R: RuntimeUnderTest>(p: R) {
        let id = id();
        let mut spec = sample_spec(&id);
        spec.deletion = DeletionPolicy::Retain;
        ready_or_rolling(&p, &id, &spec).await;
        let outcome = p.delete(&id, DeletionPolicy::Delete).await.unwrap();
        assert!(outcome.existed);
        assert_eq!(
            outcome.retained_volumes,
            vec!["work".to_owned()],
            "the work volume stays"
        );
        assert_eq!(p.status(&id).await.unwrap().phase, Phase::Absent);
    }

    pub async fn delete_removes_data_under_delete<R: RuntimeUnderTest>(p: R) {
        let id = id();
        let mut spec = sample_spec(&id);
        spec.deletion = DeletionPolicy::Delete;
        ready_or_rolling(&p, &id, &spec).await;
        let outcome = p.delete(&id, DeletionPolicy::Delete).await.unwrap();
        assert!(outcome.existed);
        assert!(
            outcome.retained_volumes.is_empty(),
            "nothing stays: {:?}",
            outcome.retained_volumes
        );
        assert_eq!(p.status(&id).await.unwrap().phase, Phase::Absent);
    }

    /// The contract of `delete(id, present)`: the policy the service has NOW wins over the one the provider remembers. A runtime
    /// ensured with `Delete` and deleted with a present `Retain` keeps its data, so a change that no `ensure` carried (the config did
    /// not resolve, a provider refused the spec) cannot drop what the person said to keep.
    pub async fn a_present_retain_keeps_what_the_remembered_delete_would_drop<
        R: RuntimeUnderTest,
    >(
        p: R,
    ) {
        let id = id();
        let mut spec = sample_spec(&id);
        spec.deletion = DeletionPolicy::Delete;
        ready_or_rolling(&p, &id, &spec).await;
        let outcome = p.delete(&id, DeletionPolicy::Retain).await.unwrap();
        assert!(outcome.existed);
        assert_eq!(
            outcome.retained_volumes,
            vec!["work".to_owned()],
            "the present Retain keeps the work volume that the remembered Delete would drop"
        );
        assert_eq!(p.status(&id).await.unwrap().phase, Phase::Absent);
    }

    /// Kept data is dropped only after an `ensure` of a later agent has taken it over and written ITS policy on it. A runtime ensured
    /// with `Delete` and deleted with a present `Retain` is kept; deleted again with `Delete` (an agent of the same name whose config
    /// never resolved, so no `ensure` ran) it is still there; after an `ensure` with `Delete` and a delete, it is gone. Without the
    /// last step kept data could never be removed.
    pub async fn kept_data_is_dropped_only_after_a_later_agent_took_it_over<R: RuntimeUnderTest>(
        p: R,
    ) {
        let id = id();
        let mut spec = sample_spec(&id);
        spec.deletion = DeletionPolicy::Delete;
        ready_or_rolling(&p, &id, &spec).await;
        let kept = p.delete(&id, DeletionPolicy::Retain).await.unwrap();
        assert_eq!(kept.retained_volumes, vec!["work".to_owned()]);
        p.delete(&id, DeletionPolicy::Delete).await.unwrap();
        let listed = |all: Vec<crate::RetainedVolumes>| all.iter().any(|r| r.id == id);
        assert!(
            listed(p.retained_volumes(id.scope()).await.unwrap()),
            "a delete with Delete, with no ensure in between, does not drop what was kept"
        );
        ready_or_rolling(&p, &id, &spec).await;
        let out = p.delete(&id, DeletionPolicy::Delete).await.unwrap();
        assert!(out.retained_volumes.is_empty(), "taken over, then dropped");
        assert!(!listed(p.retained_volumes(id.scope()).await.unwrap()));
    }

    pub async fn delete_is_idempotent<R: RuntimeUnderTest>(p: R) {
        let id = id();
        let outcome = p.delete(&id, DeletionPolicy::Delete).await.unwrap();
        assert!(!outcome.existed, "nothing to delete is not an error");
        ready_or_rolling(&p, &id, &sample_spec(&id)).await;
        assert!(p.delete(&id, DeletionPolicy::Delete).await.unwrap().existed);
        assert!(
            !p.delete(&id, DeletionPolicy::Delete).await.unwrap().existed,
            "the second delete finds nothing"
        );
    }

    pub async fn endpoints_name_the_service<R: RuntimeUnderTest>(p: R) {
        let id = id();
        let missing = p.endpoint(&id, crate::Surface::A2a).await.unwrap_err();
        assert_eq!(missing.class(), ErrorClass::NotFound, "{missing}");
        ready_or_rolling(&p, &id, &sample_spec(&id)).await;
        let a2a = p.endpoint(&id, crate::Surface::A2a).await.unwrap();
        let card = p.endpoint(&id, crate::Surface::AgentCard).await.unwrap();
        assert!(
            a2a.url.starts_with("http://") || a2a.url.starts_with("https://"),
            "{}",
            a2a.url
        );
        assert!(card.url.starts_with("http"), "{}", card.url);
        assert!(
            card.url.ends_with(crate::DEFAULT_AGENT_CARD_PATH),
            "{}",
            card.url
        );
        // A spec that names another path is answered at that path (AD-054): a bring-your-own A2A
        // image says where its card is.
        let mut custom = sample_spec(&id);
        custom.network.card_path = Some("/cards/agent.json".to_owned());
        ready_or_rolling(&p, &id, &custom).await;
        let card = p.endpoint(&id, crate::Surface::AgentCard).await.unwrap();
        assert!(card.url.ends_with("/cards/agent.json"), "{}", card.url);
        p.delete(&id, DeletionPolicy::Delete).await.unwrap();
    }

    pub async fn watch_reports_a_change<R: RuntimeUnderTest>(p: R) {
        let id = id();
        let mut changes = p.watch();
        ready_or_rolling(&p, &id, &sample_spec(&id)).await;
        // A signal is never the truth, and a backend may also report other runtimes' changes:
        // what a controller needs is that its own change arrives at all, and in time.
        let seen = tokio::time::timeout(Duration::from_secs(10), async {
            while let Some(changed) = changes.next().await {
                if changed == id {
                    return true;
                }
            }
            false
        })
        .await;
        assert_eq!(
            seen,
            Ok(true),
            "the change of {id} was not reported by watch()"
        );
        p.delete(&id, DeletionPolicy::Delete).await.unwrap();
    }

    pub async fn runtimes_are_independent<R: RuntimeUnderTest>(p: R) {
        let (a, b) = (id(), id());
        ready_or_rolling(&p, &a, &sample_spec(&a)).await;
        ready_or_rolling(&p, &b, &sample_spec(&b)).await;
        p.delete(&a, DeletionPolicy::Delete).await.unwrap();
        assert_eq!(p.status(&a).await.unwrap().phase, Phase::Absent);
        assert_ne!(
            p.status(&b).await.unwrap().phase,
            Phase::Absent,
            "deleting a leaves b"
        );
        p.delete(&b, DeletionPolicy::Delete).await.unwrap();
    }

    pub async fn no_secret_value_materialises<R: RuntimeUnderTest>(p: R) {
        let id = id();
        let spec = sample_spec(&id);
        let status = p.ensure(&id, &spec).await.unwrap();
        for text in p.materialised(&id).await {
            assert!(
                !text.contains(SENTINEL),
                "a secret reference reached plain text: {text}"
            );
        }
        for issue in &status.issues {
            assert!(
                !issue.message.contains(SENTINEL),
                "an issue message holds it: {}",
                issue.message
            );
        }
        let status = p.status(&id).await.unwrap();
        for issue in &status.issues {
            assert!(
                !issue.message.contains(SENTINEL),
                "an issue message holds it: {}",
                issue.message
            );
        }
        p.delete(&id, DeletionPolicy::Delete).await.unwrap();
    }
}

/// Cases of the store suite.
#[allow(missing_docs)] // each case is named for what it asserts
pub mod store {
    use super::*;
    use crate::{CnpgSpec, StoreKind, StoreSpec, StoreState, cnpg_connection};

    fn id() -> StoreId {
        StoreId::new("aap-test", unique("st"))
    }

    fn secret_spec(name: &str) -> StoreSpec {
        StoreSpec {
            owner: OwnerHandle::none(),
            deletion: DeletionPolicy::Retain,
            kind: StoreKind::Secret(SecretRef::new(format!("{SENTINEL}-{name}"), "uri")),
        }
    }

    fn cnpg_spec(deletion: DeletionPolicy) -> StoreSpec {
        StoreSpec {
            owner: OwnerHandle::none(),
            deletion,
            kind: StoreKind::Cnpg(CnpgSpec {
                instances: 1,
                size: "5Gi".to_owned(),
                storage_class: Some("fast".to_owned()),
                ..Default::default()
            }),
        }
    }

    pub async fn a_referenced_secret_is_reported_as_such<S: StoreUnderTest>(p: S) {
        let id = id();
        let spec = secret_spec("db");
        let StoreKind::Secret(secret) = &spec.kind else {
            unreachable!()
        };
        let status = p.ensure(&id, &spec).await.unwrap();
        assert_eq!(status.state, StoreState::SecretReferenced);
        assert_eq!(
            &status.connection, secret,
            "the connection is the referenced key"
        );
        p.release(&id, DeletionPolicy::Delete).await.unwrap();
    }

    pub async fn ensure_is_idempotent<S: StoreUnderTest>(p: S) {
        let id = id();
        let spec = secret_spec("db");
        let first = p.ensure(&id, &spec).await.unwrap();
        let second = p.ensure(&id, &spec).await.unwrap();
        assert_eq!(first, second);
        p.release(&id, DeletionPolicy::Delete).await.unwrap();
    }

    pub async fn a_cluster_names_its_connection_secret<S: StoreUnderTest>(p: S) {
        let id = id();
        let spec = cnpg_spec(DeletionPolicy::Retain);
        if !p.capabilities().cnpg {
            let err = p.ensure(&id, &spec).await.unwrap_err();
            assert_eq!(err.class(), ErrorClass::Unsupported, "{err}");
            return;
        }
        let status = p.ensure(&id, &spec).await.unwrap();
        assert!(matches!(
            status.state,
            StoreState::ClusterReady | StoreState::ClusterNotReady
        ));
        assert_eq!(status.connection, cnpg_connection(id.name()));
        p.release(&id, DeletionPolicy::Delete).await.unwrap();
    }

    pub async fn release_honours_the_deletion_policy<S: StoreUnderTest>(p: S) {
        // A Secret someone else owns is never ours to retain or delete.
        let id = id();
        p.ensure(&id, &secret_spec("db")).await.unwrap();
        let outcome = p.release(&id, DeletionPolicy::Delete).await.unwrap();
        assert!(outcome.existed);
        assert!(
            !outcome.retained,
            "a referenced Secret holds no data of ours"
        );
        if !p.capabilities().cnpg {
            return;
        }
        let kept = super::store::id();
        p.ensure(&kept, &cnpg_spec(DeletionPolicy::Retain))
            .await
            .unwrap();
        let outcome = p.release(&kept, DeletionPolicy::Delete).await.unwrap();
        assert!(
            outcome.existed && outcome.retained,
            "Retain keeps the cluster's data"
        );
        let gone = super::store::id();
        p.ensure(&gone, &cnpg_spec(DeletionPolicy::Delete))
            .await
            .unwrap();
        let outcome = p.release(&gone, DeletionPolicy::Delete).await.unwrap();
        assert!(
            outcome.existed && !outcome.retained,
            "Delete takes the data too"
        );
    }

    /// The contract of `release(id, present)`: the policy the service has NOW wins over the one the provisioner remembers. A store
    /// ensured with `Delete` and released with a present `Retain` keeps its data, and says so.
    pub async fn a_present_retain_keeps_what_the_remembered_delete_would_drop<S: StoreUnderTest>(
        p: S,
    ) {
        if !p.capabilities().cnpg {
            return;
        }
        let gone = id();
        p.ensure(&gone, &cnpg_spec(DeletionPolicy::Delete))
            .await
            .unwrap();
        let outcome = p.release(&gone, DeletionPolicy::Retain).await.unwrap();
        assert!(
            outcome.existed && outcome.retained,
            "the present Retain keeps the data that the remembered Delete would drop"
        );
    }

    /// Kept data is dropped only after an `ensure` of a later agent has taken it over and written ITS policy on it: a store released
    /// with a present `Retain` is kept; released again with `Delete` (no `ensure` in between) it is still kept; after an `ensure` with
    /// `Delete` and a release, it is gone.
    pub async fn kept_data_is_dropped_only_after_a_later_agent_took_it_over<S: StoreUnderTest>(
        p: S,
    ) {
        if !p.capabilities().cnpg {
            return;
        }
        let id = id();
        p.ensure(&id, &cnpg_spec(DeletionPolicy::Delete))
            .await
            .unwrap();
        let kept = p.release(&id, DeletionPolicy::Retain).await.unwrap();
        assert!(kept.existed && kept.retained);
        let listed = |all: Vec<crate::RetainedStore>| all.iter().any(|r| r.id == id);
        p.release(&id, DeletionPolicy::Delete).await.unwrap();
        assert!(
            listed(p.retained(id.scope()).await.unwrap()),
            "a release with Delete, with no ensure in between, does not drop what was kept"
        );
        p.ensure(&id, &cnpg_spec(DeletionPolicy::Delete))
            .await
            .unwrap();
        let out = p.release(&id, DeletionPolicy::Delete).await.unwrap();
        assert!(out.existed && !out.retained, "taken over, then dropped");
        assert!(!listed(p.retained(id.scope()).await.unwrap()));
    }

    pub async fn release_is_idempotent<S: StoreUnderTest>(p: S) {
        let outcome = p.release(&id(), DeletionPolicy::Delete).await.unwrap();
        assert!(!outcome.existed);
        let id = id();
        p.ensure(&id, &secret_spec("db")).await.unwrap();
        assert!(
            p.release(&id, DeletionPolicy::Delete)
                .await
                .unwrap()
                .existed
        );
        assert!(
            !p.release(&id, DeletionPolicy::Delete)
                .await
                .unwrap()
                .existed
        );
    }

    pub async fn an_invalid_spec_is_refused<S: StoreUnderTest>(p: S) {
        let id = id();
        let spec = StoreSpec {
            owner: OwnerHandle::none(),
            deletion: DeletionPolicy::Retain,
            kind: StoreKind::Secret(SecretRef::new("", "uri")),
        };
        let err = p.ensure(&id, &spec).await.unwrap_err();
        assert_eq!(err.class(), ErrorClass::Invalid, "{err}");
        if p.capabilities().cnpg {
            let mut spec = cnpg_spec(DeletionPolicy::Retain);
            if let StoreKind::Cnpg(c) = &mut spec.kind {
                c.instances = 0;
            }
            let err = p.ensure(&id, &spec).await.unwrap_err();
            assert_eq!(err.class(), ErrorClass::Invalid, "{err}");
        }
    }

    pub async fn no_secret_value_materialises<S: StoreUnderTest>(p: S) {
        let id = id();
        p.ensure(&id, &secret_spec("db")).await.unwrap();
        for text in p.materialised(&id).await {
            assert!(
                !text.contains(SENTINEL),
                "a secret reference reached plain text: {text}"
            );
        }
        p.release(&id, DeletionPolicy::Delete).await.unwrap();
    }
}

/// Cases of the directory suite.
#[allow(missing_docs)] // each case is named for what it asserts
pub mod directory {
    use super::*;

    fn entry(scope: &str, name: &str) -> DirectoryEntry {
        DirectoryEntry {
            scope: scope.to_owned(),
            name: name.to_owned(),
            title: Some(name.to_uppercase()),
            description: Some(format!("{name} does things")),
            tags: vec!["a".to_owned(), "b".to_owned()],
            audience: vec![format!("agent.use:{name}")],
            agent_card: Some(format!(
                "http://{name}.{scope}.svc:8080/.well-known/agent-card.json"
            )),
            a2a_enabled: true,
            blocked: false,
        }
    }

    /// The entries of one scope, in the order the directory lists them.
    async fn in_scope<D: DirectoryUnderTest>(d: &D, scope: &str) -> Vec<DirectoryEntry> {
        d.list()
            .await
            .unwrap()
            .into_iter()
            .filter(|e| e.scope == scope)
            .collect()
    }

    pub async fn put_entries_are_listed_in_name_order<D: DirectoryUnderTest>(d: D) {
        let scope = unique("ns");
        for name in ["chat", "coder", "alpha"] {
            d.put(entry(&scope, name)).await;
        }
        let names: Vec<_> = in_scope(&d, &scope)
            .await
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(
            names,
            ["alpha", "chat", "coder"],
            "ordered by name, whatever the order of arrival"
        );
        // The same until something changes: an ETag is computed over it.
        assert_eq!(in_scope(&d, &scope).await, in_scope(&d, &scope).await);
    }

    pub async fn get_returns_what_was_put<D: DirectoryUnderTest>(d: D) {
        let scope = unique("ns");
        let e = entry(&scope, "coder");
        d.put(e.clone()).await;
        assert_eq!(d.get(&scope, "coder").await.unwrap(), Some(e));
        assert_eq!(d.get(&scope, "nobody").await.unwrap(), None);
        assert_eq!(d.get("no-such-scope", "coder").await.unwrap(), None);
    }

    pub async fn the_audience_is_kept_as_the_service_states_it<D: DirectoryUnderTest>(d: D) {
        // The registry normalises what it publishes (order, repeats); a directory hands over what the
        // service says, and an absent audience and an empty one are both `[]`.
        let scope = unique("ns");
        let audiences: [(&str, &[&str]); 4] = [
            ("none", &[]),
            ("star", &["*"]),
            ("unordered", &["b", "agent.use:a", "b", "*x"]),
            ("one", &["agent.use:coder-me"]),
        ];
        for (name, audience) in audiences {
            let mut e = entry(&scope, name);
            e.audience = audience.iter().map(|a| (*a).to_owned()).collect();
            d.put(e.clone()).await;
            let got = d.get(&scope, name).await.unwrap().unwrap();
            assert_eq!(got.audience, e.audience, "{name}: audience as put");
            assert_eq!(got, e, "{name}");
        }
        let listed = in_scope(&d, &scope).await;
        assert_eq!(listed.len(), audiences.len());
        for e in listed {
            let expected = audiences.iter().find(|(n, _)| *n == e.name).unwrap().1;
            assert_eq!(e.audience, expected, "{}: audience in the list", e.name);
        }
    }

    pub async fn a_changed_entry_replaces_the_old_one<D: DirectoryUnderTest>(d: D) {
        let scope = unique("ns");
        d.put(entry(&scope, "coder")).await;
        let mut blocked = entry(&scope, "coder");
        blocked.blocked = true;
        blocked.agent_card = None;
        d.put(blocked.clone()).await;
        assert_eq!(in_scope(&d, &scope).await, vec![blocked.clone()]);
        assert!(!blocked.listed());
    }

    pub async fn a_removed_entry_is_gone<D: DirectoryUnderTest>(d: D) {
        let scope = unique("ns");
        d.put(entry(&scope, "coder")).await;
        d.put(entry(&scope, "chat")).await;
        d.remove(&scope, "coder").await;
        let names: Vec<_> = in_scope(&d, &scope)
            .await
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["chat"]);
        assert_eq!(d.get(&scope, "coder").await.unwrap(), None);
        d.remove(&scope, "coder").await; // removing twice is fine
    }

    pub async fn scopes_do_not_mix<D: DirectoryUnderTest>(d: D) {
        let (a, b) = (unique("ns"), unique("ns"));
        d.put(entry(&a, "coder")).await;
        d.put(entry(&b, "coder")).await;
        assert_eq!(in_scope(&d, &a).await.len(), 1);
        assert_eq!(in_scope(&d, &b).await.len(), 1);
        assert_ne!(
            d.get(&a, "coder").await.unwrap(),
            d.get(&b, "coder").await.unwrap()
        );
    }
}

/// Cases of the activity suite (AD-058).
#[allow(missing_docs)] // each case is named for what it asserts
pub mod activity {
    use super::*;
    use crate::{Activity, ActivityError};

    fn id() -> RuntimeId {
        RuntimeId::new(unique("ns"), unique("agent"))
    }

    pub async fn a_service_with_no_work_is_idle<A: ActivityUnderTest>(a: A) {
        let id = id();
        a.set(&id, Activity::IDLE).await;
        let got = a.poll(&id).await.unwrap();
        assert_eq!(got, Activity::IDLE);
        assert!(!got.is_busy());
    }

    pub async fn held_runs_are_reported_as_busy<A: ActivityUnderTest>(a: A) {
        let id = id();
        a.set(
            &id,
            Activity {
                busy: 3,
                next_due_at: None,
            },
        )
        .await;
        let got = a.poll(&id).await.unwrap();
        assert_eq!(got.busy, 3);
        assert!(got.is_busy());
    }

    pub async fn the_next_schedule_is_reported<A: ActivityUnderTest>(a: A) {
        let id = id();
        let wanted = Activity {
            busy: 0,
            next_due_at: Some(1_900_000_000),
        };
        a.set(&id, wanted).await;
        assert_eq!(a.poll(&id).await.unwrap(), wanted);
    }

    pub async fn the_latest_answer_replaces_the_earlier_one<A: ActivityUnderTest>(a: A) {
        let id = id();
        a.set(
            &id,
            Activity {
                busy: 1,
                next_due_at: Some(5),
            },
        )
        .await;
        a.set(&id, Activity::IDLE).await;
        assert_eq!(a.poll(&id).await.unwrap(), Activity::IDLE);
    }

    pub async fn services_do_not_mix<A: ActivityUnderTest>(a: A) {
        let (one, two) = (id(), id());
        a.set(
            &one,
            Activity {
                busy: 2,
                next_due_at: None,
            },
        )
        .await;
        a.set(&two, Activity::IDLE).await;
        assert_eq!(a.poll(&one).await.unwrap().busy, 2);
        assert_eq!(a.poll(&two).await.unwrap(), Activity::IDLE);
    }

    /// An agent that cannot be asked is an error, never an idle answer, and the error says a later
    /// attempt may succeed.
    pub async fn an_unreachable_service_is_an_error_not_idleness<A: ActivityUnderTest>(a: A) {
        let id = id();
        a.set(&id, Activity::IDLE).await;
        a.break_source(&id).await;
        let err = a.poll(&id).await.unwrap_err();
        assert!(matches!(err, ActivityError::Unavailable { .. }), "{err:?}");
        assert_eq!(err.class(), ErrorClass::Transient);
        assert!(err.class().is_retryable());
        a.set(&id, Activity::IDLE).await;
        assert!(
            a.poll(&id).await.is_ok(),
            "a set service is reachable again"
        );
    }
}

/// Generate one `#[tokio::test]` per case of the activity suite. `$make` is a path to an
/// `async fn() -> Option<A>` where `A: ActivityUnderTest`; `None` skips the suite, unless
/// `AAP_TEST_REQUIRE_BACKEND=1`, which fails it instead.
#[macro_export]
macro_rules! activity_source_conformance {
    ($make:path) => {
        $crate::activity_source_conformance!(@cases $make;
            a_service_with_no_work_is_idle, held_runs_are_reported_as_busy,
            the_next_schedule_is_reported, the_latest_answer_replaces_the_earlier_one,
            services_do_not_mix, an_unreachable_service_is_an_error_not_idleness,
        );
    };
    (@cases $make:path; $($case:ident),* $(,)?) => {
        $(
            #[tokio::test]
            async fn $case() {
                let Some(source) = $make().await else {
                    $crate::testkit::skipped(&format!("{}: activity source not configured", stringify!($case)));
                    return;
                };
                $crate::testkit::activity::$case(source).await;
            }
        )*
    };
}

/// Cases of the revision activity suite (AD-059, R4b).
#[allow(missing_docs)] // each case is named for what it asserts
pub mod revision_activity {
    use super::*;
    use crate::{Drain, RevisionActivityError};

    fn id() -> RuntimeId {
        RuntimeId::new(unique("ns"), unique("agent-r1"))
    }

    /// A revision nobody scripted has no answer, which is not "drained".
    pub async fn a_revision_nobody_answers_for_has_no_answer<A: RevisionActivityUnderTest>(a: A) {
        let got = a.drain_of(&id()).await.unwrap();
        assert_eq!(got, Drain::NoAnswer);
        assert!(!got.is_drained());
    }

    pub async fn zero_open_runs_is_drained<A: RevisionActivityUnderTest>(a: A) {
        let id = id();
        a.set(&id, Drain::Drained).await;
        let got = a.drain_of(&id).await.unwrap();
        assert_eq!(got, Drain::Drained);
        assert!(got.is_drained());
    }

    pub async fn open_runs_are_not_drained<A: RevisionActivityUnderTest>(a: A) {
        let id = id();
        a.set(&id, Drain::Open { runs: 2 }).await;
        let got = a.drain_of(&id).await.unwrap();
        assert_eq!(got, Drain::Open { runs: 2 });
        assert!(!got.is_drained());
    }

    pub async fn the_latest_answer_replaces_the_earlier_one<A: RevisionActivityUnderTest>(a: A) {
        let id = id();
        a.set(&id, Drain::Open { runs: 1 }).await;
        a.set(&id, Drain::Drained).await;
        assert_eq!(a.drain_of(&id).await.unwrap(), Drain::Drained);
    }

    pub async fn revisions_do_not_mix<A: RevisionActivityUnderTest>(a: A) {
        let (one, two) = (id(), id());
        a.set(&one, Drain::Drained).await;
        a.set(&two, Drain::Open { runs: 1 }).await;
        assert_eq!(a.drain_of(&one).await.unwrap(), Drain::Drained);
        assert_eq!(a.drain_of(&two).await.unwrap(), Drain::Open { runs: 1 });
    }

    /// A source that cannot be asked is an error, never "drained", and the error says a later attempt may succeed.
    pub async fn an_unreachable_revision_is_an_error_not_drained<A: RevisionActivityUnderTest>(
        a: A,
    ) {
        let id = id();
        a.set(&id, Drain::Drained).await;
        a.break_source(&id).await;
        let err = a.drain_of(&id).await.unwrap_err();
        assert!(
            matches!(err, RevisionActivityError::Unavailable(_)),
            "{err:?}"
        );
        assert_eq!(err.class(), ErrorClass::Transient);
        a.set(&id, Drain::Drained).await;
        assert!(a.drain_of(&id).await.is_ok());
    }
}

/// Generate one `#[tokio::test]` per case of the revision activity suite. `$make` is a path to an
/// `async fn() -> Option<A>` where `A: RevisionActivityUnderTest`; `None` skips the suite, unless
/// `AAP_TEST_REQUIRE_BACKEND=1`, which fails it instead.
#[macro_export]
macro_rules! revision_activity_conformance {
    ($make:path) => {
        $crate::revision_activity_conformance!(@cases $make;
            a_revision_nobody_answers_for_has_no_answer, zero_open_runs_is_drained,
            open_runs_are_not_drained, the_latest_answer_replaces_the_earlier_one,
            revisions_do_not_mix, an_unreachable_revision_is_an_error_not_drained,
        );
    };
    (@cases $make:path; $($case:ident),* $(,)?) => {
        $(
            #[tokio::test]
            async fn $case() {
                let Some(source) = $make().await else {
                    $crate::testkit::skipped(&format!("{}: revision activity not configured", stringify!($case)));
                    return;
                };
                $crate::testkit::revision_activity::$case(source).await;
            }
        )*
    };
}

/// A [`Waker`](crate::Waker) the suite can script. Every script finishes within a few milliseconds.
pub trait WakerUnderTest: crate::Waker + 'static {
    /// From now on waking `agent` ends `Ready`.
    fn script_ready(&self, agent: &RuntimeId) -> impl Future<Output = ()> + Send;
    /// From now on waking `agent` ends `TimedOut`.
    fn script_timed_out(&self, agent: &RuntimeId) -> impl Future<Output = ()> + Send;
    /// From now on waking `agent` fails because the operator cannot be reached.
    fn script_failure(&self, agent: &RuntimeId) -> impl Future<Output = ()> + Send;
    /// From now on waking `agent` is refused, for `why`.
    fn script_refuse(
        &self,
        agent: &RuntimeId,
        why: crate::RefusedReason,
    ) -> impl Future<Output = ()> + Send;
}

/// An [`Upstream`](crate::Upstream) the suite can script and read back.
pub trait UpstreamUnderTest: crate::Upstream + 'static {
    /// From now on every agent answers with this head and these body chunks, in order.
    fn answer(
        &self,
        status: u16,
        headers: Vec<(String, String)>,
        chunks: Vec<Vec<u8>>,
    ) -> impl Future<Output = ()> + Send;
    /// From now on every agent answers this head and these chunks, and then its body **fails** (an error item, no clean end).
    fn answer_then_fail(
        &self,
        status: u16,
        headers: Vec<(String, String)>,
        chunks: Vec<Vec<u8>>,
    ) -> impl Future<Output = ()> + Send;
    /// From now on no agent can be reached.
    fn break_upstream(&self) -> impl Future<Output = ()> + Send;
    /// What the agents received, in order.
    fn received(&self) -> impl Future<Output = Vec<(RuntimeId, crate::UpstreamRequest)>> + Send;
}

/// A [`CardSource`](crate::CardSource) the suite can feed.
pub trait CardsUnderTest: crate::CardSource + 'static {
    /// From now on `agent` has `card`.
    fn put(&self, agent: &RuntimeId, card: crate::Card) -> impl Future<Output = ()> + Send;
    /// From now on the source cannot be read.
    fn break_source(&self) -> impl Future<Output = ()> + Send;
    /// Undo [`break_source`](Self::break_source).
    fn mend(&self) -> impl Future<Output = ()> + Send;
}

/// Cases of the activator's three suites (AD-058, P3b).
#[allow(missing_docs)] // each case is named for what it asserts
pub mod activator {
    use super::*;
    use crate::{Card, CardError, Route, UpstreamError, UpstreamRequest, WakeError, WakeOutcome};

    fn id() -> RuntimeId {
        RuntimeId::new(unique("ns"), unique("agent"))
    }

    pub async fn a_scripted_wake_ends_ready<W: WakerUnderTest>(w: W) {
        let a = id();
        w.script_ready(&a).await;
        assert_eq!(w.wake(&a).await.unwrap(), WakeOutcome::Ready);
    }

    pub async fn waking_an_agent_that_is_awake_is_ready_and_repeatable<W: WakerUnderTest>(w: W) {
        let a = id();
        w.script_ready(&a).await;
        assert_eq!(w.wake(&a).await.unwrap(), WakeOutcome::Ready);
        assert_eq!(w.wake(&a).await.unwrap(), WakeOutcome::Ready);
    }

    pub async fn a_wake_that_gives_up_is_timed_out_not_an_error<W: WakerUnderTest>(w: W) {
        let a = id();
        w.script_timed_out(&a).await;
        assert_eq!(w.wake(&a).await.unwrap(), WakeOutcome::TimedOut);
    }

    pub async fn an_unreachable_operator_is_a_transient_error<W: WakerUnderTest>(w: W) {
        let a = id();
        w.script_failure(&a).await;
        let err = w.wake(&a).await.unwrap_err();
        assert!(matches!(err, WakeError::Unavailable(_)), "{err:?}");
        assert!(err.class().is_retryable());
    }

    pub async fn a_refusal_carries_its_reason_and_is_not_retryable<W: WakerUnderTest>(w: W) {
        use crate::RefusedReason;
        let (one, two) = (id(), id());
        w.script_refuse(&one, RefusedReason::Unknown).await;
        w.script_refuse(&two, RefusedReason::Suspended).await;
        let e1 = w.wake(&one).await.unwrap_err();
        let e2 = w.wake(&two).await.unwrap_err();
        assert!(
            matches!(e1, WakeError::Refused(RefusedReason::Unknown)),
            "{e1:?}"
        );
        assert!(
            matches!(e2, WakeError::Refused(RefusedReason::Suspended)),
            "{e2:?}"
        );
        assert!(!e1.class().is_retryable() && !e2.class().is_retryable());
    }

    pub async fn agents_do_not_mix<W: WakerUnderTest>(w: W) {
        let (one, two) = (id(), id());
        w.script_failure(&one).await;
        w.script_ready(&two).await;
        assert!(w.wake(&one).await.is_err());
        assert_eq!(w.wake(&two).await.unwrap(), WakeOutcome::Ready);
    }

    fn request() -> UpstreamRequest {
        UpstreamRequest {
            method: "POST".into(),
            path_and_query: "/a2a/v1/message:send?x=1".into(),
            headers: vec![
                ("content-type".into(), "application/json".into()),
                ("x-trace".into(), "t-1".into()),
            ],
            body: b"{\"k\":1}".to_vec(),
        }
    }

    pub async fn the_request_reaches_the_agent_unchanged<U: UpstreamUnderTest>(u: U) {
        let a = id();
        let req = request();
        u.forward(&a, &Route::Default, req.clone()).await.unwrap();
        assert_eq!(u.received().await, vec![(a, req)]);
    }

    pub async fn the_answer_comes_back_unchanged_whatever_its_status<U: UpstreamUnderTest>(u: U) {
        let headers = vec![("x-a".to_owned(), "b".to_owned())];
        u.answer(404, headers.clone(), vec![vec![0, 1], vec![2, 255]])
            .await;
        let got = u.forward(&id(), &Route::Default, request()).await.unwrap();
        assert_eq!(got.status, 404, "a 4xx is an answer, not an error");
        assert_eq!(got.headers, headers);
        assert_eq!(
            got.collect_body().await.unwrap(),
            vec![0, 1, 2, 255],
            "the body arrives unchanged"
        );
    }

    pub async fn the_chunks_of_the_body_arrive_in_order_and_all_of_them<U: UpstreamUnderTest>(
        u: U,
    ) {
        let chunks: Vec<Vec<u8>> = (0u8..6).map(|i| vec![i, i]).collect();
        u.answer(200, Vec::new(), chunks.clone()).await;
        let got = u.forward(&id(), &Route::Default, request()).await.unwrap();
        assert_eq!(
            got.collect_body().await.unwrap(),
            chunks.concat(),
            "a chunk is lost, doubled or out of order"
        );
    }

    pub async fn a_failure_after_the_head_is_an_error_item_after_the_chunks_before_it<
        U: UpstreamUnderTest,
    >(
        u: U,
    ) {
        use futures::StreamExt;
        let chunks = vec![vec![1u8], vec![2, 3]];
        u.answer_then_fail(200, Vec::new(), chunks.clone()).await;
        let got = u.forward(&id(), &Route::Default, request()).await.unwrap();
        let mut body = got.body;
        let mut seen = Vec::new();
        let mut failed = false;
        while let Some(item) = body.next().await {
            match item {
                Ok(c) => seen.push(c),
                Err(e) => {
                    assert!(e.class().is_retryable());
                    failed = true;
                    break;
                }
            }
        }
        assert_eq!(seen, chunks, "the chunks before the failure arrive");
        assert!(failed, "the failure is an error item, not a clean end");
    }

    pub async fn each_call_is_one_forward<U: UpstreamUnderTest>(u: U) {
        let a = id();
        u.forward(&a, &Route::Default, request()).await.unwrap();
        u.forward(&a, &Route::Default, request()).await.unwrap();
        assert_eq!(u.received().await.len(), 2);
    }

    pub async fn an_unreachable_agent_is_a_transient_error<U: UpstreamUnderTest>(u: U) {
        u.break_upstream().await;
        let err = u
            .forward(&id(), &Route::Default, request())
            .await
            .unwrap_err();
        assert!(matches!(err, UpstreamError::Unavailable(_)), "{err:?}");
        assert!(err.class().is_retryable());
    }

    fn card() -> Card {
        Card {
            content_type: "application/json".into(),
            bytes: br#"{"name":"x"}"#.to_vec(),
        }
    }

    pub async fn a_card_is_served_as_published<C: CardsUnderTest>(c: C) {
        let a = id();
        c.put(&a, card()).await;
        assert_eq!(c.card(&a).await.unwrap(), Some(card()));
    }

    pub async fn an_agent_with_no_card_is_none_not_an_error<C: CardsUnderTest>(c: C) {
        assert_eq!(c.card(&id()).await.unwrap(), None);
    }

    pub async fn cards_do_not_mix<C: CardsUnderTest>(c: C) {
        let (one, two) = (id(), id());
        c.put(&one, card()).await;
        assert_eq!(c.card(&two).await.unwrap(), None);
    }

    pub async fn a_remembered_card_is_served_by_the_next_call<C: CardsUnderTest>(c: C) {
        let (one, two) = (id(), id());
        assert_eq!(c.card(&one).await.unwrap(), None);
        c.remember(&one, card()).await;
        assert_eq!(
            c.card(&one).await.unwrap(),
            Some(card()),
            "the card the wake path brought is kept"
        );
        assert_eq!(c.card(&two).await.unwrap(), None, "for that agent only");
    }

    pub async fn an_unreadable_source_is_an_error_then_recovers<C: CardsUnderTest>(c: C) {
        let a = id();
        c.put(&a, card()).await;
        c.break_source().await;
        let err = c.card(&a).await.unwrap_err();
        assert!(matches!(err, CardError::Unavailable(_)), "{err:?}");
        assert!(err.class().is_retryable());
        c.mend().await;
        assert!(c.card(&a).await.unwrap().is_some());
    }
}

/// Generate one `#[tokio::test]` per case of the [`Waker`](crate::Waker) suite. `$make` is an `async fn() -> Option<W>`
/// where `W: WakerUnderTest`; `None` skips, unless `AAP_TEST_REQUIRE_BACKEND=1`, which fails instead.
#[macro_export]
macro_rules! waker_conformance {
    ($make:path) => {
        $crate::waker_conformance!(@cases $make; a_scripted_wake_ends_ready, waking_an_agent_that_is_awake_is_ready_and_repeatable, a_wake_that_gives_up_is_timed_out_not_an_error, an_unreachable_operator_is_a_transient_error, a_refusal_carries_its_reason_and_is_not_retryable, agents_do_not_mix);
    };
    (@cases $make:path; $($case:ident),* $(,)?) => {
        $(
            #[tokio::test]
            async fn $case() {
                let Some(under_test) = $make().await else {
                    $crate::testkit::skipped(&format!("{}: waker not configured", stringify!($case)));
                    return;
                };
                $crate::testkit::activator::$case(under_test).await;
            }
        )*
    };
}

/// Generate one `#[tokio::test]` per case of the [`Upstream`](crate::Upstream) suite. `$make` is an
/// `async fn() -> Option<U>` where `U: UpstreamUnderTest`.
#[macro_export]
macro_rules! upstream_conformance {
    ($make:path) => {
        $crate::upstream_conformance!(@cases $make; the_request_reaches_the_agent_unchanged, the_answer_comes_back_unchanged_whatever_its_status, the_chunks_of_the_body_arrive_in_order_and_all_of_them, a_failure_after_the_head_is_an_error_item_after_the_chunks_before_it, each_call_is_one_forward, an_unreachable_agent_is_a_transient_error);
    };
    (@cases $make:path; $($case:ident),* $(,)?) => {
        $(
            #[tokio::test]
            async fn $case() {
                let Some(under_test) = $make().await else {
                    $crate::testkit::skipped(&format!("{}: upstream not configured", stringify!($case)));
                    return;
                };
                $crate::testkit::activator::$case(under_test).await;
            }
        )*
    };
}

/// Generate one `#[tokio::test]` per case of the [`CardSource`](crate::CardSource) suite. `$make` is an
/// `async fn() -> Option<C>` where `C: CardsUnderTest`.
#[macro_export]
macro_rules! card_source_conformance {
    ($make:path) => {
        $crate::card_source_conformance!(@cases $make; a_card_is_served_as_published, an_agent_with_no_card_is_none_not_an_error, cards_do_not_mix, a_remembered_card_is_served_by_the_next_call, an_unreadable_source_is_an_error_then_recovers);
    };
    (@cases $make:path; $($case:ident),* $(,)?) => {
        $(
            #[tokio::test]
            async fn $case() {
                let Some(under_test) = $make().await else {
                    $crate::testkit::skipped(&format!("{}: card source not configured", stringify!($case)));
                    return;
                };
                $crate::testkit::activator::$case(under_test).await;
            }
        )*
    };
}

/// Generate one `#[tokio::test]` per case of the runtime suite. `$make` is a path to an
/// `async fn() -> Option<R>` where `R: RuntimeUnderTest`; `None` skips the suite, unless
/// `AAP_TEST_REQUIRE_BACKEND=1`, which fails it instead.
#[macro_export]
macro_rules! runtime_provider_conformance {
    ($make:path) => {
        $crate::runtime_provider_conformance!(@cases $make;
            ensure_makes_the_runtime, status_of_an_unknown_runtime_is_absent,
            ensure_twice_is_one_runtime, ensure_accepts_a_changed_spec,
            ensure_rejects_a_malformed_spec, suspend_scales_to_zero_and_ensure_wakes,
            suspend_of_an_unknown_runtime_is_not_found, delete_retains_data_under_retain,
            delete_removes_data_under_delete, a_present_retain_keeps_what_the_remembered_delete_would_drop,
            kept_data_is_dropped_only_after_a_later_agent_took_it_over, delete_is_idempotent, endpoints_name_the_service,
            watch_reports_a_change, runtimes_are_independent, no_secret_value_materialises,
        );
    };
    (@cases $make:path; $($case:ident),* $(,)?) => {
        $(
            #[tokio::test]
            async fn $case() {
                let Some(provider) = $make().await else {
                    $crate::testkit::skipped(&format!("{}: runtime provider not configured", stringify!($case)));
                    return;
                };
                $crate::testkit::runtime::$case(provider).await;
            }
        )*
    };
}

/// Generate one `#[tokio::test]` per case of the store suite. `$make` is a path to an
/// `async fn() -> Option<S>` where `S: StoreUnderTest`.
#[macro_export]
macro_rules! store_provisioner_conformance {
    ($make:path) => {
        $crate::store_provisioner_conformance!(@cases $make;
            a_referenced_secret_is_reported_as_such, ensure_is_idempotent,
            a_cluster_names_its_connection_secret, release_honours_the_deletion_policy,
            a_present_retain_keeps_what_the_remembered_delete_would_drop,
            kept_data_is_dropped_only_after_a_later_agent_took_it_over, release_is_idempotent, an_invalid_spec_is_refused, no_secret_value_materialises,
        );
    };
    (@cases $make:path; $($case:ident),* $(,)?) => {
        $(
            #[tokio::test]
            async fn $case() {
                let Some(provisioner) = $make().await else {
                    $crate::testkit::skipped(&format!("{}: store provisioner not configured", stringify!($case)));
                    return;
                };
                $crate::testkit::store::$case(provisioner).await;
            }
        )*
    };
}

/// Generate one `#[tokio::test]` per case of the directory suite. `$make` is a path to an
/// `async fn() -> Option<D>` where `D: DirectoryUnderTest`.
#[macro_export]
macro_rules! agent_directory_conformance {
    ($make:path) => {
        $crate::agent_directory_conformance!(@cases $make;
            put_entries_are_listed_in_name_order, get_returns_what_was_put,
            the_audience_is_kept_as_the_service_states_it, a_changed_entry_replaces_the_old_one,
            a_removed_entry_is_gone, scopes_do_not_mix,
        );
    };
    (@cases $make:path; $($case:ident),* $(,)?) => {
        $(
            #[tokio::test]
            async fn $case() {
                let Some(directory) = $make().await else {
                    $crate::testkit::skipped(&format!("{}: agent directory not configured", stringify!($case)));
                    return;
                };
                $crate::testkit::directory::$case(directory).await;
            }
        )*
    };
}

/// Generate one `#[tokio::test]` per case of the leader election suite (K7a). `$make` is a path to an
/// `async fn() -> Option<E>` where `E: LeaderElectionUnderTest`; `None` skips the suite, unless
/// `AAP_TEST_REQUIRE_BACKEND=1`, which fails it instead.
#[macro_export]
macro_rules! leader_election_conformance {
    ($make:path) => {
        $crate::leader_election_conformance!(@cases $make;
            one_candidate_holds, the_loser_writes_nothing, never_two_holders,
            a_killed_holder_is_replaced, a_candidate_that_stops_gives_the_lease_up,
            following_reports_the_change, two_names_are_two_elections,
        );
    };
    (@cases $make:path; $($case:ident),* $(,)?) => {
        $(
            #[tokio::test]
            async fn $case() {
                let Some(election) = $make().await else {
                    $crate::testkit::skipped(&format!("{}: leader election not configured", stringify!($case)));
                    return;
                };
                $crate::testkit::leader::$case(election).await;
            }
        )*
    };
}
