//! `AgentConfig`: what an agent is made of (§59a, "The v0 CRDs").

use std::collections::BTreeMap;

use k8s_openapi::api::core::v1::ResourceRequirements;
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use kube::{CustomResource, KubeSchema};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::common::{ConfigMapKeyRef, Empty, NameRef, SecretKeyRef};
use crate::model_endpoint::ReasoningEffort;
use crate::status::AgentConfigStatus;

/// The configuration of an agent: its harness, model, tools, environment and security. A
/// secret is never a value here: a field that needs one names a Secret and a key.
// kube-derive's repeated `printcolumn(type_ = …)` trips this lint (a false positive).
#[allow(clippy::duplicated_attributes)]
#[derive(CustomResource, KubeSchema, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[kube(
    group = "agents.vymalo.com",
    version = "v1alpha1",
    kind = "AgentConfig",
    plural = "agentconfigs",
    namespaced,
    status = "AgentConfigStatus",
    derive = "PartialEq",
    doc = "What an agent is made of. Referenced by an AgentService; the operator validates it and resolves it into a runtime.",
    printcolumn(
        name = "Binary",
        type_ = "string",
        json_path = ".spec.harness.adam.binary"
    ),
    printcolumn(
        name = "Image",
        type_ = "string",
        json_path = ".spec.environment.image.ref",
        priority = 1
    ),
    printcolumn(
        name = "Age",
        type_ = "date",
        json_path = ".metadata.creationTimestamp"
    )
)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("self.harness.type != 'adam-rs' || has(self.model)").message("harness.type adam-rs needs spec.model"))]
#[x_kube(validation = Rule::new("(!has(self.environmentRef) || !has(self.environment) || (!has(self.environment.image) && !has(self.environment.resources) && !has(self.environment.cache) && !has(self.environment.terminationGracePeriodSeconds) && (!has(self.environment.volumes) || self.environment.volumes.size() == 0) && (!has(self.environment.audienceTokens) || self.environment.audienceTokens.size() == 0)))").message("environmentRef is exclusive with environment"))]
#[x_kube(validation = Rule::new("(!has(self.securityRef) || !has(self.security) || (!has(self.security.runAsUser) && !has(self.security.runAsGroup) && !has(self.security.fsGroup) && !has(self.security.fsGroupChangePolicy)))").message("securityRef is exclusive with security"))]
#[x_kube(validation = Rule::new("(!has(self.toolUniverseRef) || !has(self.tools) || (!has(self.tools.githubMcp) && (!has(self.tools.mcpServers) || self.tools.mcpServers.size() == 0) && (!has(self.tools.allowInsecureHttp) || !self.tools.allowInsecureHttp)))").message("toolUniverseRef is exclusive with tools"))]
pub struct AgentConfigSpec {
    /// The agent framework that runs.
    pub harness: Harness,

    /// The model the agent talks to. Required for `adam-rs`; an `a2a` image gets none from the
    /// platform (AD-054).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<Model>,

    /// The tools the agent may use. Exclusive with `toolUniverseRef`: with a reference, leave it empty.
    #[serde(default)]
    pub tools: Tools,

    /// A shared `ToolUniverse` of the same namespace that stands for `tools` (AD-089). Exclusive with `tools`. A missing
    /// universe, or one it extends, is `ConfigInvalid`, naming it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_universe_ref: Option<NameRef>,

    /// The image, resources and volumes of the agent's pods. Exclusive with `environmentRef`: with a reference, leave it empty.
    #[serde(default)]
    pub environment: Environment,

    /// A shared `AgentEnvironment` of the same namespace that stands for `environment`. Exclusive with `environment`. A
    /// missing object is `ConfigInvalid`, naming it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_ref: Option<NameRef>,

    /// The pod's security context. Everything else of it is fixed by the operator. Exclusive with `securityRef`: with a reference, leave it empty.
    #[serde(default)]
    pub security: Security,

    /// A shared `SecurityProfile` of the same namespace that stands for `security`. Exclusive with `security`. A missing
    /// profile is `ConfigInvalid`, naming it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security_ref: Option<NameRef>,

    /// Literal environment variables. Names only the adam binaries do not own; never a secret.
    #[serde(default)]
    pub extra_env: BTreeMap<String, String>,

    /// Environment variables whose value is a key of a Secret of the same namespace, copied into the pod spec as a
    /// `secretKeyRef` (AD-024): the value is never in the resource. The same names `extraEnv` may not take are refused, and a
    /// name may not also be in `extraEnv` or repeat.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secret_env: Vec<SecretEnv>,
}

/// One environment variable of an agent whose value is a key of a Secret.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
pub struct SecretEnv {
    /// The variable's name.
    #[schemars(length(min = 1))]
    pub name: String,

    /// The Secret key that holds the value.
    pub secret_ref: SecretKeyRef,
}

// ---------------------------------------------------------------- harness

/// The agent framework: `adam-rs`, the default (AD-022), or a bring-your-own A2A image (AD-054).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("self.type != 'adam-rs' || (has(self.adam) && !has(self.a2a))").message("harness.type adam-rs needs harness.adam and no harness.a2a"))]
#[x_kube(validation = Rule::new("self.type != 'a2a' || (has(self.a2a) && !has(self.adam))").message("harness.type a2a needs harness.a2a and no harness.adam"))]
pub struct Harness {
    /// The harness type.
    #[serde(rename = "type")]
    pub kind: HarnessType,

    /// The adam-rs settings. Only with `type: adam-rs`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adam: Option<Adam>,

