//! The agent form (§60a, "Screens": *Coder* and *Folder agent*).
//!
//! One form with a variant per kind of what is particular to it. **Invalid states that cost nothing to
//! forbid are not representable**: a coder has a GitHub App and no instructions, a folder agent has
//! files and no GitHub App, an A2A image has its own image and no model, and a secret is a
//! [`SecretPick`] and never a string. A body with a member the form does not have is refused whole
//! (`deny_unknown_fields`: a `400`, "a body that is not a form"); a *value* that is wrong (a name that is
//! too long, a count out of range) is the `422` of [`validate_agent`](crate::validate_agent), with the
//! field.
//!
//! The form mirrors what the custom resources say, field by field, **including whether a field may be
//! absent** (`description`, `audience`, `workers`, `prDraft`, `opencodeModel`, `image`, `model` are
//! `Option`s, as in the objects): a form that wrote an absent field as an empty one would change an object
//! the person did not edit. Defaults of the *screen* (the audience `agent.use:<name>`, the OpenCode model
//! "the same as the model", `optional` on, the A2A image's port and paths) are the client's to fill in;
//! defaults of the *deployment* are [`Defaults`](crate::Defaults)', and are in no form.

use std::collections::{BTreeMap, BTreeSet};

use aap_api::{A2A_CARD_PATH, A2A_HEALTH_PATH, A2A_PORT};
use serde::{Deserialize, Serialize};

use crate::secret::SecretPick;

/// The three kinds of agent the dashboard makes (AD-033, §60a; the third since K11b, AD-054): a coder
/// (`adam-agent` over the embedded agent), a folder agent (`adam-agent`) and an image that serves A2A itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentKind {
    /// A coding task to a verified pull request: `adam-agent` with `ADAM_PROFILE=coder`, the agent compiled into the image.
    Coder,
    /// An agent that is only a folder, served by `adam-agent`.
    Folder,
    /// A bring-your-own image that serves A2A itself (`harness.type: a2a`, AD-054).
    A2a,
}

