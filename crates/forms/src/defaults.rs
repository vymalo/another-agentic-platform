//! The deployment's defaults (§60a, "Deployment defaults"), and the part of an agent they fill.
//!
//! The forms show what matters to an administrator; the rest of an agent comes from the Platform
//! API's configuration file (Helm values in home-os, so GitOps owns it). [`Defaults`] is that file's
//! section: the API's configuration deserialises it (D7) and refuses a typo (`deny_unknown_fields`).
//!
//! **A default is never a field of a form**, and it is never presented as if a person had set it. It
//! enters the custom resources as a [`Deployment`], the part of an agent's objects that a form does not
//! edit, shown on the form read-only under *Deployment defaults*:
//!
//! * a **new** agent gets [`Defaults::deployment_for`], the defaults filled in;
//! * an **existing** agent has the `Deployment` its objects hold ([`crate::AgentView`]), which a save
//!   writes back unchanged: **a save never moves what the person did not edit**, and a change of the
//!   deployment's defaults reaches an agent only when the caller chooses to give it
//!   `deployment_for` again. The store is the case that decides this: an agent whose ledger moved to
//!   another database because an unrelated field was saved would lose its runs.

use std::collections::BTreeMap;

use aap_api::{
    Cnpg, CnpgRef, GitAuthor, GithubMcp, PostgresStore, SecretEnv, SecretKeyRef, Security, Store,
    Volume,
};
use k8s_openapi::api::core::v1::ResourceRequirements;
use k8s_openapi::api::networking::v1::NetworkPolicyPeer;
use serde::{Deserialize, Serialize};

use crate::agent::{AgentForm, AgentKind};
use crate::image::ImagePolicy;

/// What the Platform API's configuration file says every agent gets, apart from what its form sets.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Defaults {
    /// The namespace the dashboard's agents live in (AD-031: `another-agentic-system`).
    pub namespace: String,

    /// The label that offers the keys of an ExternalSecret to the forms (AD-030): `agents.vymalo.com/offer:
    /// "true"`. Shown on `GET /v1/info`, and named in the refusal of a key that is not offered.
    #[serde(default = "default_offer_label")]
    pub offer_label: String,

    /// Where an agent's durable run ledger lives.
    pub store: StoreDefault,

    /// The Secret key that holds the A2A bearer tokens (`interfaces.a2a.bearerTokensSecretRef`). It must
    /// hold the orchestrator's `AGENT_REGISTRY_AGENT_TOKEN` (§59a): without it the orchestrator lists the
    /// agent and cannot call it.
    pub a2a_bearer: SecretKeyRef,

    /// `access.allowFrom`: the peers that may reach the agent (the orchestrator's namespace).
    #[serde(default)]
    pub allow_from: Vec<NetworkPolicyPeer>,

    /// The pod's `security` settings.
    #[serde(default)]
    pub security: Security,

    /// What a coder gets.
    #[serde(default)]
    pub coder: CoderDefaults,

    /// What a folder agent gets.
    #[serde(default)]
    pub folder: FolderDefaults,

    /// What an image that serves A2A itself gets (K11b).
    #[serde(default)]
    pub a2a: A2aDefaults,

    /// The registries an agent may pin its own image from (*Advanced*, §60a), as hosts (`ghcr.io`,
    /// `registry.example:5000`; an image with no registry is `docker.io`'s). **Absent: any registry**, the
    /// tag or digest still required. **A list: only those. An empty list: none**, so no agent may pin its
    /// own image (it fails closed: somebody wrote it). See [`ImagePolicy`].
    #[serde(default)]
    pub allowed_image_registries: Option<Vec<String>>,

    /// The size classes of run pods the operator has (the names of its chart's `runPodClasses`; the chart writes
    /// them here when it has run pods on, slice D15a): what `GET /v1/info` offers as `runPodSizeClasses` and what a
    /// coder form may pick (`agent.runPodSizeClass`). **Empty: this deployment has no run pods**, and a form that asks
    /// for them is refused, saying so. A name the operator does not have is a form the operator would mark `ConfigInvalid`.
    #[serde(default)]
    pub run_pod_size_classes: Vec<String>,

    /// The highest access tier a coder form may pick (`agent.maxAccessTier`, K1): the operator's `maxAccessTier`, which the
    /// chart writes here, so the form refuses what the operator would mark `ConfigInvalid`. `auto`, the coder's own default,
    /// when unset. (There is no cache list: `environment.cache` is no field of any form, so a form cannot name a claim.)
    #[serde(default)]
    pub max_access_tier: aap_api::AccessTierCap,

    /// The most agents one owner may have (`spec.owner`), counted when a save makes an agent for that owner or gives one to
    /// them, on either route. An agent being deleted is not counted, so a delete frees its place at once. **Absent: no
    /// limit.** A request may ask for a lower limit with the header `Owner-Agent-Limit` (the orchestrator sends the
    /// person's own, which depends on their plan), never a higher one. At least 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_agents_per_owner: Option<u32>,
}