    /// The settings of an image that serves A2A itself. Only with `type: a2a`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a2a: Option<A2a>,
}

/// The harness types.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum HarnessType {
    /// adam-rs: the one `adam-agent` binary, with its `chat` or `coder` profile.
    #[serde(rename = "adam-rs")]
    AdamRs,
    /// An image that serves A2A itself: the operator runs it and invents no variable (AD-054).
    #[serde(rename = "a2a")]
    A2a,
}

/// An image that serves A2A itself (AD-054): the operator runs it with the pod hardening, store and
/// registry entry of an adam-rs agent, and sets only the variables listed here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("self.cardPath.startsWith('/')").message("harness.a2a.cardPath is an absolute path: it starts with `/`"))]
#[x_kube(validation = Rule::new("self.healthPath.startsWith('/')").message("harness.a2a.healthPath is an absolute path: it starts with `/`"))]
pub struct A2a {
    /// The image. The harness's own: `environment.image` is refused with it.
    pub image: Image,

    /// The port the image serves on.
    #[serde(default = "a2a_port")]
    #[schemars(range(min = 1, max = 65535))]
    pub port: i32,

    /// Where the image serves its A2A agent card, as a path.
    #[serde(default = "a2a_card_path")]
    pub card_path: String,

    /// The path that answers 200 while the image serves: its startup and readiness probes.
    #[serde(default = "a2a_health_path")]
    pub health_path: String,

    /// The variables the image gets, each a plain value or a Secret key. The operator invents none.
    #[serde(default)]
    #[schemars(extend("maxItems" = MAX_A2A_ENV))]
    pub env: Vec<A2aEnv>,
}

/// The default port of an A2A image.
pub const A2A_PORT: i32 = 8080;
/// Where an A2A image serves its card unless it says otherwise.
pub const A2A_CARD_PATH: &str = "/.well-known/agent-card.json";
/// The path an A2A image answers 200 on unless it says otherwise.
pub const A2A_HEALTH_PATH: &str = "/healthz";
/// The most variables an A2A image may be given (a schema bound: one environment of a pod is limited).
pub const MAX_A2A_ENV: u64 = 64;

fn a2a_port() -> i32 {
    A2A_PORT
}

fn a2a_card_path() -> String {
    A2A_CARD_PATH.to_owned()
}

fn a2a_health_path() -> String {
    A2A_HEALTH_PATH.to_owned()
}

/// One variable of an A2A image: a plain value, or a Secret key, never both.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("has(self.value) != has(self.secretKeyRef)").message("an a2a environment variable has exactly one of value and secretKeyRef"))]
pub struct A2aEnv {
    /// The variable's name.
    #[schemars(length(min = 1))]
    pub name: String,

    /// A plain value. Never a secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,

    /// The Secret key that holds the value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_key_ref: Option<SecretKeyRef>,
}

/// The adam-rs settings: which binary runs, where the agent comes from, and the coder's tunables.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("self.binary != 'adam-agent' || (has(self.agent.folder) && !has(self.coder)) || (has(self.agent.embedded) && has(self.coder))").message("binary adam-agent needs agent.folder and no coder block (a folder agent), or agent.embedded and the coder block (the coder profile)"))]
#[x_kube(validation = Rule::new("!has(self.maxAccessTier) || (self.binary == 'adam-agent' && has(self.agent.folder))").message("maxAccessTier is for an agent folder; the coder has coder.maxAccessTier"))]
pub struct Adam {
    /// The binary the container runs. Since adam-rs v0.18 the image has one binary, `adam-agent`: with `agent.folder` it
    /// serves the folder (profile `chat`), with `agent.embedded` and the `coder` block it runs the coder (`ADAM_PROFILE=coder`).
    pub binary: Binary,

    /// Where the agent comes from.
    pub agent: AgentSource,

    /// The coder's settings. Only with the coder: `agent.embedded`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coder: Option<Coder>,

    /// The most tool calls of one model turn that run at the same time (`MAX_PARALLEL_TOOL_CALLS`, 1 to 32; `1` is
    /// one at a time). Unset: adam's own default (10). Both binaries read it, and a person's `start.config` is held to
    /// it on every role, so the operator writes it into each process of the agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 32))]
    pub max_parallel_tool_calls: Option<i32>,

    /// The limits of the sessions of one conversation (`child-sessions/v1`, `SESSION_*`). Unset: adam's defaults
    /// apply. Both binaries read them, on every role, so the operator writes them into each process of the agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sessions: Option<Sessions>,

    /// `MAX_ACCESS_TIER` of an agent that is a **folder** (`adam-agent`, `access-tier/v1`): the highest tier a person may
    /// pick for a message, on every role. Unset: `auto`. The coder has its own, `coder.maxAccessTier`. The `adam-agent`
    /// of the pinned image does not read it yet (adam-rs#274): it is written all the same and ignored until the image does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_access_tier: Option<AccessTierCap>,

    /// `UPLOADS_INLINE_MAX_BYTES` (`uploads/v1`): the largest file the agent sends inline, 1 to 268435456 bytes (256 MiB);
    /// a larger one asks for an upload slot. Unset: adam's own default (10 MiB). Both binaries read it, on every role. The
    /// folder's own `limits.max_inline_upload_bytes` wins over it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 268_435_456))]
    pub uploads_inline_max_bytes: Option<i64>,
}

