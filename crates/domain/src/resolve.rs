//! `resolve`: an `AgentService` and its `AgentConfig` into one `RuntimeSpec` with a digest, and the
//! store it needs. Every variable name, default and rule of the env contract is applied here and
//! nowhere else (§59a, "What each field becomes").

use std::collections::BTreeMap;

use aap_api::{AgentConfig, AgentService, Coder, FsGroupChangePolicy, Github, Topology};
use aap_ports::{
    CnpgRefSpec, CnpgSpec, Container, DeletionPolicy, EnvValue, EnvVar, FileSet, Mount, Network,
    NetworkActivity, OwnerHandle, Peer, PersistentVolume, Probe, ProbeAction, Probes, Resources,
    Role, RuntimeId, RuntimeSpec, SecretRef, Security, Selector, SharedPostgresSpec, Sharing,
    StoreId, StoreKind, StoreSpec, VolumeSource, VolumeSpec, Workload, cnpg_connection,
    shared_postgres_connection,
};
use serde_json::json;

use crate::contract::{self, env, probes, run_pods as rp, sidecar};
use crate::digest::{files_hash8, spec_digest};
use crate::externals::{ActivityExternals, Externals};
use crate::refs::{Origins, materialize};
use crate::run_pods::{ForService, RunPodClass, RunPodSettings};
use crate::validate::{ConfigIssue, check_all};
use crate::{convert, plan};

/// What the controller needs to reconcile one service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedAgent {
    /// The runtime's identity: the service's namespace and name.
    pub id: RuntimeId,
    /// The store's identity: the same.
    pub store_id: StoreId,
    /// What to make. `runtime.digest` is [`digest`](Self::digest).
    pub runtime: RuntimeSpec,
    /// Where the run ledger lives.
    pub store: StoreSpec,
    /// `sha256:<hex>` of what the pods run (see [`spec_digest`](crate::spec_digest)): the digest
    /// the pods are stamped with (`agents.vymalo.com/config-digest`) and
    /// `status.config.digest`, the seed of AgentRevision (§9).
    pub digest: String,
    /// Where clients reach the agent: `spec.interfaces.a2a.publicUrl`, or
    /// `http://<name>.<namespace>.svc:8080/`. Also `PUBLIC_URL` of the processes that serve A2A.
    pub public_url: String,
}

/// Resolve a service and its config.
///
/// The objects the config references and the operator's default image come in `externals`, and are read
/// into the config before anything else (§60a, AD-029): the result is what the **inline** form of the
/// same content gives, variable for variable and digest for digest, so a pod does not know where a
/// model address or an MCP server was written. The digest moves with the content of a referent and
/// with the default image of a config that names none.
///
/// `owner` is the opaque handle of the service the controller got from the object; it goes into the
/// specs unread and is not part of the digest. The same input always gives the same specs and the
/// same digest: nothing here reads a clock, a random number, the environment or the cluster, and
/// nothing is fetched.
///
/// # Errors
///
/// The issues of `validate`, when there are any: nothing is resolved from objects
/// that are not valid, a referent that is missing included.
pub fn resolve(
    service: &AgentService,
    config: &AgentConfig,
    externals: &Externals,
    owner: OwnerHandle,
) -> Result<ResolvedAgent, Vec<ConfigIssue>> {
    let store_name = service.metadata.name.clone().unwrap_or_default();
    resolve_as(service, config, externals, owner, &store_name)
}

/// [`resolve`] for a service whose objects are named by `service.metadata.name` while its run ledger and
/// database stay those of `store_name`. A release revision (R3) is resolved as `<service>-r<n>`, so each
/// revision has workloads, files and a Service of its own, and every revision reads the one store of the service.
pub(crate) fn resolve_as(
    service: &AgentService,
    config: &AgentConfig,
    externals: &Externals,
    owner: OwnerHandle,
    store_name: &str,
) -> Result<ResolvedAgent, Vec<ConfigIssue>> {
    let read = materialize(config, externals);
    resolve_read(service, &read, externals, owner, store_name)
}

/// [`resolve_as`] for a config whose references were read already: the snapshot of a revision (AD-088) is such a config,
/// with the allow-lists its providers gave beside it.
pub(crate) fn resolve_read(
    service: &AgentService,
    read: &crate::refs::Materialized,
    externals: &Externals,
    owner: OwnerHandle,
    store_name: &str,
) -> Result<ResolvedAgent, Vec<ConfigIssue>> {
    check_all(service, read, externals)?;
    let config = &read.config;
    let name = service.metadata.name.clone().unwrap_or_default();
    let namespace = service.metadata.namespace.clone().unwrap_or_default();
    let cx = Cx::new(service, config, &read.origins, &name, &namespace, externals);

    let (store_kind, database) = match (
        &service.spec.store.postgres.secret_ref,
        &service.spec.store.postgres.cnpg,
        &service.spec.store.postgres.shared,
        &service.spec.store.postgres.cnpg_ref,
    ) {
        (Some(r), _, _, _) => {
            let r = SecretRef::new(&r.name, &r.key);
            (StoreKind::Secret(r.clone()), r)
        }
        (None, Some(c), _, _) => (
            StoreKind::Cnpg(CnpgSpec {
                instances: u32::try_from(c.instances).unwrap_or(1),
                size: c.storage.size.0.clone(),
                storage_class: c.storage.storage_class.clone(),
                resources: c
                    .resources
                    .as_ref()
                    .and_then(|r| serde_json::to_value(r).ok()),
                wal_size: c.wal_storage.as_ref().map(|w| w.size.0.clone()),
                wal_storage_class: c.wal_storage.as_ref().and_then(|w| w.storage_class.clone()),
                parameters: c
                    .postgresql
                    .as_ref()
                    .map(|p| p.parameters.clone())
                    .unwrap_or_default(),
            }),
            cnpg_connection(store_name),
        ),
        (None, None, Some(_), _) => {
            let secret = shared_postgres_connection(store_name);
            (
                StoreKind::SharedPostgres(SharedPostgresSpec {
                    secret: secret.clone(),
                }),
                secret,
            )
        }
        (None, None, None, Some(r)) => {
            let secret = r.secret_ref.as_ref().map_or_else(
                || shared_postgres_connection(store_name),
                |s| SecretRef::new(&s.name, &s.key),
            );
            (
                StoreKind::CnpgRef(CnpgRefSpec {
                    cluster: r.cluster.clone(),
                    database: r.database.clone(),
                    secret: secret.clone(),
                }),
                secret,
            )
        }
        // `validate` refused an object with none.
        (None, None, None, None) => {
            return Err(vec![ConfigIssue {
                field: "AgentService spec.store.postgres".to_owned(),
                message: "exactly one of secretRef, cnpg, shared and cnpgRef".to_owned(),
            }]);
        }
    };
    let deletion = match service.spec.deletion_policy {
        aap_api::DeletionPolicy::Retain => DeletionPolicy::Retain,
        aap_api::DeletionPolicy::Delete => DeletionPolicy::Delete,
    };

    let (file_sets, workloads) = cx.workloads(&database).map_err(|issue| vec![issue])?;
    let (allow_from, _) = convert::peers(&service.spec.access.allow_from);
    let selects = workloads
        .iter()
        .find(|w| w.role != Role::Worker)
        .or(workloads.first())
        .map(|w| w.name.clone())
        .unwrap_or_default();

    let mut runtime = RuntimeSpec {
        owner: owner.clone(),
        deletion,
        digest: String::new(),
        suspend: service.spec.suspend,
        workloads,
        file_sets,
        network: Network {
            port: plan::service_port(config),
            selects,
            allow_from,
            // Only an A2A image says where its card is; an adam process serves it at the fixed path
            // (the provider's default), so no existing digest moves.
            card_path: plan::a2a(config).map(|a| a.card_path.clone()),
            activity: cx.activity.map(|a| NetworkActivity {
                port: a.port(),
                from: operator_peer(a),
            }),
            // The switch is the controller's (AD-058 P3a-2): a resolved spec routes to the workload.
            route_to: None,
            direct: false,
            activator: None,
            front: None,
        },
        run_pods: cx.run_pods_spec().map_err(|issue| vec![issue])?,
    };
    let digest = spec_digest(&runtime);
    runtime.digest.clone_from(&digest);

    Ok(ResolvedAgent {
        id: RuntimeId::new(&namespace, &name),
        store_id: StoreId::new(&namespace, store_name),
        runtime,
        store: StoreSpec {
            owner,
            deletion,
            kind: store_kind,
        },
        digest,
        public_url: cx.public_url,
    })
}