/// The agent form: what an administrator edits about a coder or a folder agent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentForm {
    /// The agent's name, and the name of both its objects. `^[a-z][a-z0-9-]{0,38}[a-z0-9]$`, unique, fixed
    /// after the create.
    pub name: String,
    /// The title the agent is listed with (`registry.title`), 1 to 80 characters.
    pub title: String,
    /// What the agent does, in a sentence (`description`), at most 500 characters.
    #[serde(default)]
    pub description: Option<String>,
    /// Tags (`registry.tags`): at most 16, each 1 to 64 characters of lower-case words and dashes.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Who the agent belongs to (`spec.owner`): 1 to 63 characters of lower-case letters, digits, `-` and `_`.
    /// Absent: nobody's. Set by the orchestrator through the owner-scoped routes; an administrator may set it too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// The account the agent's own pods' minutes are for (`spec.account`): the person's opaque id from the identity
    /// provider (the `sub`, trimmed and lower-cased), 1 to 128 bytes of `[A-Za-z0-9._:/-]`. An e-mail is never one.
    /// Absent: nobody's, a shared agent. Only a caller that holds `platform:agents.own` (the orchestrator) may
    /// name or change it (AD-073); a person's save carries the stored value over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// Scale to zero (`spec.suspend`): the Suspend and Resume actions.
    #[serde(default)]
    pub suspend: bool,
    /// The model: an endpoint and an alias. **Absent only for an A2A image**, which gets none from the
    /// platform (AD-054); required of a coder and of a folder agent, and refused on an A2A image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelChoice>,
    /// The tool servers (`ToolProvider`s) the agent uses, by name. A set: the objects keep them by name, and
    /// a name said twice is said once.
    #[serde(default)]
    pub tool_servers: BTreeSet<String>,
    /// Allow a plain `http://` tool server on another host (`tools.allowInsecureHttp`). It covers **every**
    /// server of the agent. Never automatic.
    #[serde(default)]
    pub allow_insecure_http: bool,
    /// The agent's own image, under *Advanced*. Absent: the operator's default coder image (AD-029).
    #[serde(default)]
    pub image: Option<String>,
    /// A shared `AgentEnvironment` of the namespace, by name (`environmentRef.name`). It stands for the image, the
    /// resources and the volumes, so `image` is absent with it and the deployment's part holds neither. Absent: inline,
    /// and absent on the wire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    /// A shared `SecurityProfile` of the namespace, by name (`securityRef.name`). It stands for the deployment's
    /// `security`, which is empty with it. Absent: the deployment's, and absent on the wire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security_profile: Option<String>,
    /// A shared `ToolUniverse` of the namespace, by name (`toolUniverseRef.name`). It stands for the agent's tools, so
    /// `toolServers` is empty and `allowInsecureHttp` false with it, and the deployment's part has no `githubMcp`.
    /// Absent: inline, and absent on the wire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_universe: Option<String>,
    /// A shared `AccessPolicy` of the namespace, by name (`authorization.policyRef.name`). It stands for `audience`,
    /// which is absent with it. Absent: inline, and absent on the wire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<String>,
    /// Who may use the agent (`access.audience`, AD-028): the values of a person's roles claim that admit
    /// them, by convention `agent.use:<name>`; `*` admits everyone. Absent or empty: administrators only.
    #[serde(default)]
    pub audience: Option<Vec<String>>,
    /// The most tool calls of one model turn that run at once (`harness.adam.maxParallelToolCalls`,
    /// `MAX_PARALLEL_TOOL_CALLS`), 1 to 32. Absent: adam's own default (10), and absent on the wire when absent. Refused on an
    /// A2A image, which is not adam.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_parallel_tool_calls: Option<i32>,
    /// The limits of the sessions of one conversation (`harness.adam.sessions`, `SESSION_*`). Absent: adam's defaults, and
    /// absent on the wire when absent. Refused on an A2A image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sessions: Option<SessionsForm>,
    /// Push notifications (`interfaces.a2a.push`, `A2A_PUSH_*`): **present is on**. Absent: off, and absent on the wire when
    /// absent. Refused on an A2A image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a2a_push: Option<A2aPushForm>,
    /// The signature of the agent card (`interfaces.a2a.cardSigning`, `A2A_CARD_SIGNING_*`): **present is on**, with the
    /// private key as a **reference** to an offered Secret key. Absent: the card is unsigned, and absent on the wire when
    /// absent. Refused on an A2A image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a2a_card_signing: Option<CardSigningForm>,
    /// The largest file the agent sends inline (`harness.adam.uploadsInlineMaxBytes`, `UPLOADS_INLINE_MAX_BYTES`, `uploads/v1`),
    /// 1 to 268435456 bytes (256 MiB); a larger one asks for an upload slot. Absent: adam's own default (10 MiB), and absent on
    /// the wire when absent. Refused on an A2A image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uploads_inline_max_bytes: Option<i64>,
    /// How long the agent must report no work before it sleeps (`spec.scaling.idleTimeout`, AD-058, AD-087): a duration
    /// such as `10m`, matching `^[1-9][0-9]*[smh]$` and from `1m` to `24h`. Absent: the agent never sleeps, and absent on the
    /// wire when absent. Refused on an A2A image, which has no activity listener.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_timeout: Option<String>,
    /// What is particular to the kind.
    pub agent: AgentKindForm,
}

/// The limits of the sessions of one conversation (`harness.adam.sessions`): each absent is adam's own default.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionsForm {
    /// The most sessions open at once (`SESSION_MAX_OPEN`), 1 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_open: Option<i32>,
    /// The most rounds working at once (`SESSION_MAX_WORKING`), 1 to 32 and at most `maxOpen` (16 when it is absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_working: Option<i32>,
    /// The most rounds one session may have (`SESSION_MAX_ROUNDS`), 2 to 200.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_rounds: Option<i32>,
    /// Days a kept-open session may sit idle (`SESSION_IDLE_DAYS`), 1 to 365.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_days: Option<i32>,
}

/// Push notifications of the A2A server: the webhooks a client may name, and two timings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct A2aPushForm {
    /// The webhooks a client may name (`push.allowedUrls`): URL prefixes (`https://hooks.example.com/a2a/`) or hosts
    /// (`hooks.example.com`, `*.example.com`, `host:8443`), at least one and at most 32, `https` only, with no comma or space.
    pub allowed_urls: Vec<String>,
    /// How long a notification may keep failing before delivery to that webhook is abandoned (`push.giveUpAfterSecs`), 1 to
    /// 604800. Absent: adam's own default (3600).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub give_up_after_secs: Option<i64>,
    /// How long one request to a webhook may take (`push.requestTimeoutSecs`), 1 to 120. Absent: adam's own default (15).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_timeout_secs: Option<i32>,
}