/// The adam's own default of `SESSION_MAX_OPEN`: the largest `maxWorking` that a `sessions` which names no `maxOpen` allows.
pub const SESSION_MAX_OPEN_DEFAULT: i32 = 16;

/// The limits of the sessions of one conversation. A field left out is not set, so adam's own default applies
/// (`maxOpen` 16, `maxWorking` 4, `maxRounds` 20, `idleDays` 7). Bounds are adam's (*verified 2026-12-05*,
/// `docs/reference/environment/01-the-store-the-server-and-the-limits.md` at adam-rs `main`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("!has(self.maxWorking) || self.maxWorking <= (has(self.maxOpen) ? self.maxOpen : 16)").message("sessions.maxWorking is at most sessions.maxOpen (16 when maxOpen is not set): adam exits 78 on a conflict"))]
pub struct Sessions {
    /// The most sessions of one conversation open at once (`SESSION_MAX_OPEN`), 1 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 100))]
    pub max_open: Option<i32>,

    /// The most rounds of one conversation working at once (`SESSION_MAX_WORKING`), 1 to 32 and at most `maxOpen`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 32))]
    pub max_working: Option<i32>,

    /// The most rounds one session may have, a close included (`SESSION_MAX_ROUNDS`), 2 to 200.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 2, max = 200))]
    pub max_rounds: Option<i32>,

    /// Days a kept-open session may sit idle before it reads closed (`SESSION_IDLE_DAYS`), 1 to 365.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 365))]
    pub idle_days: Option<i32>,
}

/// The binary of the adam-rs image, as a config names it. The image has one binary, `adam-agent`, since adam-rs v0.18
/// (ADR 0109). The earlier `adam-coder` is gone (PLAT-3: a hard cutover, nothing runs in production): the coder is `adam-agent`
/// over `agent.embedded` and the coder block, which the operator runs with `ADAM_PROFILE=coder`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Binary {
    /// The one binary: serves an agent folder, or, with `agent.embedded` and the coder block, runs the coder profile.
    #[serde(rename = "adam-agent")]
    AdamAgent,
}

impl Adam {
    /// Whether the container runs the coder: `adam-agent` over the embedded agent (`ADAM_PROFILE=coder`). A config
    /// that mixes the coder and a folder is refused by `validate` and by the CRD's rules.
    #[must_use]
    pub fn is_coder(&self) -> bool {
        self.agent.embedded.is_some()
    }
}

/// Where the agent comes from: a folder, or the one compiled into the binary.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("has(self.folder) != has(self.embedded)").message("exactly one of agent.folder and agent.embedded"))]
pub struct AgentSource {
    /// An agent that is only a folder, served by `adam-agent`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<Folder>,

    /// The agent compiled into the binary: the coder (`ADAM_PROFILE=coder`). No settings: `{}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedded: Option<Empty>,
}

/// An agent folder, mounted read-only at `/etc/adam/agent` (`ADAM_AGENT_DIR`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("has(self.files) != has(self.configMapRef)").message("exactly one of agent.folder.files and agent.folder.configMapRef"))]
pub struct Folder {
    /// The whole folder inline: relative path to content. A ConfigMap holds 1 MiB, which is the
    /// folder's size limit in v0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<BTreeMap<String, String>>,

    /// A ConfigMap of the same namespace that holds the folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_map_ref: Option<NameRef>,
}

/// The settings of the coder profile. A field left out is not set, so the binary's own default applies.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Coder {
    /// Runs advanced at once, per process (`WORKERS`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub workers: Option<i32>,

    /// `MAX_CHECK_CYCLES`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0))]
    pub max_check_cycles: Option<i32>,

    /// `CHECK_TIMEOUT_SECS`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub check_timeout_secs: Option<i64>,

    /// `WORKSPACE_SWEEP_SECS`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub workspace_sweep_secs: Option<i64>,

    /// `WORKSPACE_PLACEMENT`: `""`, `shared`, `affinity` or `isolated`. Checked by the reconciler,
    /// which mirrors the adam-rs chart's rules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_placement: Option<String>,

    /// `ALLOWED_REPO_HOSTS`.
    #[serde(default)]
    pub allowed_repo_hosts: Vec<String>,

    /// `GITHUB_API_URL`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_api_url: Option<String>,

    /// `PR_DRAFT`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_draft: Option<bool>,

    /// `GIT_AUTHOR_NAME` and `GIT_AUTHOR_EMAIL`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_author: Option<GitAuthor>,

    /// `CREATE_REPO_OWNERS`. Empty: the tool stays off.
    #[serde(default)]
    pub create_repo_owners: Vec<String>,

    /// `OPENCODE_MODEL`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opencode_model: Option<String>,

    /// The language-server tools of the coder (`file_diagnostics`, `find_definition`, `find_references`):
    /// `true` is `LANGUAGE_SERVERS=on`, `false` is `off`. Unset: adam's own default (on). Only the coder reads it:
    /// `adam-agent` exits 78 on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language_servers: Option<bool>,

    /// `MAX_ACCESS_TIER`: the highest access tier a person may pick for a message, on every role.
    /// Unset: `auto`. `bypass` (renaming and deleting repositories) is the deployment's opt-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_access_tier: Option<AccessTierCap>,

    /// How the coder authenticates to GitHub.
    pub github: Github,

    /// Run pods (D15, adam-rs ADR 0019 and 0041): the commands of a run, `run_command`, `run_checks` and
    /// OpenCode, run in a pod of their own, which sees only its own run and none of the coder's secrets,
    /// and not in the coder's container, where they could read the GitHub App's private key. Absent: no
    /// run pods, and the objects of an agent are exactly what they were. Present: the operator makes what
    /// the coder's chart makes for them (the pod template, a service account that may make and exec in
    /// pods, a quota, a network policy and the parameters of the admission policy that guards the pods
    /// it may make) and sets `RUN_ENVIRONMENT=kubernetes` and the `RUN_POD_*` variables. Needs an operator
    /// whose chart has run pods on (`runPods.enabled`, `runPodClasses`): with none, the config is
    /// `ConfigInvalid`, saying so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_pods: Option<RunPods>,

    /// Repositories the coder may **read** beside the one a run works on, and never write (adam-rs `references:` of the agent's
    /// files, and `ADAM_REFERENCES_FILE`): a key of a ConfigMap or a Secret of the same namespace that holds
    /// `{"references": [{"name", "url", "branch"?, "description"}]}`. The operator mounts the key read-only in the pods that run
    /// workers and sets `ADAM_REFERENCES_FILE` to it; adam adds the references to the agent's own, and refuses at start
    /// (exit 78) a name both declare, an address its workspace policy refuses and a file that is not references. A Secret is for a
    /// file whose addresses carry a credential. Absent: only the agent's own references. The operator reads neither object, so
    /// an edit of it is not a rollout: restart the pods.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub references: Option<ReferencesFile>,

    /// The certificates of the deployment's private CA, a PEM file: a key of a ConfigMap of the same namespace, mounted read-only
    /// at `/etc/adam/ca/<key>` in every process of the coder. A folder agent carries such a file in its folder; the coder has
    /// none. It sets no variable: name the path where it is needed, `extraEnv` `MCP_CA_FILE` (the tool servers) and
    /// `VERIFY_REDIS_CA_FILE` (the check of a signed call). The operator does not read the object, so an edit of it is not a
    /// rollout: restart the pods.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_bundle: Option<ConfigMapKeyRef>,
}