/// The one peer that may reach the activity listener: the operator's pods, in the operator's namespace, as a **single**
/// entry that holds both selectors (two entries would let either through).
fn operator_peer(a: &ActivityExternals) -> Peer {
    Peer {
        namespaces: Some(Selector {
            match_labels: BTreeMap::from([(
                "kubernetes.io/metadata.name".to_owned(),
                a.operator_peer().namespace.clone(),
            )]),
            match_expressions: Vec::new(),
        }),
        pods: Some(Selector {
            match_labels: a.operator_peer().pod_labels.clone(),
            match_expressions: Vec::new(),
        }),
        cidr: None,
    }
}

fn lit(name: &str, value: impl Into<String>) -> EnvVar {
    EnvVar::literal(name, value)
}

/// What `resolve` answers where `validate` has already refused the input. It is not reached from an
/// object `validate` let through; if it ever is, the answer is a refusal that names the field, never
/// a default that starts an agent half-made.
fn refused(field: &str, message: &str) -> ConfigIssue {
    ConfigIssue {
        field: field.to_owned(),
        message: message.to_owned(),
    }
}

/// What every step of the resolution reads.
struct Cx<'a> {
    service: &'a AgentService,
    /// The config with its references read (see [`materialize`]).
    config: &'a AgentConfig,
    /// Where the servers of `config` came from: a provider's `tools` is written to the MCP file.
    origins: &'a Origins,
    name: &'a str,
    /// The namespace of the service: where its run pods' egress proxy is.
    namespace: String,
    /// The adam-rs block, when the harness is adam-rs.
    adam: Option<&'a aap_api::Adam>,
    coder: Option<&'a Coder>,
    placement: String,
    public_url: String,
    /// The agent is the coder (`ADAM_PROFILE=coder`: it has the coder's variables and a workspace).
    is_coder: bool,
    /// The run pods the config asks for, with the deployment's side of them (slice D15).
    run: Option<Run<'a>>,
    /// The deployment's ceiling of the access tier (K1).
    max_tier: aap_api::AccessTierCap,
    /// The text of the model's profile file (`MODEL_ALIASES_FILE`), when the `ModelEndpoint` of the agent's model gives the
    /// model a wire (adam-rs ADR 0063): see [`model_profiles`].
    model_profiles: Option<String>,
    /// The `RuntimeClass` of every agent's pod (K14a, AD-052): the deployment's, empty for none.
    agent_runtime_class: Option<String>,
    /// The activity listener this agent gets, when it gets one (AD-058, ANR-1030a; see [`plan::activity`]).
    activity: Option<&'a ActivityExternals>,
}

/// The model's profile file (adam-rs ADR 0063 and 0064, `MODEL_ALIASES_FILE`), or `None` when there is none to write: the agent's
/// model must come from a `ModelEndpoint` whose `reasoning` entry for the model's alias names a `wire`. The levels are the
/// entry's (lowest first, as adam sorts them), the wire and the budgets are the entry's, and `reasoningEffort` is the level the
/// agent picked (`model.reasoningEffort`), which `validate` held to one of the levels. The shape is the chart's
/// (`config.modelProfiles`): `{"profiles": {"<model id>": {...}}}`, JSON.
pub(crate) fn model_profiles(
    config: &AgentConfig,
    origins: &Origins,
    externals: &Externals,
) -> Option<String> {
    if let Some(text) = &origins.recorded_profiles {
        return Some(text.clone());
    }
    let model = config.spec.model.as_ref()?;
    let endpoint = externals
        .model_endpoints
        .get(origins.endpoint.as_deref()?)?;
    let entry = endpoint.spec.reasoning.get(&model.model)?;
    let wire = entry.wire?;
    if entry.efforts.is_empty() {
        return None;
    }
    let mut levels = entry.efforts.clone();
    levels.sort_unstable();
    levels.dedup();
    let mut profile = serde_json::Map::new();
    profile.insert(
        "reasoningEfforts".to_owned(),
        serde_json::json!(levels.iter().map(|l| l.as_str()).collect::<Vec<_>>()),
    );
    profile.insert("reasoningWire".to_owned(), serde_json::json!(wire.as_str()));
    if !entry.budgets.is_empty() {
        let budgets: serde_json::Map<String, serde_json::Value> = entry
            .budgets
            .iter()
            .map(|(level, tokens)| (level.as_str().to_owned(), serde_json::json!(tokens.0)))
            .collect();
        profile.insert("reasoningBudgets".to_owned(), budgets.into());
    }
    if let Some(level) = model.reasoning_effort {
        profile.insert(
            "reasoningEffort".to_owned(),
            serde_json::json!(level.as_str()),
        );
    }
    let doc = serde_json::json!({ "profiles": { model.model.clone(): profile } });
    let mut text = serde_json::to_string_pretty(&doc).ok()?;
    text.push('\n');
    Some(text)
}

/// What the config asks of run pods and the deployment gives: the settings, and the class chosen.
struct Run<'a> {
    settings: &'a RunPodSettings,
    class: &'a RunPodClass,
}

impl<'a> Cx<'a> {
    fn new(
        service: &'a AgentService,
        config: &'a AgentConfig,
        origins: &'a Origins,
        name: &'a str,
        namespace: &str,
        externals: &'a Externals,
    ) -> Self {
        let configured = service
            .spec
            .interfaces
            .a2a
            .public_url
            .as_deref()
            .filter(|u| !u.is_empty());
        let adam = plan::adam(config);
        Self {
            max_tier: externals.max_access_tier,
            model_profiles: adam.and_then(|_| model_profiles(config, origins, externals)),
            agent_runtime_class: externals.agent_runtime_class.clone(),
            activity: plan::activity(config, externals),
            service,
            config,
            origins,
            name,
            namespace: namespace.to_owned(),
            adam,
            coder: adam.and_then(|a| a.coder.as_ref()),
            placement: plan::placement(config),
            public_url: configured.map_or_else(
                || plan::default_public_url(name, namespace, plan::service_port(config)),
                str::to_owned,
            ),
            is_coder: adam.is_some_and(aap_api::Adam::is_coder),
            // `validate` refused a config that asks for run pods the deployment does not give: there is no
            // run, and `run_pods_spec` says so if it is ever asked.
            run: plan::run_pods(config)
                .zip(externals.run_pods.as_ref())
                .and_then(|(asked, settings)| {
                    settings
                        .classes
                        .get(&asked.size_class)
                        .map(|class| Run { settings, class })
                }),
        }
    }

    /// The text of `adam.yaml` (AD-083), or `None` when the config sets nothing the operator owns as a key of it.
    /// Today those are `model.auth`, `model.wire` and, with `auth: device`, `model.oauth` (issuer, public client, scope: free text, written as
    /// quoted strings). There is no secret: a secret key of the file would have to be a `${VAR}` reference to a variable the operator
    /// already sets.
    fn adam_yaml(&self) -> Option<String> {
        let model = self.config.spec.model.as_ref()?;
        let mut keys = String::new();
        if let Some(auth) = model.auth {
            keys.push_str(&format!("  auth: {}\n", auth.as_str()));
        }
        if let Some(wire) = model.wire {
            keys.push_str(&format!("  wire: {}\n", wire.as_str()));
        }
        // The sign-in of `auth: device`: free text, so each value is a JSON string, which is a YAML double-quoted
        // scalar too. A public client and an issuer: nothing here is a secret.
        if let Some(oauth) = &model.oauth {
            let quoted = |text: &str| serde_json::to_string(text).unwrap_or_default();
            keys.push_str("  oauth:\n");
            keys.push_str(&format!("    issuer: {}\n", quoted(oauth.issuer.trim())));
            keys.push_str(&format!(
                "    client_id: {}\n",
                quoted(oauth.client_id.trim())
            ));
            if let Some(scope) = &oauth.scope {
                keys.push_str(&format!("    scope: {}\n", quoted(scope.trim())));
            }
        }
        if keys.is_empty() {
            return None;
        }
        Some(format!(
            "# Written by the another-agentic-platform operator from the AgentConfig (AD-083, AD-084). Edit the AgentConfig, not this file.\n\
             # It holds settings only: every secret stays a variable of the pod.\n\
             model:\n{keys}"
        ))
    }