/// The signature of the agent card: where the key is, and what the signature says of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CardSigningForm {
    /// Where the private key is (a PKCS#8 PEM, ECDSA P-256 or Ed25519): **a reference** to an offered key
    /// (`cardSigning.privateKeySecretRef`), which needs the permission `platform:secrets.pick`. Mounted read-only as a file.
    pub key: SecretPick,
    /// The `kid` of the signature (`cardSigning.keyId`). Absent: the key's RFC 7638 thumbprint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    /// The `jku` in the signature's header (`cardSigning.jku`): the https URL where clients fetch the key set. Absent: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jku: Option<String>,
}

/// The model of an agent: a `ModelEndpoint` by name and one of its aliases, or one typed by hand, and
/// what the model itself needs (`model.extraBody`, `model.echoReasoning`, `model.contextWindow`, K1; a
/// form since parity gap 16).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelChoice {
    /// The `ModelEndpoint` (`model.endpointRef.name`).
    pub endpoint: String,
    /// The alias (`model.model`). The endpoint's `models` are offers: nothing checks that it serves this one.
    pub model: String,
    /// Members merged into every chat-completions request (`model.extraBody`, `MODEL_EXTRA_BODY`), for a
    /// gateway or a model that needs them. Never `model`, `messages`, `tools`, `tool_choice` or `stream`
    /// (the operator refuses them), at most 64 members and 16 KiB of canonical JSON. Absent: nothing is
    /// added, and the key is absent from the object too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_body: Option<BTreeMap<String, serde_json::Value>>,
    /// The member the reasoning of earlier turns is sent back under (`model.echoReasoning`,
    /// `MODEL_ECHO_REASONING`): `reasoning_content` or `reasoning`. Absent: never sent, which is what
    /// almost every model wants.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo_reasoning: Option<aap_api::EchoReasoning>,
    /// How the agent authenticates (`model.auth`, AD-084): `key` or `injector`. Absent: `key`. With `injector`
    /// the `ModelEndpoint` must carry no key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<aap_api::ModelAuth>,
    /// The wire protocol of the gateway (`model.wire`, AD-083): `responses` or `chat`. Absent: adam's
    /// default, and the operator writes no `adam.yaml` for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wire: Option<aap_api::ModelWire>,
    /// The model's context window in tokens (`model.contextWindow`, `DEFAULT_MODEL_CONTEXT_WINDOW`), 1 to
    /// 2^53-1, so a usage report can say how full it is. Absent: reports carry no window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    /// The reasoning effort (`model.reasoningEffort`, ADR 0063): one of the levels the `ModelEndpoint`
    /// declares for `model`, absent when the agent picks none. **Stored and validated; it reaches no
    /// model yet** — the coder's card's levels and the orchestrator's `reasoning/v1` follow (§60a).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<aap_api::ReasoningEffort>,
    /// The sign-in of `auth: device` (`model.oauth`): the issuer, the public client and the scope. Needed by `device`, refused
    /// with any other mode. **It holds no secret**: the code a person types is in the pod's log. Absent on the wire when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth: Option<OauthForm>,
    /// What the model reads (`model.inputModalities`, `MODEL_INPUT_MODALITIES`): `text`, or `text` and `image`. Absent:
    /// adam's own default (text only), and absent on the wire when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_modalities: Option<Vec<aap_api::InputModality>>,
    /// Whether requests carry a prompt cache key derived from the conversation (`model.promptCacheKey`,
    /// `MODEL_PROMPT_CACHE_KEY`): `off` or `conversation`. Absent: adam's own default (`off`), and absent on the wire when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_cache_key: Option<aap_api::PromptCacheKey>,
}

/// The sign-in of `model.auth: device`: an OAuth 2.0 issuer and the public client the agent signs in as. No secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OauthForm {
    /// The issuer (`model.oauth.issuer`): `https`, or `http` on a loopback address.
    pub issuer: String,
    /// The public client's id (`model.oauth.clientId`). Not a secret.
    pub client_id: String,
    /// The scope asked for (`model.oauth.scope`), words joined by single spaces. Absent: adam's own default (`offline_access`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}