/// Where the coder's read-only references file is: a key of a ConfigMap, or of a Secret, never both.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("has(self.configMapKeyRef) != has(self.secretKeyRef)").message("exactly one of references.configMapKeyRef and references.secretKeyRef"))]
pub struct ReferencesFile {
    /// A key of a ConfigMap of the same namespace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_map_key_ref: Option<ConfigMapKeyRef>,

    /// A key of a Secret of the same namespace. The Secret is mounted into the coder's container as a file, never read by the operator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_key_ref: Option<SecretKeyRef>,
}

/// Run pods for the coder (`coder.runPods`). The only field is the size of a pod; everything else
/// (the image, the quota, the network policy, the timings) is the deployment's, in the operator
/// chart's `runPods` block.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunPods {
    /// A class of the operator chart's `runPodClasses`, by name (`standard`: 250m CPU and 512Mi of
    /// memory requested, 2Gi of memory at most). It is the resources of the run container. A name the
    /// operator does not have is `ConfigInvalid`, saying which it has.
    #[serde(default = "standard_class")]
    #[schemars(length(min = 1))]
    pub size_class: String,
}

/// The highest access tier a deployment lets a person pick (`access-tier/v1`).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum AccessTierCap {
    /// Read and plan only.
    Plan,
    /// Also change files, commit, push and open pull requests.
    Edits,
    /// Also merge pull requests and create repositories (the coder's default).
    #[default]
    Auto,
    /// Also rename and delete repositories, with no consent form for a repository.
    Bypass,
}

impl AccessTierCap {
    /// The value of `MAX_ACCESS_TIER`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Edits => "edits",
            Self::Auto => "auto",
            Self::Bypass => "bypass",
        }
    }
}

/// The size class of a `runPods` that names none.
pub const STANDARD_CLASS: &str = "standard";

fn standard_class() -> String {
    STANDARD_CLASS.to_owned()
}

/// The author of the coder's commits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GitAuthor {
    /// `GIT_AUTHOR_NAME`.
    pub name: String,
    /// `GIT_AUTHOR_EMAIL`.
    pub email: String,
}

/// The coder's GitHub credential: a GitHub App, a token, an identity or none, exactly one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("[has(self.app), has(self.token), has(self.identity), has(self.none)].filter(x, x).size() == 1").message("exactly one of github.app, github.token, github.identity and github.none"))]
pub struct Github {
    /// A GitHub App.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<GithubApp>,

    /// A token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<GithubToken>,

    /// The GitHub identity of the agent's person (`spec.account` of the `AgentService`): the operator fills `app`
    /// with the App that person made for this agent (its own, else the person's). No account, or no App:
    /// `ConfigInvalid` until they make one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<GithubIdentity>,

    /// No GitHub account (`GITHUB_AUTH=none`): the coder works in projects of its own, clones public repositories and hands
    /// over files. It opens no pull request and has no `github` tools. Needs an adam image that knows the variable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub none: Option<GithubNone>,
}

/// The marker of [`Github::identity`]. It has no field: who the person is and which Kombi it is come from the
/// `AgentService`, so a config cannot name someone else's App.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GithubIdentity {}

/// The marker of [`Github::none`]. It has no field: there is no credential to name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GithubNone {}

/// A GitHub App. The private key is mounted as a file, never an environment variable.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("has(self.installationId) != has(self.owners)").message("exactly one of github.app.installationId and github.app.owners"))]
pub struct GithubApp {
    /// The App's client ID: public, not a secret (`GITHUB_APP_ID`).
    #[schemars(length(min = 1))]
    pub id: String,