fn default_offer_label() -> String {
    aap_ports::OFFER_LABEL.to_owned()
}

/// Where a new agent's ledger lives: exactly one of an operator-owned CloudNativePG cluster per agent
/// (`cnpg`: instances and size), a Secret key per agent named by a pattern (`secretRef`), a database of its own on
/// the one shared PostgreSQL cluster the operator is configured with (`sharedPostgres: {}`), and a database on a CloudNativePG
/// `Cluster` that someone else made (`cnpgRef`, AD-092). In the
/// configuration file it is the map the CRD has (`store: { cnpg: { … } }`); a file that says both or neither is
/// refused with that sentence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawStoreDefault", into = "RawStoreDefault")]
pub enum StoreDefault {
    /// An operator-owned CloudNativePG cluster per agent.
    Cnpg(Cnpg),
    /// A Secret key per agent, named by a pattern.
    SecretRef(SecretPattern),
    /// A database and a role per agent on the one shared PostgreSQL cluster, made by the operator. Nothing more is said here: where the
    /// cluster is and the credential that reaches it are the operator's own configuration.
    SharedPostgres,
    /// A database on a CloudNativePG `Cluster` of the agents' namespace that someone else made. Without `database` the operator
    /// makes each agent's database, role and Secret on it.
    CnpgRef(CnpgRefDefault),
}

/// `store.cnpgRef` of the defaults: the member of the CRD, with a `{name}` in the names that are an agent's own.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CnpgRefDefault {
    /// The name of the `Cluster`. It is the same for every agent.
    pub cluster: String,
    /// The name of a `Database` that someone else made, with `{name}` for the agent's name. Absent: the operator makes the
    /// agent's database. With it, `secret_ref` is required, and only then (the CRD's rule).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database: Option<String>,
    /// The Secret key that holds the connection string of that `Database`, with `{name}` in its name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_ref: Option<SecretPattern>,
}

impl CnpgRefDefault {
    /// What it says about the agent `name`.
    fn for_agent(&self, name: &str) -> CnpgRef {
        CnpgRef {
            cluster: self.cluster.clone(),
            database: self.database.as_ref().map(|d| d.replace("{name}", name)),
            secret_ref: self.secret_ref.as_ref().map(|p| SecretKeyRef {
                name: p.name.replace("{name}", name),
                key: p.key.clone(),
            }),
        }
    }

    /// What is wrong with it, as the CRD's rules and the shared-ledger rule see it.
    pub(crate) fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.cluster.is_empty() {
            out.push("store.cnpgRef.cluster is the name of a Cluster".to_owned());
        }
        if self.database.as_ref().is_some_and(String::is_empty) {
            out.push("store.cnpgRef.database is a database name, or absent".to_owned());
        }
        if self.database.is_some() != self.secret_ref.is_some() {
            out.push("store.cnpgRef.secretRef is required with database, and only then".to_owned());
        }
        if self
            .database
            .as_ref()
            .is_some_and(|d| !d.is_empty() && !d.contains("{name}"))
        {
            out.push(
                "store.cnpgRef.database has no {name} in it: every agent would share one database"
                    .to_owned(),
            );
        }
        if self
            .secret_ref
            .as_ref()
            .is_some_and(|s| !s.name.contains("{name}"))
        {
            out.push(
                "store.cnpgRef.secretRef.name has no {name} in it: every agent would share one ledger".to_owned(),
            );
        }
        out
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawStoreDefault {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cnpg: Option<Cnpg>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    secret_ref: Option<SecretPattern>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shared_postgres: Option<NoMember>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cnpg_ref: Option<CnpgRefDefault>,
}

/// The empty map: `sharedPostgres: {}`. A member is refused.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct NoMember {}

impl TryFrom<RawStoreDefault> for StoreDefault {
    type Error = &'static str;