/// What is particular to a kind of agent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AgentKindForm {
    /// A coder.
    Coder(CoderSettings),
    /// A folder agent.
    Folder(FolderSettings),
    /// An image that serves A2A itself (K11b, AD-054).
    A2a(A2aSettings),
}

/// What a coder has of its own (§60a, *Coder*).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CoderSettings {
    /// The GitHub App, one per coder (AD-033).
    pub github: GithubAppForm,
    /// Owners who may get new repositories (`coder.createRepoOwners`): a subset of the owners. Default none.
    #[serde(default)]
    pub create_repo_owners: Vec<String>,
    /// Runs advanced at once (`coder.workers`), 1 to 16. Absent: the binary's own default.
    #[serde(default)]
    pub workers: Option<i32>,
    /// Pull requests as drafts (`coder.prDraft`). Absent: the binary's own default.
    #[serde(default)]
    pub pr_draft: Option<bool>,
    /// OpenCode's model (`coder.opencodeModel`). Absent: the binary's own default (the screen offers "the
    /// same as the model").
    #[serde(default)]
    pub opencode_model: Option<String>,
    /// The highest access tier a person may pick for a message (`coder.maxAccessTier`, `MAX_ACCESS_TIER`, K1): `plan`,
    /// `edits`, `auto` or `bypass`. Absent: the coder's own default (`auto`), and absent on the wire when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_access_tier: Option<aap_api::AccessTierCap>,
    /// The coder's language-server tools (`coder.languageServers`, `LANGUAGE_SERVERS`): `true` is on, `false` off. Absent:
    /// adam's own default (on), and absent on the wire when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language_servers: Option<bool>,
    /// The commands of a run in pods of their own (`coder.runPods.sizeClass`, slice D15): a size class of the
    /// operator's chart, offered by `GET /v1/info` (`runPodSizeClasses`). Absent: no run pods, and a GitHub App coder
    /// runs its commands next to the App's private key (the access tiers are no boundary against a command).
    /// Absent on the wire when absent, so a form with no run pods is the wire form it was before the field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_pod_size_class: Option<String>,
    /// Repositories the coder may read and never write (`coder.references`, `ADAM_REFERENCES_FILE`): where the file of references is,
    /// a key of a ConfigMap or an offered key of a Secret. Absent: only the agent's own references, and absent on the wire when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub references: Option<ReferencesForm>,
}

/// Where a coder's file of references is: exactly one of a ConfigMap key and a Secret key, so that a form cannot say both. The file is
/// `{"references": [{"name", "url", "branch"?, "description"}]}`; its content is adam's to check when the coder starts, and the form
/// never holds it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "from", rename_all = "camelCase")]
pub enum ReferencesForm {
    /// A key of a ConfigMap of the namespace (`references.configMapKeyRef`). Not a secret: a ConfigMap holds none.
    #[serde(rename_all = "camelCase")]
    ConfigMap {
        /// The ConfigMap's name.
        name: String,
        /// The key in it, which is the file's name in the pod.
        key: String,
    },
    /// An offered key of a Secret (`references.secretKeyRef`), for a file whose addresses carry a credential: **a reference** to an
    /// offered key, which needs the permission `platform:secrets.pick`.
    #[serde(rename_all = "camelCase")]
    Secret {
        /// The Secret key.
        secret: SecretPick,
    },
}

/// The GitHub App of a coder: its id, its private key as an offered secret key, and the owners it acts on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GithubAppForm {
    /// The App's client ID: public, not a secret (`github.app.id`).
    pub app_id: String,
    /// Where the App's private key is: **a reference** to an offered key (`github.app.privateKeySecretRef`),
    /// which needs the permission `platform:secrets.pick`.
    pub private_key: SecretPick,
    /// The GitHub logins the coder may act on (`github.app.owners`, `GITHUB_APP_OWNERS`): at least one,
    /// `^[A-Za-z0-9](?:[A-Za-z0-9-]{0,38})$`, and never `*`.
    pub owners: Vec<String>,
}