    /// The owners whose installation is looked up (`GITHUB_APP_OWNERS`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1))]
    pub owners: Option<Vec<String>>,

    /// One pinned installation (`GITHUB_APP_INSTALLATION_ID`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation_id: Option<i64>,

    /// The Secret key that holds the private key (a PEM file).
    pub private_key_secret_ref: SecretKeyRef,
}

/// A GitHub token (`GITHUB_TOKEN`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GithubToken {
    /// The Secret key that holds the token.
    pub secret_ref: SecretKeyRef,
}

// ------------------------------------------------------------------ model

/// The model the agent talks to, over an OpenAI-compatible endpoint: a `ModelEndpoint` by name
/// (`endpointRef`), or the address and key inline (`baseUrl` and `apiKeySecretRef`), never both.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("!has(self.endpointRef) || (!has(self.baseUrl) && !has(self.apiKeySecretRef))").message("model.endpointRef is exclusive with model.baseUrl and model.apiKeySecretRef"))]
#[x_kube(validation = Rule::new("has(self.endpointRef) || (has(self.baseUrl) && (has(self.apiKeySecretRef) != (has(self.auth) && (self.auth == 'injector' || self.auth == 'device'))))").message("model needs an endpointRef, or a baseUrl with an apiKeySecretRef (a baseUrl alone, with no key, when auth is injector or device)"))]
#[x_kube(validation = Rule::new("(has(self.auth) && self.auth == 'device') == has(self.oauth)").message("model.oauth goes with model.auth device, and model.auth device needs model.oauth"))]
#[x_kube(validation = Rule::new("!has(self.inputModalities) || self.inputModalities.exists(m, m == 'text')").message("model.inputModalities includes text"))]
pub struct Model {
    /// The model alias (`MODEL`).
    #[schemars(length(min = 1))]
    pub model: String,

    /// A `ModelEndpoint` of the same namespace that holds the address and the key (AD-029).
    /// Exclusive with `baseUrl` and `apiKeySecretRef`. The operator reads the endpoint into the same
    /// variables the inline form gives (§60a), so an edit of the endpoint rolls every agent that uses
    /// it. An endpoint that is not there makes the agent `ConfigReferentMissing` (ANR-1159), naming it, until it is applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint_ref: Option<NameRef>,

    /// The endpoint (`MODEL_BASE_URL`): a value or a Secret key. With `apiKeySecretRef`, unless
    /// `endpointRef` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<BaseUrl>,

    /// The Secret key that holds the API key (`MODEL_API_KEY`). With `baseUrl`, unless
    /// `endpointRef` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_secret_ref: Option<SecretKeyRef>,

    /// A JSON object merged into every chat-completions request (`MODEL_EXTRA_BODY`), to make a gateway
    /// or a model emit its reasoning, for example `{reasoning_effort: medium}`. Not a secret: it shows in
    /// the pod's environment. It may not set `model`, `messages`, `tools`, `tool_choice` or `stream`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "free_form_object")]
    pub extra_body: Option<serde_json::Map<String, serde_json::Value>>,

    /// Send the reasoning of earlier turns back to the model, under this member name
    /// (`MODEL_ECHO_REASONING`). Unset: never sent, which is what almost every model wants.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo_reasoning: Option<EchoReasoning>,

    /// How the agent authenticates to the gateway (`model.auth` of adam's configuration file, AD-084): `key`
    /// (the default: the key of `apiKeySecretRef` or of the endpoint, as `MODEL_API_KEY`) or `injector` (the agent
    /// holds no key: every call carries `X-Run-Id` and no `Authorization`, and an injector in front of the model
    /// adds the credential). With `injector` the agent has no key: no `apiKeySecretRef`, and a `ModelEndpoint`
    /// with none. The operator writes the mode into the file, never a variable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<ModelAuth>,

    /// The sign-in of `auth: device`: the OAuth 2.0 issuer, the public client and the scope (`model.oauth` of adam's
    /// configuration file). Needed by `auth: device` and refused with any other. **There is no secret in it**: the
    /// client is a public one, and the code the person types and the token the issuer gives are in the pod's log and
    /// memory, never in an object. The operator writes it into the file, never a variable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth: Option<ModelOauth>,

    /// What the model `model` names can read (`MODEL_INPUT_MODALITIES`): `text`, or `text` and `image`. With `image`
    /// an image the person sends or a tool returns reaches the model. Unset: adam's own default (text only). The
    /// operator writes `text` or `text,image`, whatever the order here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = 2))]
    pub input_modalities: Option<Vec<InputModality>>,

    /// Whether every request carries a `prompt_cache_key` derived from the conversation (`MODEL_PROMPT_CACHE_KEY`):
    /// `off` or `conversation`, so a gateway with a prompt cache routes one conversation together. Unset: adam's own
    /// default (`off`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_cache_key: Option<PromptCacheKey>,

    /// The wire protocol the agent speaks to the gateway (`model.wire` of adam's configuration file, AD-083):
    /// `responses` (adam's default, `/v1/responses`) or `chat` (`/v1/chat/completions`). Unset: the key is not
    /// written and adam keeps its default. **Never an environment variable**: the operator renders the file
    /// `/etc/adam/adam.yaml` and mounts it. `anthropic` is not a value: adam does not build it in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wire: Option<ModelWire>,