    /// The file sets and the workloads: the workers (or the one process that is everything) first,
    /// then the front of `split`.
    fn workloads(
        &self,
        database: &SecretRef,
    ) -> Result<(Vec<FileSet>, Vec<Workload>), ConfigIssue> {
        // A bring-your-own A2A image (AD-054): one server, the image's own entrypoint, the variables
        // the config lists, and nothing of adam's.
        if let Some(a2a) = plan::a2a(self.config) {
            return Ok((Vec::new(), vec![self.a2a_workload(a2a)?]));
        }
        let Some(adam) = self.adam else {
            return Err(refused(
                "AgentConfig spec.harness",
                "no adam-rs block, and no a2a image: the harness names neither",
            ));
        };
        let mut file_sets = Vec::new();

        // The folder: inline files become an immutable, content-named set; a ConfigMap of the
        // user's is mounted as it is.
        let folder_volume = adam.agent.folder.as_ref().map(|f| {
            let source = match (&f.files, &f.config_map_ref) {
                (Some(files), _) => {
                    let set = format!("{}-agent-{}", self.name, files_hash8(files));
                    file_sets.push(FileSet {
                        name: set.clone(),
                        files: files.clone(),
                        immutable: true,
                    });
                    VolumeSource::Files {
                        file_set: set,
                        mode: contract::FILES_MODE,
                    }
                }
                (None, Some(r)) => VolumeSource::ExternalFiles {
                    name: r.name.clone(),
                    mode: contract::FILES_MODE,
                },
                // `validate` refused a folder with neither.
                (None, None) => {
                    return Err(refused(
                        "AgentConfig spec.harness.adam.agent.folder",
                        "exactly one of files and configMapRef",
                    ));
                }
            };
            Ok(VolumeSpec {
                name: contract::AGENT_FOLDER_VOLUME.to_owned(),
                source,
            })
        });
        let folder_volume = folder_volume.transpose()?;

        // The extra MCP servers: one file of `${VAR}` references, never a value.
        let mcp_volume = if self.config.spec.tools.mcp_servers.is_empty() {
            None
        } else {
            let set = format!("{}-mcp", self.name);
            let mut text = serde_json::to_string_pretty(&self.mcp_json()?).unwrap_or_default();
            text.push('\n');
            file_sets.push(FileSet {
                name: set.clone(),
                files: BTreeMap::from([(contract::EXTRA_MCP_FILE_NAME.to_owned(), text)]),
                immutable: false,
            });
            Some(VolumeSpec {
                name: contract::EXTRA_MCP_VOLUME.to_owned(),
                source: VolumeSource::Files {
                    file_set: set,
                    mode: contract::FILES_MODE,
                },
            })
        };

        // adam's configuration file (AD-083): the settings the operator owns as keys of `/etc/adam/adam.yaml`, never a
        // variable. Nothing to say is no file, and the pods are as they were. Content-named, so a change is a new
        // ConfigMap and a rollout. Never a secret: every secret stays a Secret key behind a variable.
        let config_volume = self.adam_yaml().map(|text| {
            let files = BTreeMap::from([(contract::ADAM_CONFIG_FILE_NAME.to_owned(), text)]);
            let set = format!("{}-config-{}", self.name, files_hash8(&files));
            file_sets.push(FileSet {
                name: set.clone(),
                files,
                immutable: true,
            });
            VolumeSpec {
                name: contract::ADAM_CONFIG_VOLUME.to_owned(),
                source: VolumeSource::Files {
                    file_set: set,
                    mode: contract::FILES_MODE,
                },
            }
        });

        // The profile of the model (adam-rs ADR 0063): the levels the `ModelEndpoint` declares, the wire they are sent in and the
        // agent's own level, as the file adam reads at startup (`MODEL_ALIASES_FILE`). Content-named, so a change is a rollout.
        let profiles_volume = self.model_profiles.as_ref().map(|text| {
            let files =
                BTreeMap::from([(contract::MODEL_PROFILES_FILE_NAME.to_owned(), text.clone())]);
            let set = format!("{}-model-profiles-{}", self.name, files_hash8(&files));
            file_sets.push(FileSet {
                name: set.clone(),
                files,
                immutable: true,
            });
            VolumeSpec {
                name: contract::MODEL_PROFILES_VOLUME.to_owned(),
                source: VolumeSource::Files {
                    file_set: set,
                    mode: contract::FILES_MODE,
                },
            }
        });

        // The pod every run pod is made from: adam reads it at startup, so a changed one is a rollout (it is in
        // the digest as a file set is), and only the workers read it.
        let run_volume = match &self.run {
            Some(run) => {
                let mut text = serde_json::to_string_pretty(&self.run_service(run)?.template())
                    .unwrap_or_default();
                text.push('\n');
                let set = format!("{}-run-pod", self.name);
                file_sets.push(FileSet {
                    name: set.clone(),
                    files: BTreeMap::from([(
                        contract::run_pods::TEMPLATE_FILE_NAME.to_owned(),
                        text,
                    )]),
                    immutable: false,
                });
                Some(VolumeSpec {
                    name: contract::run_pods::TEMPLATE_VOLUME.to_owned(),
                    source: VolumeSource::Files {
                        file_set: set,
                        mode: contract::FILES_MODE,
                    },
                })
            }
            None => None,
        };

        let scaling = &self.service.spec.scaling;
        let workers = u32::try_from(scaling.workers).unwrap_or(1);
        let mut workloads = Vec::new();
        match scaling.topology {
            Topology::Combined => workloads.push(self.workload(
                Role::All,
                self.name.to_owned(),
                workers,
                database,
                folder_volume.as_ref(),
                config_volume.as_ref(),
                mcp_volume.as_ref(),
                run_volume.as_ref(),
                profiles_volume.as_ref(),
            )?),
            Topology::Split => {
                workloads.push(self.workload(
                    Role::Worker,
                    self.name.to_owned(),
                    workers,
                    database,
                    folder_volume.as_ref(),
                    config_volume.as_ref(),
                    mcp_volume.as_ref(),
                    run_volume.as_ref(),
                    profiles_volume.as_ref(),
                )?);
                let replicas =
                    u32::try_from(scaling.front.as_ref().map_or(1, |f| f.replicas)).unwrap_or(1);
                workloads.push(self.workload(
                    Role::ControlPlane,
                    format!("{}-front", self.name),
                    replicas,
                    database,
                    folder_volume.as_ref(),
                    config_volume.as_ref(),
                    None,
                    None,
                    None,
                )?);
            }
        }
        Ok((file_sets, workloads))
    }