/// What a folder agent has of its own (§60a, *Folder agent*): its folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FolderSettings {
    /// The folder, inline: relative path to content. `instructions.md` is in it, with its front matter;
    /// more files by relative path (`skills/…`); no `mcp.json` (the tools come from the Tool servers
    /// screen); at most 1 MiB in all.
    pub files: BTreeMap<String, String>,
    /// The highest access tier a person may pick for a message (`harness.adam.maxAccessTier`, `MAX_ACCESS_TIER`,
    /// `access-tier/v1`): `plan`, `edits`, `auto` or `bypass`. Absent: `auto`, and absent on the wire when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_access_tier: Option<aap_api::AccessTierCap>,
}

/// What an image that serves A2A itself has of its own (§60a, *A2A image*; AD-054, K11b): the image, where
/// it serves, and the variables it gets. The platform gives it no model, no tools and no variables of its
/// own, so these are the whole of what it is told.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct A2aSettings {
    /// The image (`harness.a2a.image`). The harness's own: a form's `image` is the adam-rs agent's, and the
    /// operator refuses both at once. It needs a tag or a digest and an allowed registry, as any image does.
    pub image: String,
    /// The port it serves on (`harness.a2a.port`), 1 to 65535. Prefilled with the default, 8080.
    #[serde(default = "default_port")]
    pub port: i32,
    /// Where it serves its agent card (`harness.a2a.cardPath`): an absolute path, and what the registry
    /// lists as the agent's card.
    #[serde(default = "default_card_path")]
    pub card_path: String,
    /// The path that answers 200 while it serves (`harness.a2a.healthPath`): its startup and readiness
    /// probes.
    #[serde(default = "default_health_path")]
    pub health_path: String,
    /// The variables the image gets (`harness.a2a.env`): each a plain value or a Secret key, never both.
    /// The platform invents none, except the service's own `A2A_BEARER_TOKENS`.
    #[serde(default)]
    pub env: Vec<A2aEnvForm>,
}

/// One variable of an A2A image: a plain value, or a key of an offered Secret. Never both, and never a
/// value in a field named for a secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct A2aEnvForm {
    /// The variable's name (`[A-Za-z_][A-Za-z0-9_]*`), once.
    pub name: String,
    /// A plain value. Never a secret: that is [`secret`](Self::secret).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Where the value is: **a reference** to an offered key (`harness.a2a.env[].secretKeyRef`), which needs
    /// the permission `platform:secrets.pick`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<SecretPick>,
}

fn default_port() -> i32 {
    A2A_PORT
}

fn default_card_path() -> String {
    A2A_CARD_PATH.to_owned()
}

fn default_health_path() -> String {
    A2A_HEALTH_PATH.to_owned()
}

impl AgentForm {
    /// Which kind of agent this is.
    pub fn kind(&self) -> AgentKind {
        match self.agent {
            AgentKindForm::Coder(_) => AgentKind::Coder,
            AgentKindForm::Folder(_) => AgentKind::Folder,
            AgentKindForm::A2a(_) => AgentKind::A2a,
        }
    }

    /// The secret keys the form names, each with the form field that names it. **A write whose body names
    /// one needs `platform:secrets.pick` besides the write's own permission** (AD-032, §60a): the router
    /// asks [`names_a_secret`](Self::names_a_secret).
    pub fn secret_picks(&self) -> Vec<(String, &SecretPick)> {
        let mut picks = match &self.agent {
            AgentKindForm::Coder(c) => {
                let mut picks = vec![("agent.github.privateKey".to_owned(), &c.github.private_key)];
                if let Some(ReferencesForm::Secret { secret }) = &c.references {
                    picks.push(("agent.references.secret".to_owned(), secret));
                }
                picks
            }
            AgentKindForm::Folder(_) => Vec::new(),
            AgentKindForm::A2a(a) => a
                .env
                .iter()
                .enumerate()
                .filter_map(|(i, e)| {
                    e.secret
                        .as_ref()
                        .map(|pick| (format!("agent.env[{i}].secret"), pick))
                })
                .collect(),
        };
        if let Some(signing) = &self.a2a_card_signing {
            picks.push(("a2aCardSigning.key".to_owned(), &signing.key));
        }
        picks
    }

    /// Whether the form names a secret key.
    pub fn names_a_secret(&self) -> bool {
        !self.secret_picks().is_empty()
    }
}