    /// The context window of the model `model` names, in tokens (`DEFAULT_MODEL_CONTEXT_WINDOW`): what each
    /// usage report of a call on that alias says as its window, so a screen shows how full the context
    /// is. Unset: reports carry no window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = MAX_CONTEXT_WINDOW), extend("format" = "int64"))]
    pub context_window: Option<u64>,

    /// The reasoning effort of this agent (`model.reasoningEffort`, ADR 0063): one of the levels the
    /// `ModelEndpoint`'s entry for `model` declares. Unset sends nothing. **The operator writes no variable
    /// for it yet**: the coder's seat is the card's levels (from `MODEL_ALIASES_FILE`) and the
    /// orchestrator's per-message `reasoning/v1`, which follow; until then the field is stored and
    /// validated, and reaches no model (§60a).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<ReasoningEffort>,
}

/// The largest `model.contextWindow`: 2^53 - 1, the largest count a usage report carries (what
/// `adam_service::MAX_CONTEXT_WINDOW` accepts).
pub const MAX_CONTEXT_WINDOW: u64 = (1 << 53) - 1;

/// The most members of `model.extraBody` (a schema bound), and the most bytes of its canonical JSON (`validate`):
/// one environment string is limited, and a config that passes must not be a pod that cannot start.
pub const MAX_EXTRA_BODY_MEMBERS: u64 = 64;
/// See [`MAX_EXTRA_BODY_MEMBERS`].
pub const MAX_EXTRA_BODY_BYTES: usize = 16 * 1024;

/// The member a model's earlier reasoning is sent back under.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EchoReasoning {
    /// `reasoning_content`.
    ReasoningContent,
    /// `reasoning`.
    Reasoning,
}

impl EchoReasoning {
    /// The value of `MODEL_ECHO_REASONING`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReasoningContent => "reasoning_content",
            Self::Reasoning => "reasoning",
        }
    }
}

/// The wire protocol of the model gateway: the closed set adam builds in (adam-rs `MODEL_WIRE`, the file key
/// `model.wire`, default `responses`). The source read is in AD-083.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ModelWire {
    /// `/v1/responses`: adam's default.
    Responses,
    /// `/v1/chat/completions`.
    Chat,
}

/// How the agent authenticates to the model gateway: the modes of adam's `model.auth` this platform builds
/// (`leaf`, which needs a leaf source the platform does not give, is not one of them).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ModelAuth {
    /// The agent holds an API key (`MODEL_API_KEY`) and sends it as `Authorization`: adam's default.
    #[default]
    Key,
    /// The agent holds no key. Each call names its run in `X-Run-Id` and an injector adds the credential.
    Injector,
    /// The agent holds no key either: it signs in to an OAuth 2.0 issuer with the device grant (`model.oauth`) and
    /// renews the token. The code the person types is a `WARN` line of the pod's log, so the sign-in is by hand, once
    /// per start (adam-rs ADR 0058).
    Device,
}

/// The sign-in of `model.auth: device` (adam's `model.oauth.*`). A public client: the object holds no secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModelOauth {
    /// The issuer (`model.oauth.issuer`): `https`, or `http` on a loopback address. Its
    /// `/.well-known/openid-configuration` names the device and token endpoints, which must be on its origin.
    #[schemars(length(min = 1, max = MAX_OAUTH_URL))]
    pub issuer: String,

    /// The public client the issuer knows the agent as (`model.oauth.clientId`). Not a secret.
    #[schemars(length(min = 1, max = MAX_OAUTH_WORD), regex(pattern = r"^[!-~]+$"))]
    pub client_id: String,

    /// The scope asked for (`model.oauth.scope`), words joined by single spaces. Unset: adam's own default
    /// (`offline_access`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = MAX_OAUTH_WORD), regex(pattern = r"^[!-~]+( [!-~]+)*$"))]
    pub scope: Option<String>,
}

/// The longest `model.oauth.issuer` (a schema bound).
pub const MAX_OAUTH_URL: u64 = 2048;
/// The longest `model.oauth.clientId` and `model.oauth.scope` (a schema bound).
pub const MAX_OAUTH_WORD: u64 = 512;

/// A kind of input a model can read (`MODEL_INPUT_MODALITIES`).
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum InputModality {
    /// Text: every model reads it, and the list holds it always.
    Text,
    /// Images, as `data:` URL parts, within adam's `MODEL_IMAGE_*` limits.
    Image,
}

impl InputModality {
    /// The word of `MODEL_INPUT_MODALITIES`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Image => "image",
        }
    }
}

/// Whether a request carries a prompt cache key (`MODEL_PROMPT_CACHE_KEY`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PromptCacheKey {
    /// No key: adam's default.
    Off,
    /// A key derived from the conversation id (the first 32 hex digits of its SHA-256, never the id).
    Conversation,
}

impl PromptCacheKey {
    /// The value of `MODEL_PROMPT_CACHE_KEY`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Conversation => "conversation",
        }
    }
}

impl ModelAuth {
    /// The value of the file's `model.auth`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Key => "key",
            Self::Injector => "injector",
            Self::Device => "device",
        }
    }
}

impl ModelWire {
    /// The value of the file's `model.wire`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Responses => "responses",
            Self::Chat => "chat",
        }
    }
}

/// An object whose members the schema does not describe.
fn free_form_object(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    // `nullable` as the sibling optional fields are; `maxProperties` is a bound on what a user can make the pod's
    // environment carry (`validate` also caps the serialised size).
    schemars::json_schema!({
        "type": "object",
        "nullable": true,
        "maxProperties": MAX_EXTRA_BODY_MEMBERS,
        "x-kubernetes-preserve-unknown-fields": true
    })
}