    /// The one workload of a bring-your-own A2A image (AD-054): no command and no args (the image's
    /// entrypoint), the variables the config lists and no other, no volume, no sidecar, and the probes
    /// on the image's own health path.
    fn a2a_workload(&self, a2a: &aap_api::A2a) -> Result<Workload, ConfigIssue> {
        let spec = &self.config.spec;
        let port = u16::try_from(a2a.port)
            .ok()
            .filter(|p| *p != 0)
            .ok_or_else(|| {
                refused(
                    "AgentConfig spec.harness.a2a.port",
                    "a port number, 1 to 65535",
                )
            })?;
        let mut names = std::collections::BTreeSet::new();
        let mut env = Vec::with_capacity(a2a.env.len());
        for (i, e) in a2a.env.iter().enumerate() {
            if !names.insert(e.name.as_str()) {
                return Err(refused(
                    &format!("AgentConfig spec.harness.a2a.env[{i}].name"),
                    "two variables of the image have this name",
                ));
            }
            let var = match (&e.value, &e.secret_key_ref) {
                (Some(value), None) => EnvVar::literal(&e.name, value),
                (None, Some(r)) => EnvVar::secret(&e.name, SecretRef::new(&r.name, &r.key)),
                _ => {
                    return Err(refused(
                        &format!("AgentConfig spec.harness.a2a.env[{i}]"),
                        "exactly one of value and secretKeyRef",
                    ));
                }
            };
            env.push(var);
        }
        // The service's A2A token: the config names the Secret and the key, and the platform's registry contract
        // (`AGENT_REGISTRY_AGENT_TOKEN`) is that a listed agent accepts it. It is the one variable an a2a image gets
        // without naming it, because the service named it: without it a listed agent could never be called.
        if let Some(r) = &self.service.spec.interfaces.a2a.bearer_tokens_secret_ref {
            env.push(EnvVar::secret(
                env::A2A_BEARER_TOKENS,
                SecretRef::new(&r.name, &r.key),
            ));
        }
        let http = |period, timeout, failures| Probe {
            action: ProbeAction::Http {
                path: a2a.health_path.clone(),
            },
            period_secs: period,
            timeout_secs: timeout,
            failure_threshold: failures,
        };
        let container = Container {
            name: contract::AGENT_CONTAINER.to_owned(),
            image: a2a.image.reference.clone(),
            command: Vec::new(),
            args: Vec::new(),
            env,
            port: Some(port),
            mounts: Vec::new(),
            probes: Probes {
                startup: Some(http(
                    probes::STARTUP_PERIOD,
                    None,
                    Some(probes::STARTUP_FAILURES),
                )),
                liveness: None,
                readiness: Some(http(
                    probes::READINESS_PERIOD,
                    Some(probes::READINESS_TIMEOUT),
                    None,
                )),
            },
            resources: convert::resources(spec.environment.resources.as_ref()).0,
            read_only_root_filesystem: false,
            // An A2A image never gets the listener: it never sleeps (AD-058).
            activity_port: None,
        };
        Ok(Workload {
            name: self.name.to_owned(),
            role: Role::All,
            replicas: u32::try_from(self.service.spec.scaling.workers)
                .unwrap_or(1)
                .max(1),
            stable_identity: false,
            container,
            sidecars: Vec::new(),
            volumes: Vec::new(),
            security: self.security(),
            termination_grace_secs: spec
                .environment
                .termination_grace_period_seconds
                .and_then(|s| u32::try_from(s).ok()),
            min_available: None,
            service_account: None,
            runtime_class_name: self.agent_runtime_class.clone(),
            placement: None,
        })
    }