    fn try_from(raw: RawStoreDefault) -> Result<Self, Self::Error> {
        match (raw.cnpg, raw.secret_ref, raw.shared_postgres, raw.cnpg_ref) {
            (Some(c), None, None, None) => Ok(Self::Cnpg(c)),
            (None, Some(s), None, None) => Ok(Self::SecretRef(s)),
            (None, None, Some(_), None) => Ok(Self::SharedPostgres),
            (None, None, None, Some(r)) => Ok(Self::CnpgRef(r)),
            _ => Err(
                "exactly one of store.cnpg, store.secretRef, store.sharedPostgres and store.cnpgRef",
            ),
        }
    }
}

impl From<StoreDefault> for RawStoreDefault {
    fn from(store: StoreDefault) -> Self {
        match store {
            StoreDefault::Cnpg(c) => Self {
                cnpg: Some(c),
                secret_ref: None,
                shared_postgres: None,
                cnpg_ref: None,
            },
            StoreDefault::SecretRef(s) => Self {
                cnpg: None,
                secret_ref: Some(s),
                shared_postgres: None,
                cnpg_ref: None,
            },
            StoreDefault::SharedPostgres => Self {
                cnpg: None,
                secret_ref: None,
                shared_postgres: Some(NoMember {}),
                cnpg_ref: None,
            },
            StoreDefault::CnpgRef(r) => Self {
                cnpg: None,
                secret_ref: None,
                shared_postgres: None,
                cnpg_ref: Some(r),
            },
        }
    }
}

/// A Secret key whose name is made from the agent's: `{name}-db-app` is `coder-me-db-app` for `coder-me`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretPattern {
    /// The Secret's name, `{name}` standing for the agent's name.
    pub name: String,
    /// The key inside it.
    pub key: String,
}

/// The defaults of a coder (`adam-agent` over the embedded agent). Not the GitHub App: there is one App per coder (AD-033), so its
/// id and its private key's reference are fields of each coder.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CoderDefaults {
    /// `GIT_AUTHOR_NAME` and `GIT_AUTHOR_EMAIL`.
    #[serde(default)]
    pub git_author: Option<GitAuthor>,
    /// `ALLOWED_REPO_HOSTS`.
    #[serde(default)]
    pub allowed_repo_hosts: Vec<String>,
    /// `GITHUB_API_URL`.
    #[serde(default)]
    pub github_api_url: Option<String>,
    /// The read-only GitHub MCP server, as a sidecar. Absent: none.
    #[serde(default)]
    pub github_mcp: Option<GithubMcp>,
    /// The coder's work volume (`work`, §59a). Absent: none.
    #[serde(default)]
    pub work_volume: Option<Volume>,
    /// CPU and memory of the agent container.
    #[serde(default)]
    pub resources: Option<ResourceRequirements>,
}

/// The defaults of a folder agent (`adam-agent`).
///
/// Besides the resources, they hold what every folder agent of the deployment needs to serve the deployment's own
/// callers, which no form sets: literal variables (`extraEnv`), variables read from a Secret key (`secretEnv`), and
/// files added to the folder (`files`). A deployment that serves its folder agents on a signed wire sets that wire's
/// settings here, so an agent made from a form (by a person, through the orchestrator) answers like the deployment's
/// own. **All empty by default**: a deployment that sets none gets the folder agent it got before.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FolderDefaults {
    /// CPU and memory of the agent container.
    #[serde(default)]
    pub resources: Option<ResourceRequirements>,
    /// Literal variables of the agent container (`AgentConfig.spec.extraEnv`). Never a secret: the value is in the
    /// object. A name the operator owns is refused by the operator's own check when an agent is saved. `{name}` in a value
    /// is the agent's name, as in a Secret's: an agent that must know its own address (adam's `PERSON_AUDIENCE`) has no
    /// other way to get it from a value that all of them share.
    #[serde(default)]
    pub extra_env: BTreeMap<String, String>,
    /// Variables whose value is a key of a Secret of the agents' namespace (`AgentConfig.spec.secretEnv`). Only the
    /// reference is here, never the value. A name may not also be in `extraEnv`.
    #[serde(default)]
    pub secret_env: Vec<SecretEnv>,
    /// Files added to every folder agent's folder: **each at the top of the folder, its name starting with `.`**
    /// (`.mcp-ca.pem`), so adam does not read it as part of the agent and no form can hold the same path. For public
    /// material only (a CA certificate), never a key: the folder is a ConfigMap. At most 64 KiB in all.
    #[serde(default)]
    pub files: BTreeMap<String, String>,
}

/// The most bytes the folder defaults' files may hold, paths and contents together.
pub const FOLDER_DEFAULT_FILES_MAX_BYTES: usize = 64 * 1024;