/// The model endpoint: a plain value, or a Secret key when the deployment keeps it out of git.
/// Used by `AgentConfig.spec.model.baseUrl` and `ModelEndpoint.spec.baseUrl`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("has(self.value) != has(self.secretRef)").message("exactly one of baseUrl.value and baseUrl.secretRef"))]
pub struct BaseUrl {
    /// The URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,

    /// The Secret key that holds the URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_ref: Option<SecretKeyRef>,
}

// ------------------------------------------------------------------ tools

/// The tools the agent may use.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Tools {
    /// The read-only GitHub MCP server, as a native sidecar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_mcp: Option<GithubMcp>,

    /// Extra MCP servers, by name, at most 32 (the bound lets an API server price the CEL rules of
    /// a server). Written to a ConfigMap that holds `${VAR}` references only.
    #[serde(default)]
    #[schemars(extend("maxProperties" = 32))]
    pub mcp_servers: BTreeMap<String, McpServer>,

    /// Allow a plain `http://` MCP server on another machine (`MCP_ALLOW_INSECURE`). Never automatic.
    #[serde(default)]
    pub allow_insecure_http: bool,
}

/// The `github-mcp` sidecar. It holds no credential: the coder sends the credentials of each call.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GithubMcp {
    /// Run the sidecar.
    #[serde(default = "yes")]
    pub sidecar: bool,

    /// Its loopback port. Checked again by the reconciler.
    #[serde(default = "github_mcp_port")]
    #[schemars(range(min = 1, max = 65535))]
    pub port: i32,

    /// `GITHUB_HOST` of the sidecar, for GitHub Enterprise. Empty or unset: github.com.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}

fn yes() -> bool {
    true
}

fn github_mcp_port() -> i32 {
    8082
}

impl Default for GithubMcp {
    fn default() -> Self {
        Self {
            sidecar: yes(),
            port: github_mcp_port(),
            host: None,
        }
    }
}

/// One extra MCP server: a `ToolProvider` by name (`providerRef`), or the URL and headers inline,
/// never both.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("!has(self.providerRef) || (!has(self.url) && (!has(self.headers) || self.headers.size() == 0))").message("mcpServers.providerRef is exclusive with url and headers"))]
#[x_kube(validation = Rule::new("has(self.providerRef) || has(self.url)").message("an MCP server needs a url, or a providerRef"))]
pub struct McpServer {
    /// A `ToolProvider` of the same namespace that holds the URL and the headers (AD-029).
    /// Exclusive with `url` and `headers`. The operator reads the provider into the same entry of the
    /// extra MCP file the inline form gives (§60a), so an edit of the provider rolls every agent that
    /// uses it. A provider that is not there makes the agent `ConfigInvalid`, naming it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_ref: Option<NameRef>,

    /// Its `http` or `https` URL, with no user name, password or `${…}` in it (checked by the
    /// reconciler). Required unless `providerRef` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,

    /// Request headers, by header name. Each value is a Secret key. Not with `providerRef`.
    #[serde(default)]
    pub headers: BTreeMap<String, McpHeader>,

    /// The agent starts without it when it is unreachable. Beside a `providerRef` the provider has an
    /// `optional` of its own, and the server is optional when either says so.
    #[serde(default)]
    pub optional: bool,

    /// Load the server on demand: its tools are offered only to a run whose task mentions one of the
    /// keywords, and the model loads them otherwise with the loader tool `load__group__<server>`
    /// (adam-rs ADR 0066). The server's name becomes the group's name, so it is lowercase letters and
    /// digits with single `_`, at most 40 characters (checked by the reconciler). Absent: loaded for every
    /// run. Beside a `providerRef` this one wins when set, else the provider's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<McpWhen>,

    /// Share the images, audio clips and blobs the server's tools return with the person as files of the
    /// run, instead of describing them to the model (`files: true` of adam-rs `mcp.json`). Beside a
    /// `providerRef` the provider has a `files` of its own, and the files are shared when either says so.
    #[serde(default)]
    pub files: bool,

    /// The tools of the server that wait for the person's yes before each call (`APPROVAL_TOOLS` of adam-rs,
    /// `approvals/v1`), at most 32: a tool's own name (`send`), or its start and a `*` (`send_*`, or `*` for
    /// every tool). Beside a `providerRef` the provider has a list of its own and both hold: an agent adds to it
    /// and never takes from it. Not for the coder, which never asks. The agent's image must read
    /// `APPROVAL_TOOLS`: an older one asks about nothing. Empty: only the provider's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(length(max = 32), inner(length(min = 1, max = 64)))]
    pub require_approval: Vec<String>,
}

/// When an MCP server's tools are loaded (`when` of adam-rs `mcp.json`): the words of a task that load them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct McpWhen {
    /// The words, any one of which in the run's task (ignoring case) loads the server's tools: 1 to 16,
    /// each 1 to 64 characters with no control character (checked by the reconciler).
    #[schemars(length(min = 1, max = 16), inner(length(min = 1, max = 64)))]
    pub keywords: Vec<String>,
}

/// A header whose value is a Secret key.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct McpHeader {
    /// Plain text put in front of the secret, e.g. `Bearer `.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,

    /// The Secret key that holds the value. It is named by the variable that carries it.
    pub secret_ref: SecretKeyRef,
}

// ------------------------------------------------------------ environment