    /// What the template and the provider's run-pod objects are made from, for this service.
    fn run_service<'r>(&'r self, run: &'r Run<'a>) -> Result<ForService<'r>, ConfigIssue> {
        let spec = &self.config.spec;
        let tools_image = spec
            .environment
            .image
            .as_ref()
            .map(|i| i.reference.as_str())
            .ok_or_else(|| {
                refused(
                    "AgentConfig spec.environment.image",
                    "no image, and no default was applied",
                )
            })?;
        // `validate` refused run pods with no work volume.
        let work = plan::work_volume(self.config).ok_or_else(|| {
            refused(
                "AgentConfig spec.environment.volumes",
                "run pods need the coder's work volume",
            )
        })?;
        // The claim a run pod mounts: the shared claim of a ReadWriteMany volume, or the claim the StatefulSet makes
        // for the first worker (`<volume>-<workload>-0`), which only that worker's node has attached.
        let per_replica = work.source.persistent.per_replica;
        let claim = if per_replica {
            format!("{}-{}-0", work.name, self.name)
        } else {
            format!("{}-{}", self.name, work.name)
        };
        Ok(ForService {
            service: self.name,
            namespace: &self.namespace,
            workload: self.name,
            settings: run.settings,
            class: run.class,
            tools_image,
            security: self.security(),
            mount_path: &work.mount_path,
            claim,
            cache_claim: spec
                .environment
                .cache
                .as_ref()
                .map(|c| c.existing_claim.as_str()),
            beside_the_coder: per_replica,
        })
    }

    /// The run pods of the runtime spec, if the config asks for them.
    fn run_pods_spec(&self) -> Result<Option<aap_ports::RunPods>, ConfigIssue> {
        if plan::run_pods(self.config).is_none() {
            return Ok(None);
        }
        let Some(run) = &self.run else {
            return Err(refused(
                "AgentConfig spec.harness.adam.coder.runPods",
                "the deployment gives no run pods, or no such size class",
            ));
        };
        Ok(Some(self.run_service(run)?.spec()))
    }

    /// The pod's security context, from the config.
    fn security(&self) -> Security {
        let sec = &self.config.spec.security;
        Security {
            run_as_user: sec.run_as_user.unwrap_or(contract::DEFAULT_ID),
            run_as_group: sec.run_as_group.unwrap_or(contract::DEFAULT_ID),
            fs_group: sec.fs_group.unwrap_or(contract::DEFAULT_ID),
            fs_group_change_policy: sec.fs_group_change_policy.map(|p| match p {
                FsGroupChangePolicy::OnRootMismatch => {
                    aap_ports::FsGroupChangePolicy::OnRootMismatch
                }
                FsGroupChangePolicy::Always => aap_ports::FsGroupChangePolicy::Always,
            }),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn workload(
        &self,
        role: Role,
        name: String,
        replicas: u32,
        database: &SecretRef,
        folder: Option<&VolumeSpec>,
        config: Option<&VolumeSpec>,
        mcp: Option<&VolumeSpec>,
        run_pods: Option<&VolumeSpec>,
        profiles: Option<&VolumeSpec>,
    ) -> Result<Workload, ConfigIssue> {
        let spec = &self.config.spec;
        let runs_workers = role.runs_workers();
        // `validate` refused a config with no image and no default to take: `materialize` has put the
        // operator's default where the config named none.
        let image = spec
            .environment
            .image
            .as_ref()
            .map(|i| i.reference.clone())
            .ok_or_else(|| {
                refused(
                    "AgentConfig spec.environment.image",
                    "no image, and no default was applied",
                )
            })?;

        // Volumes and mounts. A control plane serves the card and starts runs: it has the folder
        // (every role reads it) and nothing else.
        let mut volumes: Vec<VolumeSpec> = Vec::new();
        let mut mounts: Vec<Mount> = Vec::new();
        if runs_workers {
            for v in &spec.environment.volumes {
                volumes.push(VolumeSpec {
                    name: v.name.clone(),
                    source: VolumeSource::Persistent(PersistentVolume {
                        size: v.source.persistent.size.0.clone(),
                        storage_class: v.source.persistent.storage_class.clone(),
                        sharing: if v.source.persistent.per_replica {
                            Sharing::PerReplica
                        } else {
                            Sharing::Shared
                        },
                    }),
                });
                mounts.push(Mount {
                    volume: v.name.clone(),
                    path: v.mount_path.clone(),
                    read_only: false,
                    sub_path: None,
                });
            }
            // The shared package cache: where the image keeps the caches of npm, pnpm and cargo.
            if let Some(cache) = &spec.environment.cache {
                volumes.push(VolumeSpec {
                    name: contract::CACHE_VOLUME.to_owned(),
                    source: VolumeSource::ExistingClaim {
                        name: cache.existing_claim.clone(),
                    },
                });
                mounts.push(Mount {
                    volume: contract::CACHE_VOLUME.to_owned(),
                    path: contract::CACHE_DIR.to_owned(),
                    read_only: false,
                    sub_path: None,
                });
            }
        }
        // The projected tokens of the agent's own account, for an audience of the deployment's PKI (AD-063): one file each, in the
        // agent container alone, in every role that runs the agent process.
        for t in &spec.environment.audience_tokens {
            volumes.push(VolumeSpec {
                name: t.name.clone(),
                source: VolumeSource::AudienceToken(aap_ports::AudienceToken {
                    audience: t.audience.clone(),
                    expiration_secs: t.expiration_seconds,
                }),
            });
            mounts.push(Mount {
                volume: t.name.clone(),
                path: t.mount_path.clone(),
                read_only: true,
                sub_path: None,
            });
        }
        if let Some(f) = folder {
            volumes.push(f.clone());
            mounts.push(Mount {
                volume: f.name.clone(),
                path: contract::AGENT_DIR.to_owned(),
                read_only: true,
                sub_path: None,
            });
        }
        // adam's configuration file: one file at adam's default path, in every process of the agent (a front reads
        // it too: it is how this deployment runs adam, and the front is adam).
        if let Some(c) = config {
            volumes.push(c.clone());
            mounts.push(Mount {
                volume: c.name.clone(),
                path: contract::ADAM_CONFIG_FILE.to_owned(),
                read_only: true,
                sub_path: Some(contract::ADAM_CONFIG_FILE_NAME.to_owned()),
            });
        }
        if runs_workers {
            if let Some(m) = mcp {
                volumes.push(m.clone());
                mounts.push(Mount {
                    volume: m.name.clone(),
                    path: contract::EXTRA_MCP_DIR.to_owned(),
                    read_only: true,
                    sub_path: None,
                });
            }
            // The model's profile: one file at the chart's path, in the pods that run workers.
            if let Some(p) = profiles {
                volumes.push(p.clone());
                mounts.push(Mount {
                    volume: p.name.clone(),
                    path: contract::MODEL_PROFILES_FILE.to_owned(),
                    read_only: true,
                    sub_path: Some(contract::MODEL_PROFILES_FILE_NAME.to_owned()),
                });
            }
            if let Some(t) = run_pods {
                volumes.push(t.clone());
                mounts.push(Mount {
                    volume: t.name.clone(),
                    path: contract::run_pods::TEMPLATE_DIR.to_owned(),
                    read_only: true,
                    sub_path: None,
                });
            }
            // Run pods: the account's credentials are the coder container's alone (the pod mounts no token by itself),
            // and the git sandbox's socket is shared with the sidecar below.
            if let Some(run) = &self.run {
                let service = self.run_service(run)?;
                volumes.extend(service.volumes());
                mounts.extend(service.agent_mounts());
            }
            // The coder's references file: one key as one file, read-only, named by the key (adam adds it to the agent's own
            // `references:` and reads it at start, so a change of its content is a restart, not a rollout).
            if let Some(refs) = self.coder.and_then(|c| c.references.as_ref()) {
                let source = match (&refs.config_map_key_ref, &refs.secret_key_ref) {
                    (Some(c), None) => VolumeSource::ExternalFile {
                        name: c.name.clone(),
                        key: c.key.clone(),
                        file: c.key.clone(),
                        mode: contract::FILES_MODE,
                    },
                    (None, Some(s)) => VolumeSource::SecretFile {
                        secret: SecretRef::new(&s.name, &s.key),
                        file: s.key.clone(),
                        mode: contract::KEY_MODE,
                    },
                    // `validate` refused a references file that is neither or both.
                    _ => {
                        return Err(refused(
                            "AgentConfig spec.harness.adam.coder.references",
                            "exactly one of configMapKeyRef and secretKeyRef",
                        ));
                    }
                };
                volumes.push(VolumeSpec {
                    name: contract::REFERENCES_VOLUME.to_owned(),
                    source,
                });
                mounts.push(Mount {
                    volume: contract::REFERENCES_VOLUME.to_owned(),
                    path: contract::REFERENCES_DIR.to_owned(),
                    read_only: true,
                    sub_path: None,
                });
            }
            if let Some(app) = self.github_app() {
                volumes.push(VolumeSpec {
                    name: contract::GITHUB_APP_VOLUME.to_owned(),
                    source: VolumeSource::SecretFile {
                        secret: SecretRef::new(
                            &app.private_key_secret_ref.name,
                            &app.private_key_secret_ref.key,
                        ),
                        file: contract::GITHUB_APP_KEY_FILE.to_owned(),
                        mode: contract::KEY_MODE,
                    },
                });
                mounts.push(Mount {
                    volume: contract::GITHUB_APP_VOLUME.to_owned(),
                    path: contract::GITHUB_APP_DIR.to_owned(),
                    read_only: true,
                    sub_path: None,
                });
            }
        }

        // The private CA's certificates, in every role: a worker calls tool servers with them, a server checks signed calls.
        if let Some(ca) = self.coder.and_then(|c| c.ca_bundle.as_ref()) {
            volumes.push(VolumeSpec {
                name: contract::CA_BUNDLE_VOLUME.to_owned(),
                source: VolumeSource::ExternalFile {
                    name: ca.name.clone(),
                    key: ca.key.clone(),
                    file: ca.key.clone(),
                    mode: contract::FILES_MODE,
                },
            });
            mounts.push(Mount {
                volume: contract::CA_BUNDLE_VOLUME.to_owned(),
                path: contract::CA_BUNDLE_DIR.to_owned(),
                read_only: true,
                sub_path: None,
            });
        }

        // The card's signing key: one file of a Secret, read-only, in the processes that serve A2A (never a worker of `split`),
        // as the chart mounts it (`coder.a2aCardSigningDir`). The Secret is the namespace's own: the operator reads none.
        if role != Role::Worker
            && let Some(signing) = &self.service.spec.interfaces.a2a.card_signing
        {
            let key = &signing.private_key_secret_ref;
            volumes.push(VolumeSpec {
                name: contract::CARD_SIGNING_VOLUME.to_owned(),
                source: VolumeSource::SecretFile {
                    secret: SecretRef::new(&key.name, &key.key),
                    file: contract::CARD_SIGNING_KEY_FILE.to_owned(),
                    mode: contract::KEY_MODE,
                },
            });
            mounts.push(Mount {
                volume: contract::CARD_SIGNING_VOLUME.to_owned(),
                path: contract::CARD_SIGNING_DIR.to_owned(),
                read_only: true,
                sub_path: None,
            });
        }

        let env = self.env(role, database)?;
        let stable_identity = volumes.iter().any(|v| {
            matches!(&v.source, VolumeSource::Persistent(p) if p.sharing == Sharing::PerReplica)
        }) || env.iter().any(|e| e.value == EnvValue::PodName);

        let http = |period, timeout, failures| Probe {
            action: ProbeAction::Http {
                path: contract::HEALTHZ.to_owned(),
            },
            period_secs: period,
            timeout_secs: timeout,
            failure_threshold: failures,
        };
        let resources = if runs_workers {
            convert::resources(spec.environment.resources.as_ref()).0
        } else {
            Resources {
                requests: BTreeMap::from([
                    ("cpu".to_owned(), contract::front::REQUEST_CPU.to_owned()),
                    (
                        "memory".to_owned(),
                        contract::front::REQUEST_MEMORY.to_owned(),
                    ),
                ]),
                limits: BTreeMap::from([(
                    "memory".to_owned(),
                    contract::front::LIMIT_MEMORY.to_owned(),
                )]),
            }
        };
        let container = Container {
            name: contract::AGENT_CONTAINER.to_owned(),
            image: image.clone(),
            command: if self.is_coder {
                Vec::new()
            } else {
                contract::ADAM_AGENT_COMMAND.map(str::to_owned).to_vec()
            },
            args: Vec::new(),
            env,
            port: Some(contract::PORT),
            mounts,
            probes: Probes {
                startup: Some(http(
                    probes::STARTUP_PERIOD,
                    None,
                    Some(probes::STARTUP_FAILURES),
                )),
                liveness: Some(http(
                    probes::LIVENESS_PERIOD,
                    Some(probes::LIVENESS_TIMEOUT),
                    Some(probes::LIVENESS_FAILURES),
                )),
                readiness: Some(http(
                    probes::READINESS_PERIOD,
                    Some(probes::READINESS_TIMEOUT),
                    None,
                )),
            },
            resources,
            read_only_root_filesystem: false,
            // The selected workload's agent container alone: the one that serves A2A (the front with `split`,
            // the one process otherwise), never a worker of a split service and never a sidecar.
            activity_port: self
                .activity
                .filter(|_| role != Role::Worker)
                .map(ActivityExternals::port),
        };

        // The sidecars of every process that runs workers: the git sandbox first (run pods), then the GitHub MCP server
        // (on loopback). Native sidecars start in this order and stop in the reverse one.
        let mut sidecars = Vec::new();
        if runs_workers && let Some(run) = &self.run {
            sidecars.push(self.run_service(run)?.git_sandbox(&image));
        }
        sidecars.extend(match &spec.tools.github_mcp {
            Some(g) if g.sidecar && runs_workers => {
                let port = u16::try_from(g.port).unwrap_or(sidecar::DEFAULT_PORT);
                let (command, args) = sidecar::command_and_args(port);
                let env = g
                    .host
                    .as_deref()
                    .filter(|h| !h.is_empty())
                    .map(|h| vec![EnvVar::literal(env::GITHUB_HOST, h)])
                    .unwrap_or_default();
                vec![Container {
                    name: sidecar::NAME.to_owned(),
                    image,
                    command,
                    args,
                    env,
                    port: None,
                    mounts: Vec::new(),
                    probes: Probes {
                        startup: Some(Probe {
                            action: ProbeAction::Exec {
                                command: sidecar::startup_probe_command(port),
                            },
                            period_secs: sidecar::STARTUP_PERIOD,
                            timeout_secs: None,
                            failure_threshold: Some(sidecar::STARTUP_FAILURES),
                        }),
                        liveness: None,
                        readiness: None,
                    },
                    resources: Resources {
                        requests: BTreeMap::from([
                            ("cpu".to_owned(), sidecar::REQUEST_CPU.to_owned()),
                            ("memory".to_owned(), sidecar::REQUEST_MEMORY.to_owned()),
                        ]),
                        limits: BTreeMap::from([(
                            "memory".to_owned(),
                            sidecar::LIMIT_MEMORY.to_owned(),
                        )]),
                    },
                    read_only_root_filesystem: false,
                    activity_port: None,
                }]
            }
            _ => Vec::new(),
        });

        let front_replicas = role == Role::ControlPlane && replicas > 1;
        Ok(Workload {
            name,
            role,
            replicas,
            stable_identity,
            container,
            sidecars,
            volumes,
            security: self.security(),
            termination_grace_secs: if runs_workers {
                spec.environment
                    .termination_grace_period_seconds
                    .and_then(|s| u32::try_from(s).ok())
            } else {
                Some(contract::front::TERMINATION_GRACE_SECS)
            },
            min_available: front_replicas.then_some(contract::front::MIN_AVAILABLE),
            // Only the workers make run pods; they hold the token of the account that may.
            service_account: ((runs_workers && self.run.is_some())
                || !spec.environment.audience_tokens.is_empty())
            .then(|| self.name.to_owned()),
            runtime_class_name: self.agent_runtime_class.clone(),
            // Only the workers hold the volume their run pods mount; a front makes none and may go anywhere.
            placement: match &self.run {
                Some(run) if runs_workers => self.run_service(run)?.placement_of_the_coder(),
                _ => None,
            },
        })
    }

    fn github_app(&self) -> Option<&'a aap_api::GithubApp> {
        match self.coder.map(|c| &c.github) {
            Some(Github { app: Some(app), .. }) => Some(app),
            _ => None,
        }
    }

    /// The environment of one process, by role. Order is fixed: the contract's variables, then
    /// `extraEnv`, then the Secret-backed ones.
    fn env(&self, role: Role, database: &SecretRef) -> Result<Vec<EnvVar>, ConfigIssue> {
        let spec = &self.config.spec;
        let Some(adam) = self.adam else {
            return Err(refused(
                "AgentConfig spec.harness",
                "no adam-rs block: the harness is not adam-rs",
            ));
        };
        let runs_workers = role.runs_workers();
        let serves_a2a = role != Role::Worker;
        let mut e: Vec<EnvVar> = Vec::new();
        // The image has one binary, `adam-agent`; this names the coder profile it runs (adam-rs ADR 0109), first, as the
        // chart does.
        if self.is_coder {
            e.push(lit(env::ADAM_PROFILE, contract::PROFILE_CODER));
        }
        e.push(lit(env::LISTEN_ADDR, contract::LISTEN_ADDR));

        // Where the coder works. WORKER_ID is the pod name when runs are pinned to a worker.
        if self.is_coder && runs_workers {
            if let Some(work) = plan::work_volume(self.config) {
                e.push(lit(env::WORKSPACE_ROOT, &work.mount_path));
            }
            if !self.placement.is_empty() {
                e.push(lit(env::WORKSPACE_PLACEMENT, &self.placement));
            }
            // A pinned run stays with the worker of that name, and a run pod is annotated with it: with run pods on,
            // the pod name is the worker's identity whatever the placement.
            if plan::pins_runs(&self.placement) || self.run.is_some() {
                e.push(EnvVar {
                    name: env::WORKER_ID.to_owned(),
                    value: EnvValue::PodName,
                });
            }
        }
        match (self.service.spec.scaling.topology, role) {
            (Topology::Split, Role::Worker) => e.push(lit(env::ROLE, "worker")),
            (Topology::Split, Role::ControlPlane) => e.push(lit(env::ROLE, "control-plane")),
            _ => {}
        }
        if serves_a2a {
            e.push(lit(env::PUBLIC_URL, &self.public_url));
        }
        // Every role reads the cap: the control plane declares the tiers up to it and refuses a
        // higher one, a worker's tools check it again. Nothing is set for the default (`auto`).
        // K1: the variable is the lower of the config's tier (or the default, `auto`) and the deployment's ceiling. `validate`
        // refused a config above the ceiling, so the ceiling only matters when the config names none: then it is `auto`, which
        // is the coder's own default and is not written, unless the ceiling is lower (the chart renders nothing for that, as it
        // has no ceiling: the one intended difference of the parity goldens).
        if self.is_coder {
            let asked = self.coder.and_then(|c| c.max_access_tier);
            let effective = asked.unwrap_or_default().min(self.max_tier);
            if asked.is_some() || effective != aap_api::AccessTierCap::default() {
                e.push(lit(env::MAX_ACCESS_TIER, effective.as_str()));
            }
        }
        // The same for an agent that is a folder (`adam-agent`, `harness.adam.maxAccessTier`): the lower of the config's tier and the
        // deployment's ceiling, written unless it is the default.
        if !self.is_coder {
            let asked = adam.max_access_tier;
            let effective = asked.unwrap_or_default().min(self.max_tier);
            if asked.is_some() || effective != aap_api::AccessTierCap::default() {
                e.push(lit(env::MAX_ACCESS_TIER, effective.as_str()));
            }
        }
        // The largest file sent inline (`uploads/v1`): read by every role, as the chart's `uploads.inlineMaxBytes` is.
        if let Some(n) = adam.uploads_inline_max_bytes {
            e.push(lit(env::UPLOADS_INLINE_MAX_BYTES, n.to_string()));
        }
        if adam.agent.folder.is_some() {
            e.push(lit(env::ADAM_AGENT_DIR, contract::AGENT_DIR));
        }
        // The bounds of a person's `start.config` and of the sessions of a conversation are read by every role (a control
        // plane holds a start to them, a worker's tools enforce them), so every process of the agent gets them, the same.
        if let Some(n) = adam.max_parallel_tool_calls {
            e.push(lit(env::MAX_PARALLEL_TOOL_CALLS, n.to_string()));
        }
        if let Some(sessions) = &adam.sessions {
            for (name, value) in [
                (env::SESSION_MAX_OPEN, sessions.max_open),
                (env::SESSION_MAX_WORKING, sessions.max_working),
                (env::SESSION_MAX_ROUNDS, sessions.max_rounds),
                (env::SESSION_IDLE_DAYS, sessions.idle_days),
            ] {
                if let Some(n) = value {
                    e.push(lit(name, n.to_string()));
                }
            }
        }
        // The A2A server's own settings (adam-rs ADR 0030): the processes that serve A2A, which is every one but a worker of `split`.
        if serves_a2a {
            let a2a = &self.service.spec.interfaces.a2a;
            if let Some(push) = &a2a.push {
                let urls: Vec<&str> = push.allowed_urls.iter().map(|u| u.0.trim()).collect();
                e.push(lit(env::A2A_PUSH_ALLOWED_URLS, urls.join(",")));
                if let Some(n) = push.give_up_after_secs {
                    e.push(lit(env::A2A_PUSH_GIVE_UP_AFTER_SECS, n.to_string()));
                }
                if let Some(n) = push.request_timeout_secs {
                    e.push(lit(env::A2A_PUSH_REQUEST_TIMEOUT_SECS, n.to_string()));
                }
            }
            if let Some(signing) = &a2a.card_signing {
                e.push(lit(
                    env::A2A_CARD_SIGNING_KEY_FILE,
                    format!(
                        "{}/{}",
                        contract::CARD_SIGNING_DIR,
                        contract::CARD_SIGNING_KEY_FILE
                    ),
                ));
                if let Some(id) = &signing.key_id {
                    e.push(lit(env::A2A_CARD_SIGNING_KEY_ID, id.trim()));
                }
                if let Some(jku) = &signing.jku {
                    e.push(lit(env::A2A_CARD_SIGNING_JKU, jku.trim()));
                }
            }
        }

        if runs_workers {
            // `validate` refused a config with no model, and a model with no address: an endpointRef
            // that was not read.
            let Some(model) = &spec.model else {
                return Err(refused(
                    "AgentConfig spec.model",
                    "an adam-rs agent needs a model",
                ));
            };
            let Some(base) = &model.base_url else {
                return Err(refused(
                    "AgentConfig spec.model.baseUrl",
                    "no address: the ModelEndpoint it names was not read",
                ));
            };
            match (&base.value, &base.secret_ref) {
                (Some(url), None) => e.push(lit(env::MODEL_BASE_URL, url)),
                (None, Some(r)) => {
                    e.push(EnvVar::secret(
                        env::MODEL_BASE_URL,
                        SecretRef::new(&r.name, &r.key),
                    ));
                }
                _ => {
                    return Err(refused(
                        "AgentConfig spec.model.baseUrl",
                        "exactly one of value and secretRef",
                    ));
                }
            }
            e.push(lit(env::MODEL, &model.model));
            if self.model_profiles.is_some() {
                e.push(lit(env::MODEL_ALIASES_FILE, contract::MODEL_PROFILES_FILE));
            }
            if let Some(body) = &model.extra_body
                && !body.is_empty()
            {
                // The kubelet expands `$(VAR)` in a literal and turns `$$` into `$`: every `$` is doubled, so the process
                // reads the JSON the config says (the chart does not, and a value with no `$` is the same in both).
                e.push(lit(
                    env::MODEL_EXTRA_BODY,
                    crate::digest::canonical_json(&serde_json::Value::Object(body.clone()))
                        .replace('$', "$$"),
                ));
            }
            if let Some(echo) = model.echo_reasoning {
                e.push(lit(env::MODEL_ECHO_REASONING, echo.as_str()));
            }
            if let Some(window) = model.context_window {
                e.push(lit(env::DEFAULT_MODEL_CONTEXT_WINDOW, window.to_string()));
            }
            if let Some(key) = model.prompt_cache_key {
                e.push(lit(env::MODEL_PROMPT_CACHE_KEY, key.as_str()));
            }
            // A set, written the way adam documents it (`text` or `text,image`): the order a person typed does not roll the pods.
            if let Some(modalities) = &model.input_modalities {
                let mut words: Vec<&str> = modalities.iter().map(|m| m.as_str()).collect();
                words.sort_unstable_by_key(|w| *w != "text");
                words.dedup();
                e.push(lit(env::MODEL_INPUT_MODALITIES, words.join(",")));
            }
            if self.is_coder
                && let Some(on) = self.coder.and_then(|c| c.language_servers)
            {
                e.push(lit(env::LANGUAGE_SERVERS, if on { "on" } else { "off" }));
            }
            if let Some(c) = self.coder {
                for (name, value) in [
                    (env::WORKERS, c.workers.map(i64::from)),
                    (env::MAX_CHECK_CYCLES, c.max_check_cycles.map(i64::from)),
                    (env::CHECK_TIMEOUT_SECS, c.check_timeout_secs),
                    (env::WORKSPACE_SWEEP_SECS, c.workspace_sweep_secs),
                ] {
                    if let Some(n) = value {
                        e.push(lit(name, n.to_string()));
                    }
                }
            }
            // Parity with the chart, which keeps it for one release for folders written before the
            // GitHub server became a sidecar. adam-agent must refuse local processes unless its own
            // deployment opts in, so it is the coder's alone.
            if self.is_coder {
                e.push(lit(env::MCP_ALLOW_STDIO, "true"));
            }
            if !spec.tools.mcp_servers.is_empty() {
                e.push(lit(env::ADAM_EXTRA_MCP_FILE, contract::EXTRA_MCP_FILE));
            }
            // The tools that ask first, by the name the model calls. A set, so the order a person typed does not roll the pods.
            let asks: std::collections::BTreeSet<String> = spec
                .tools
                .mcp_servers
                .iter()
                .flat_map(|(id, s)| s.require_approval.iter().map(move |t| format!("{id}__{t}")))
                .collect();
            if !asks.is_empty() {
                let asks: Vec<String> = asks.into_iter().collect();
                e.push(lit(env::APPROVAL_TOOLS, asks.join(",")));
            }
            if spec.tools.allow_insecure_http {
                e.push(lit(env::MCP_ALLOW_INSECURE, "true"));
            }
            if let Some(g) = spec.tools.github_mcp.as_ref().filter(|g| g.sidecar)
                && self.is_coder
            {
                e.push(lit(
                    env::GITHUB_MCP_URL,
                    format!("http://127.0.0.1:{}", g.port),
                ));
            }
            if let Some(c) = self.coder {
                if !c.allowed_repo_hosts.is_empty() {
                    e.push(lit(env::ALLOWED_REPO_HOSTS, c.allowed_repo_hosts.join(",")));
                }
                if let Some(url) = &c.github_api_url {
                    e.push(lit(env::GITHUB_API_URL, url));
                }
                if !c.create_repo_owners.is_empty() {
                    e.push(lit(env::CREATE_REPO_OWNERS, c.create_repo_owners.join(",")));
                }
                if c.github.none.is_some() {
                    e.push(lit(env::GITHUB_AUTH, "none"));
                }
                if let Some(app) = &c.github.app {
                    e.push(lit(env::GITHUB_APP_ID, app.id.trim()));
                    match (&app.installation_id, &app.owners) {
                        (Some(id), _) => {
                            e.push(lit(env::GITHUB_APP_INSTALLATION_ID, id.to_string()))
                        }
                        (None, Some(owners)) => {
                            let names: Vec<&str> = owners.iter().map(|o| o.trim()).collect();
                            e.push(lit(env::GITHUB_APP_OWNERS, names.join(",")));
                        }
                        (None, None) => {}
                    }
                    e.push(lit(
                        env::GITHUB_APP_PRIVATE_KEY_PATH,
                        format!(
                            "{}/{}",
                            contract::GITHUB_APP_DIR,
                            contract::GITHUB_APP_KEY_FILE
                        ),
                    ));
                }
                if let Some(draft) = c.pr_draft {
                    e.push(lit(env::PR_DRAFT, draft.to_string()));
                }
                if let Some(a) = &c.git_author {
                    e.push(lit(env::GIT_AUTHOR_NAME, &a.name));
                    e.push(lit(env::GIT_AUTHOR_EMAIL, &a.email));
                }
                if let Some(refs) = &c.references {
                    // The file is the key, in the directory the volume is mounted at; `validate` held the key to a file name.
                    let key = refs
                        .config_map_key_ref
                        .as_ref()
                        .map(|r| &r.key)
                        .or(refs.secret_key_ref.as_ref().map(|r| &r.key));
                    if let Some(key) = key {
                        e.push(lit(
                            env::ADAM_REFERENCES_FILE,
                            format!("{}/{key}", contract::REFERENCES_DIR),
                        ));
                    }
                }
            }
        }

        if runs_workers && let Some(run) = &self.run {
            // The commands of a run run in a pod of their own, made from the template (ADR 0019).
            let s = run.settings;
            e.push(lit(rp::RUN_ENVIRONMENT, rp::KUBERNETES));
            e.push(lit(rp::RUN_POD_TEMPLATE_FILE, rp::TEMPLATE_FILE));
            e.push(EnvVar {
                name: rp::RUN_POD_NAMESPACE.to_owned(),
                value: EnvValue::PodNamespace,
            });
            e.push(lit(rp::RUN_POD_INSTANCE, self.name));
            e.push(lit(rp::RUN_POD_CONTAINER, &s.container));
            e.push(lit(
                rp::RUN_POD_READY_TIMEOUT_SECS,
                s.ready_timeout_secs.to_string(),
            ));
            e.push(lit(rp::RUN_POD_IDLE_SECS, s.idle_secs.to_string()));
            e.push(lit(rp::RUN_POD_WAIT_SECS, s.wait_secs.to_string()));
            // ADR 0052: the images a repository's own environment may name, only when the deployment allows some. The
            // admission policy of the operator's chart reads the same value, so the coder never asks for what the policy refuses.
            if let Some(prefixes) = s.repository_images.variable() {
                e.push(lit(rp::RUN_POD_REPOSITORY_IMAGES, prefixes));
            }
            // The CPU guard (draft): the deployment's thresholds, only when it is on, in the order the coder chart writes them.
            for (name, value) in s.cpu_guard.variables() {
                e.push(lit(name, value));
            }
            // The coder's local git commands that carry no credential run in the git sandbox, never here instead.
            e.push(self.run_service(run)?.agent_env());
        }

        for (name, value) in &spec.extra_env {
            e.push(lit(name, value));
        }
        for var in &spec.secret_env {
            e.push(EnvVar::secret(
                &var.name,
                SecretRef::new(&var.secret_ref.name, &var.secret_ref.key),
            ));
        }
        e.push(EnvVar::secret(env::DATABASE_URL, database.clone()));
        if runs_workers {
            // `validate` refused a model with no key unless the agent is an injector's: an endpointRef that was not
            // read. An injector's agent holds no key, so no `MODEL_API_KEY` at all (AD-084).
            let model = spec.model.as_ref();
            if model.and_then(|m| m.auth).unwrap_or_default() == aap_api::ModelAuth::Key {
                let Some(key) = model.and_then(|m| m.api_key_secret_ref.as_ref()) else {
                    return Err(refused(
                        "AgentConfig spec.model.apiKeySecretRef",
                        "no key: the ModelEndpoint it names was not read",
                    ));
                };
                e.push(EnvVar::secret(
                    env::MODEL_API_KEY,
                    SecretRef::new(&key.name, &key.key),
                ));
            }
            if let Some(t) = self.coder.and_then(|c| c.github.token.as_ref()) {
                e.push(EnvVar::secret(
                    env::GITHUB_TOKEN,
                    SecretRef::new(&t.secret_ref.name, &t.secret_ref.key),
                ));
            }
            // One variable per distinct Secret key, named by the key; the file refers to it.
            for (var, wanted) in plan::header_vars(&spec.tools) {
                if let Some(r) = wanted.first() {
                    e.push(EnvVar::secret(var, SecretRef::new(&r.name, &r.key)));
                }
            }
        }
        if serves_a2a && let Some(r) = &self.service.spec.interfaces.a2a.bearer_tokens_secret_ref {
            e.push(EnvVar::secret(
                env::A2A_BEARER_TOKENS,
                SecretRef::new(&r.name, &r.key),
            ));
        }
        // The activity listener (AD-058, ANR-1030a), on the process that serves A2A alone: the tokens are a reference to
        // the deployment's Secret, never a value (the operator reads no Secret), and the address is on every interface so
        // the operator, not only the pod, reaches it.
        if serves_a2a && let Some(a) = self.activity {
            e.push(lit(
                env::ACTIVITY_LISTEN_ADDR,
                format!("0.0.0.0:{}", a.port()),
            ));
            e.push(EnvVar::secret(
                env::ACTIVITY_BEARER_TOKENS,
                SecretRef::new(&a.tokens_secret().name, &a.tokens_secret().key),
            ));
        }
        Ok(e)
    }

    /// The extra MCP file, in the shape of `mcp.json`: `${VAR}` references only.
    fn mcp_json(&self) -> Result<serde_json::Value, ConfigIssue> {
        let mut servers = serde_json::Map::new();
        for (id, s) in &self.config.spec.tools.mcp_servers {
            let mut server = serde_json::Map::new();
            server.insert("type".to_owned(), json!("http"));
            // `validate` refused a server with no url: a providerRef that was not read.
            let Some(url) = &s.url else {
                return Err(refused(
                    &format!("AgentConfig spec.tools.mcpServers[{id}].url"),
                    "no url: the ToolProvider it names was not read",
                ));
            };
            server.insert("url".to_owned(), json!(url));
            if !s.headers.is_empty() {
                let headers: serde_json::Map<String, serde_json::Value> = s
                    .headers
                    .iter()
                    .map(|(name, h)| {
                        let prefix = h.prefix.as_deref().unwrap_or_default();
                        (
                            name.clone(),
                            json!(format!("{prefix}${{{}}}", h.secret_ref.key)),
                        )
                    })
                    .collect();
                server.insert("headers".to_owned(), serde_json::Value::Object(headers));
            }
            // The allow-list of a provider: adam's `tools` of the server, the chart's `mcp.<n>.tools`
            // (adam-rs `0391809`, *verified 2026-10-15*). A set, so it is written sorted and once each:
            // the order a person typed it in must not roll the pods. Empty: no key, every tool.
            if let Some(o) = self.origins.servers.get(id) {
                let allowed: std::collections::BTreeSet<&str> =
                    o.tools.iter().map(String::as_str).collect();
                if !allowed.is_empty() {
                    server.insert("tools".to_owned(), json!(allowed));
                }
            }
            if s.optional {
                server.insert("optional".to_owned(), json!(true));
            }
            // `files: true` and `when` are adam extensions of `mcp.json` (adam-rs `McpServer`, *verified 2026-12-05*
            // on `origin/main`, and `crates/adam-agent-fs/src/schema/mcp.rs` is the same at `b5d1c7e`, the
            // revision of the parity goldens). Written only when set, so the file, and the digest, of a server
            // that uses neither is what it was. The keywords keep the order they were written in: it is adam's list.
            if s.files {
                server.insert("files".to_owned(), json!(true));
            }
            if let Some(when) = &s.when {
                let words: Vec<String> =
                    when.keywords.iter().map(|k| k.trim().to_owned()).collect();
                server.insert("when".to_owned(), json!({ "keywords": words }));
            }
            servers.insert(id.clone(), serde_json::Value::Object(server));
        }
        Ok(json!({ "mcpServers": servers }))
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)] // tests may
mod tests {
    use super::*;
    use serde::Deserialize;
    use serde_json::Value;