/// Whether `path` is a file of the deployment's part of a folder: at the top of the folder (no `/`), its name
/// starting with `.` and not `.` or `..` alone. A form may not hold one; reading an agent puts it in the deployment's
/// part.
pub fn is_deployment_file(path: &str) -> bool {
    path.starts_with('.') && path != "." && path != ".." && !path.contains('/')
}

impl FolderDefaults {
    /// The mistakes of these defaults, each as one sentence. Empty when they are sound.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut size = 0usize;
        for (path, content) in &self.files {
            size += path.len() + content.len();
            if !is_deployment_file(path) {
                out.push(format!(
                    "defaults.folder.files[{path}]: a file of the defaults is at the top of the folder and its name starts with `.`"
                ));
            }
        }
        if size > FOLDER_DEFAULT_FILES_MAX_BYTES {
            out.push(format!(
                "defaults.folder.files: {size} bytes, more than {FOLDER_DEFAULT_FILES_MAX_BYTES}"
            ));
        }
        let mut seen = std::collections::BTreeSet::new();
        for e in &self.secret_env {
            if self.extra_env.contains_key(&e.name) {
                out.push(format!(
                    "defaults.folder.secretEnv[{}]: also in extraEnv; a variable has one source",
                    e.name
                ));
            } else if !seen.insert(e.name.as_str()) {
                out.push(format!(
                    "defaults.folder.secretEnv[{}]: named more than once",
                    e.name
                ));
            }
            if e.secret_ref.name.is_empty() || e.secret_ref.key.is_empty() {
                out.push(format!(
                    "defaults.folder.secretEnv[{}]: names a Secret and a key",
                    e.name
                ));
            }
        }
        out
    }
}

/// The defaults of an image that serves A2A itself (`harness.type: a2a`, AD-054, K11b): its own image, so
/// the platform sets none of its variables and gives it nothing but what a pod needs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct A2aDefaults {
    /// CPU and memory of the agent container.
    #[serde(default)]
    pub resources: Option<ResourceRequirements>,
}

impl Defaults {
    /// The rule about the image an agent pins for itself.
    pub fn image_policy(&self) -> ImagePolicy {
        match &self.allowed_image_registries {
            None => ImagePolicy::any_registry(),
            Some(registries) => ImagePolicy::only(registries),
        }
    }

    /// What a **new** agent of `kind` named `name` gets: the defaults, filled in for it.
    pub fn deployment_for(&self, kind: AgentKind, name: &str) -> Deployment {
        let store = match &self.store {
            StoreDefault::Cnpg(cnpg) => Store {
                postgres: PostgresStore {
                    secret_ref: None,
                    cnpg: Some(cnpg.clone()),
                    shared: None,
                    cnpg_ref: None,
                },
            },
            StoreDefault::SecretRef(pattern) => Store {
                postgres: PostgresStore {
                    secret_ref: Some(SecretKeyRef {
                        name: pattern.name.replace("{name}", name),
                        key: pattern.key.clone(),
                    }),
                    cnpg: None,
                    shared: None,
                    cnpg_ref: None,
                },
            },
            StoreDefault::SharedPostgres => Store {
                postgres: PostgresStore {
                    secret_ref: None,
                    cnpg: None,
                    shared: Some(aap_api::SharedPostgres {}),
                    cnpg_ref: None,
                },
            },
            StoreDefault::CnpgRef(r) => Store {
                postgres: PostgresStore {
                    secret_ref: None,
                    cnpg: None,
                    shared: None,
                    cnpg_ref: Some(r.for_agent(name)),
                },
            },
        };
        let mut deployment = Deployment {
            store,
            a2a_bearer: Some(self.a2a_bearer.clone()),
            allow_from: self.allow_from.clone(),
            security: self.security.clone(),
            resources: None,
            volumes: Vec::new(),
            github_mcp: None,
            coder: CoderDeployment::default(),
            extra_env: BTreeMap::new(),
            secret_env: Vec::new(),
            folder_files: BTreeMap::new(),
        };
        match kind {
            AgentKind::Coder => {
                let c = &self.coder;
                deployment.resources.clone_from(&c.resources);
                deployment.volumes = c.work_volume.iter().cloned().collect();
                deployment.github_mcp.clone_from(&c.github_mcp);
                deployment.coder = CoderDeployment {
                    git_author: c.git_author.clone(),
                    allowed_repo_hosts: c.allowed_repo_hosts.clone(),
                    github_api_url: c.github_api_url.clone(),
                };
            }
            AgentKind::Folder => {
                let f = &self.folder;
                deployment.resources.clone_from(&f.resources);
                deployment.extra_env = f
                    .extra_env
                    .iter()
                    .map(|(variable, value)| (variable.clone(), value.replace("{name}", name)))
                    .collect();
                deployment.secret_env.clone_from(&f.secret_env);
                deployment.folder_files.clone_from(&f.files);
            }
            AgentKind::A2a => {
                deployment.resources.clone_from(&self.a2a.resources);
            }
        }
        deployment
    }
}