/// The image, resources and volumes of the agent's pods. It has the shape of the spec of the
/// later `AgentEnvironment` (§8), so a `*Ref` can join it additively.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Environment {
    /// The image. adam-rs ships one image for both binaries. Absent: the operator's default coder
    /// image (AD-029, the operator's file key `defaults.agentImage`; with no default configured, a config
    /// with no image is `ConfigInvalid`). An agent may still pin its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<Image>,

    /// CPU and memory of the agent container.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resources: Option<ResourceRequirements>,

    /// The shared package cache: a claim you manage, mounted at `/cache` in every pod that runs
    /// toolchains (adam-rs ADR 0040). Unset: `/cache` is a directory of the container.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<Cache>,

    /// Volumes. None: the operator renders a Deployment.
    #[serde(default)]
    pub volumes: Vec<Volume>,

    /// The pod's `terminationGracePeriodSeconds`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0))]
    pub termination_grace_period_seconds: Option<i64>,

    /// Projected service-account tokens for an audience of the deployment's PKI (AD-063): the identity the agent presents to the
    /// issuer that gives it a leaf (adam-rs ADR 0109, `LEAF_SOURCE=issuer`). Each is one file, `token`, in the directory it is mounted at,
    /// in the agent container alone. The pod runs as a ServiceAccount named like the AgentConfig, which **you create** (the operator makes
    /// one only for run pods): the issuer maps that account to the agent's identity. None: the pod holds no token.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audience_tokens: Vec<AudienceToken>,
}

/// A projected service-account token (§8): the credential of the agent's own account, for one audience that is not the API server's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AudienceToken {
    /// The volume's name: a DNS label, unique among the volumes and tokens of the config.
    #[schemars(length(min = 1))]
    pub name: String,

    /// The audience the token is projected for: the issuer's, never the API server's. At most 256 bytes, with no white space
    /// at either end.
    #[schemars(
        length(min = 1, max = 256),
        regex(pattern = r"^[^ \t\n\x0b\f\r]([\s\S]*[^ \t\n\x0b\f\r])?$")
    )]
    pub audience: String,

    /// Its lifetime in seconds, 600 to 86400. The kubelet renews it while the pod runs.
    #[schemars(range(min = 600, max = 86_400))]
    pub expiration_seconds: u32,

    /// The directory the token's file `token` is mounted in. An absolute path.
    #[schemars(length(min = 1))]
    pub mount_path: String,
}

/// The package cache of the agent's pods: npm's, pnpm's and cargo's caches, which the image keeps under
/// `/cache`. One trust domain: whatever a run writes there every run reads, so share the claim only with
/// agents you trust.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Cache {
    /// The name of a PersistentVolumeClaim in the service's namespace, `ReadWriteMany`, that you manage and
    /// whose root is writable by uid and gid 10001. The operator creates and deletes nothing; a missing
    /// claim keeps the pod `Pending`.
    #[schemars(length(min = 1))]
    pub existing_claim: String,
}

/// An image.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Image {
    /// The reference: a tag, or a tag and a digest.
    #[serde(rename = "ref")]
    #[schemars(length(min = 1))]
    pub reference: String,
}

/// A volume of the agent's pods (§8).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Volume {
    /// The volume's name; the claim template of a StatefulSet is named after it.
    #[schemars(length(min = 1))]
    pub name: String,

    /// Who shares the volume (§28). v0 uses `agent`; the reconciler refuses the others.
    pub scope: VolumeScope,

    /// Where it is mounted.
    #[schemars(length(min = 1))]
    pub mount_path: String,

    /// What backs it.
    pub source: VolumeSource,
}

/// Who shares a volume (§28).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum VolumeScope {
    /// Destroyed after a run.
    Run,
    /// Shared between the runs of one AgentService.
    Agent,
    /// Shared by the agents of a project.
    Project,
}

/// What backs a volume. Only `persistent` exists in v0.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct VolumeSource {
    /// A persistent volume claim.
    pub persistent: PersistentVolume,
}

/// A persistent volume claim.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PersistentVolume {
    /// Requested size, e.g. `20Gi`.
    pub size: Quantity,

    /// Storage class. Unset: the cluster's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_class: Option<String>,

    /// One claim per replica (a StatefulSet's `volumeClaimTemplate`), or a single shared claim.
    #[serde(default)]
    pub per_replica: bool,
}

// --------------------------------------------------------------- security

/// The pod's security context. The rest of it is fixed: no service-account token, `runAsNonRoot`,
/// `seccompProfile: RuntimeDefault`, no capabilities, no privilege escalation.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Security {
    /// `runAsUser`. Unset: 10001, the adam image's user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub run_as_user: Option<i64>,

    /// `runAsGroup`. Unset: 10001.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub run_as_group: Option<i64>,

    /// `fsGroup`. Unset: 10001.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub fs_group: Option<i64>,

    /// `fsGroupChangePolicy`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fs_group_change_policy: Option<FsGroupChangePolicy>,
}

/// `fsGroupChangePolicy` of a pod.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum FsGroupChangePolicy {
    /// Only when the root of the volume has the wrong owner.
    OnRootMismatch,
    /// Always.
    Always,
}

impl Tools {
    /// Nothing is set: the form the inline field has when a config names none (and when it names a `toolUniverseRef`).
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl Environment {
    /// Nothing is set: the form the inline field has when a config names none (and when it names an `environmentRef`).
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl Security {
    /// Nothing is set: the form the inline field has when a config names none (and when it names a `securityRef`).
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}