    /// `workloads` of the `chat` example with one change, without `validate` in front of it: the
    /// inputs `resolve` never sees.
    fn workloads_after(change: impl FnOnce(&mut Value)) -> Result<(), ConfigIssue> {
        let text = include_str!("../../../examples/chat.yaml");
        let mut docs: Vec<Value> = serde_yaml::Deserializer::from_str(text)
            .map(|d| Value::deserialize(d).unwrap())
            .collect();
        let mut config = docs.pop().unwrap();
        let service = docs.pop().unwrap();
        change(&mut config);
        let service: AgentService = serde_json::from_value(service).unwrap();
        let config: AgentConfig = serde_json::from_value(config).unwrap();
        let origins = Origins::default();
        Cx::new(
            &service,
            &config,
            &origins,
            "chat",
            "ns",
            &Externals::default(),
        )
        .workloads(&SecretRef::new("db", "uri"))
        .map(|_| ())
    }

    #[test]
    fn the_unchanged_example_resolves() {
        assert_eq!(workloads_after(|_| {}), Ok(()));
    }

    #[test]
    fn what_validate_refuses_is_a_refusal_here_too_never_a_default() {
        let field = |change: fn(&mut Value)| workloads_after(change).unwrap_err().field;
        assert_eq!(
            field(|c| {
                c["spec"]["environment"]["image"] = Value::Null;
            }),
            "AgentConfig spec.environment.image"
        );
        assert_eq!(
            field(|c| {
                c["spec"]["model"]["baseUrl"] = Value::Null;
            }),
            "AgentConfig spec.model.baseUrl"
        );
        assert_eq!(
            field(|c| {
                c["spec"]["model"]["baseUrl"] = serde_json::json!({});
            }),
            "AgentConfig spec.model.baseUrl"
        );
        assert_eq!(
            field(|c| {
                c["spec"]["model"]["apiKeySecretRef"] = Value::Null;
            }),
            "AgentConfig spec.model.apiKeySecretRef"
        );
        assert_eq!(
            field(|c| {
                c["spec"]["tools"]["mcpServers"] =
                    serde_json::json!({ "search": { "providerRef": { "name": "websearch" } } });
            }),
            "AgentConfig spec.tools.mcpServers[search].url"
        );
        assert_eq!(
            field(|c| {
                c["spec"]["harness"]["adam"]["agent"]["folder"] = serde_json::json!({});
            }),
            "AgentConfig spec.harness.adam.agent.folder"
        );
    }
}