/// The part of an agent's objects that no form edits: the deployment's defaults as the agent holds them.
///
/// One struct for both kinds. For a folder agent the `coder` part is empty and the `github_mcp` and
/// `volumes` are whatever its objects hold (nothing, from the defaults). Every field is a type of
/// `aap-api`, so the objects of an agent that was made somewhere else are read whole.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Deployment {
    /// `AgentService.spec.store`.
    pub store: Store,
    /// `AgentService.spec.interfaces.a2a.bearerTokensSecretRef`.
    pub a2a_bearer: Option<SecretKeyRef>,
    /// `AgentService.spec.access.allowFrom`.
    pub allow_from: Vec<NetworkPolicyPeer>,
    /// `AgentConfig.spec.security`.
    pub security: Security,
    /// `AgentConfig.spec.environment.resources`.
    pub resources: Option<ResourceRequirements>,
    /// `AgentConfig.spec.environment.volumes`.
    pub volumes: Vec<Volume>,
    /// `AgentConfig.spec.tools.githubMcp`.
    pub github_mcp: Option<GithubMcp>,
    /// The coder's block: what is not the form's.
    pub coder: CoderDeployment,
    /// `AgentConfig.spec.extraEnv` of a folder agent (the folder defaults'). Always empty for the other kinds: their
    /// literal variables are in no form and no deployment part.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra_env: BTreeMap<String, String>,
    /// `AgentConfig.spec.secretEnv` of a folder agent (the folder defaults'). Always empty for the other kinds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secret_env: Vec<SecretEnv>,
    /// The files of a folder agent's folder that are the deployment's, not the form's: those at the top of the folder
    /// whose name starts with `.` ([`is_deployment_file`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub folder_files: BTreeMap<String, String>,
}

impl Deployment {
    /// This part as `form`'s objects hold it: **without what a shared object stands for** (an environment: the
    /// resources and the volumes; a security profile: the security; a tool universe: the `githubMcp` sidecar),
    /// which the CRD refuses beside a reference.
    #[must_use]
    pub fn without_referenced(&self, form: &AgentForm) -> Self {
        let mut part = self.clone();
        if form.environment.is_some() {
            part.resources = None;
            part.volumes = Vec::new();
        }
        if form.security_profile.is_some() {
            part.security = Security::default();
        }
        if form.tool_universe.is_some() {
            part.github_mcp = None;
        }
        part
    }

    /// Whether a replace of `old` by `new` puts something that was shared back inline, so that
    /// [`replaced`](Self::replaced) needs the deployment's defaults.
    pub fn reference_dropped(old: &AgentForm, new: &AgentForm) -> bool {
        (old.environment.is_some() && new.environment.is_none())
            || (old.security_profile.is_some() && new.security_profile.is_none())
            || (old.tool_universe.is_some() && new.tool_universe.is_none())
    }

    /// What a replace of `old`, whose objects hold this part, by `new` writes. It is this part, unmoved, but for
    /// what a reference stood for and `new` no longer shares: that comes from `fresh`
    /// ([`Defaults::deployment_for`]), as for a new agent, never from nothing. What `new` shares is left out.
    #[must_use]
    pub fn replaced(mut self, old: &AgentForm, new: &AgentForm, fresh: &Self) -> Self {
        if old.environment.is_some() && new.environment.is_none() {
            self.resources.clone_from(&fresh.resources);
            self.volumes.clone_from(&fresh.volumes);
        }
        if old.security_profile.is_some() && new.security_profile.is_none() {
            self.security.clone_from(&fresh.security);
        }
        if old.tool_universe.is_some() && new.tool_universe.is_none() {
            self.github_mcp.clone_from(&fresh.github_mcp);
        }
        self.without_referenced(new)
    }
}

/// The coder-only part of a [`Deployment`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoderDeployment {
    /// `coder.gitAuthor`.
    pub git_author: Option<GitAuthor>,
    /// `coder.allowedRepoHosts`.
    pub allowed_repo_hosts: Vec<String>,
    /// `coder.githubApiUrl`.
    pub github_api_url: Option<String>,
}
