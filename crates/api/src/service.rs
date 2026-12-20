//! `AgentService`: the stable, addressable agent (§59a, "The v0 CRDs").

use k8s_openapi::api::core::v1::ResourceRequirements;
use k8s_openapi::api::networking::v1::NetworkPolicyPeer;
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use kube::{CustomResource, KubeSchema};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::common::{NameRef, SecretKeyRef};
use crate::status::AgentServiceStatus;

/// The desired state of an agent as a service: which config it runs, which interfaces it
/// serves, how it scales and where its ledger lives.
// kube-derive's repeated `printcolumn(type_ = …)` trips this lint (a false positive).
#[allow(clippy::duplicated_attributes)]
#[derive(CustomResource, KubeSchema, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[kube(
    group = "agents.vymalo.com",
    version = "v1alpha1",
    kind = "AgentService",
    plural = "agentservices",
    namespaced,
    status = "AgentServiceStatus",
    derive = "PartialEq",
    doc = "A durable, addressable adam-rs agent service. It names an AgentConfig and the operator makes the workload, Service, NetworkPolicy and storage for it.",
    printcolumn(name = "State", type_ = "string", json_path = ".status.state"),
    printcolumn(name = "Config", type_ = "string", json_path = ".spec.configRef.name"),
    printcolumn(
        name = "Replicas",
        type_ = "integer",
        json_path = ".status.runtime.replicas"
    ),
    printcolumn(
        name = "Age",
        type_ = "date",
        json_path = ".metadata.creationTimestamp"
    )
)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("!(has(self.authorization) && has(self.access) && has(self.access.audience))").message("authorization.policyRef is exclusive with access.audience"))]
pub struct AgentServiceSpec {
    /// What the agent does, in a sentence. Listed in the agent registry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,

    /// The person or account this agent belongs to, as the orchestrator names them: 1 to 63 characters of
    /// lower-case letters, digits, `-` and `_`. Absent: nobody's, and no owner-scoped route of the Platform API
    /// can touch it. Changing it never restarts the agent (it is not in the digest). It is **not** the Kubernetes
    /// owner reference of a pod.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = 63), regex(pattern = r"^[a-z0-9][a-z0-9_-]*$"))]
    pub owner: Option<String>,

    /// The account this agent's own pods' minutes are for: the person's opaque id from the identity provider (the `sub`,
    /// trimmed and lower-cased), 1 to 128 bytes of `[A-Za-z0-9._:/-]`; an `@` is never one, so an e-mail is not an account.
    /// The Platform API writes it only for a caller that holds `platform:agents.own`; write access to the `AgentService`
    /// itself is the trust boundary. Absent: nobody's, a shared agent.
    /// Changing it never restarts the agent (it is not in the digest). It is **not** `owner`, the orchestrator's pseudonym.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = 128), regex(pattern = r"^[A-Za-z0-9._:/-]+$"))]
    pub account: Option<String>,

    /// The AgentConfig, in the same namespace, this service runs.
    pub config_ref: NameRef,

    /// The protocol surfaces the service serves. Nothing is exposed by default.
    #[serde(default)]
    pub interfaces: Interfaces,

    /// How many processes run, and in which topology.
    #[serde(default)]
    pub scaling: Scaling,

    /// Scale the workload to zero replicas. The only scale-to-zero of v0.
    #[serde(default)]
    pub suspend: bool,

    /// Where the agent's durable run ledger lives.
    pub store: Store,

    /// Who may reach the service.
    #[serde(default)]
    pub access: Access,

    /// Who may use the agent, by a shared `AccessPolicy` of the same namespace (AD-091). Exclusive with
    /// `access.audience`. The kind is not served yet: a service that names a policy is `ConfigInvalid` until it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization: Option<Authorization>,

    /// How the agent is listed in the agent registry.
    #[serde(default)]
    pub registry: Registry,

    /// What happens to data (work volumes, an operator-owned database) when the service is deleted.
    #[serde(default)]
    pub deletion_policy: DeletionPolicy,

    /// The release channels of the service (AD-059, §10a). Absent: one revision, replaced in place, and the
    /// workload keeps the name `<service>`. Present: a channel is a pointer to an `AgentConfig`, and the
    /// operator names a workload per live revision (`<service>-r<n>`). The dashboard's forms cannot say it:
    /// an object that carries it is YAML only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<Release>,
}

/// The release channels of a service (AD-059, §10a): `defaultChannel` and the channels, each a pointer to an
/// `AgentConfig`. A channel is a name that points at a revision; moving it is editing one line, and a rollback
/// is moving it back. The platform is the only owner of channel state (§12a).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("self.channels.all(k, k.size() <= 32 && k.matches('^[a-z0-9]([a-z0-9-]*[a-z0-9])?$'))").message("release.channels: a channel name is at most 32 characters of lower-case letters, digits and -, starting and ending with a letter or a digit"))]
#[x_kube(validation = Rule::new("self.defaultChannel in self.channels").message("release.defaultChannel names one of release.channels"))]
pub struct Release {
    /// The channel a request that names none gets. One of `channels`.
    #[schemars(length(min = 1, max = 32))]
    pub default_channel: String,

    /// Channel name to what it points at: at most 8 channels.
    #[schemars(extend("maxProperties" = 8))]
    pub channels: std::collections::BTreeMap<String, ChannelTarget>,
}

/// What a channel points at: an `AgentConfig`, or a snapshot of a revision made earlier (AD-088). Exactly one of the two.
///
/// `configRef` serves what that config says now. `revisionRef` serves the revision an `AgentRevision` recorded, rebuilt from
/// the snapshot alone, so moving a channel to an older revision is a rollback that needs no config.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("has(self.configRef) != has(self.revisionRef)").message("a channel names exactly one of configRef and revisionRef"))]
pub struct ChannelTarget {
    /// The `AgentConfig`, in the service's namespace, the channel points at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_ref: Option<NameRef>,

    /// The `AgentRevision` of this service, in its namespace, the channel points at. Named `<service>-r<n>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision_ref: Option<NameRef>,
}

/// An agent's owner (`AgentService.spec.owner`): 1 to 63 characters of lower-case letters, digits, `-` and `_`, starting
/// with a letter or a digit. Never a path separator or a space: it is a segment of a route.
pub fn is_owner_name(s: &str) -> bool {
    let mut bytes = s.bytes();
    s.len() <= 63
        && bytes
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// The protocol surfaces of a service (§11). Only A2A is served in v0.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Interfaces {
    /// The A2A surface.
    #[serde(default)]
    pub a2a: A2aInterface,
    /// The Responses surface. Exists for the target design; v0 refuses `true`.
    #[serde(default)]
    pub responses: UnsupportedInterface,
    /// The MCP surface. Exists for the target design; v0 refuses `true`.
    #[serde(default)]
    pub mcp: UnsupportedInterface,
}

/// The A2A surface of a service.
// K1: the rule and the default of `enabled` are adam-rs's (its `A2aInterface`), so a document it accepts is read the same.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("(has(self.enabled) && !self.enabled) || has(self.bearerTokensSecretRef)").message("interfaces.a2a needs bearerTokensSecretRef: no token, no server"))]
#[x_kube(validation = Rule::new("(has(self.enabled) && self.enabled) || (!has(self.push) && !has(self.cardSigning))").message("interfaces.a2a.push and interfaces.a2a.cardSigning need interfaces.a2a.enabled: they settle how the A2A server behaves"))]
pub struct A2aInterface {
    /// Serve A2A. Without it the agent is not listed in the registry. Off when omitted, as before K1 (adam-rs's
    /// operator defaults it to on: a manifest that writes `a2a` with only a token reference must not turn a
    /// disabled agent on at the next apply, so this operator does not, and says so in the superset test).
    #[serde(default)]
    pub enabled: bool,

    /// The Secret key that holds the bearer tokens (`A2A_BEARER_TOKENS`). No token, no server:
    /// the agent fails closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bearer_tokens_secret_ref: Option<SecretKeyRef>,

    /// The URL clients reach the agent at (`PUBLIC_URL`). Empty: `http://<name>.<ns>.svc:8080/`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_url: Option<String>,

    /// Push notifications (adam-rs ADR 0030, `A2A_PUSH_*`): a client names a webhook for a task and is told when the
    /// task changes. **Present: on**, and `allowedUrls` is the whole policy. Absent: off, and the card says
    /// `pushNotifications: false`. Only an adam-rs agent: an image that serves A2A itself brings its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub push: Option<A2aPush>,

    /// The signature of the agent card (A2A 1.0, a JWS over the canonical card, `A2A_CARD_SIGNING_*`). **Present: on.**
    /// Absent: the card is unsigned. The key is a Secret key, never a value. Only an adam-rs agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_signing: Option<A2aCardSigning>,
}

/// The most entries of `push.allowedUrls` (a schema bound: it is one environment variable of the pod).
pub const MAX_PUSH_URLS: u64 = 32;
/// The longest entry of `push.allowedUrls` (a schema bound, written in [`PushUrl`]).
pub const MAX_PUSH_URL_LEN: usize = 512;
/// The most seconds a notification may keep failing before delivery is abandoned (`A2A_PUSH_GIVE_UP_AFTER_SECS`): seven days.
pub const MAX_PUSH_GIVE_UP_SECS: i64 = 604_800;
/// The most seconds one request to a webhook may take (`A2A_PUSH_REQUEST_TIMEOUT_SECS`).
pub const MAX_PUSH_REQUEST_SECS: i32 = 120;
/// The longest `cardSigning.keyId` and `cardSigning.jku` (a schema bound).
pub const MAX_CARD_SIGNING_TEXT: u64 = 512;

/// Push notifications of the A2A server. The webhooks' credentials are the clients': the server holds them in its
/// database as the clients gave them, and this object holds none.
///
/// There is no field for `A2A_PUSH_ALLOW_PRIVATE` (webhooks on loopback, private and link-local addresses, and `http`):
/// adam says "development only; never on a cluster", and the operator never sets it (`extraEnv` may not either).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("self.allowedUrls.all(u, !u.startsWith('http://'))").message("push.allowedUrls: plain http is refused (push webhooks are https; http is for a loopback webhook in development only)"))]
pub struct A2aPush {
    /// The webhooks a client may name: URL prefixes (`https://hooks.example.com/a2a/`) or hosts (`hooks.example.com`,
    /// `*.example.com`, `hooks.example.com:8443`), comma-free and space-free (`A2A_PUSH_ALLOWED_URLS`). A client's
    /// webhook that matches none, is not `https` or resolves to a private address is refused. At least one: an empty
    /// list is "off", which is `push` left out.
    #[schemars(length(min = 1, max = MAX_PUSH_URLS))]
    pub allowed_urls: Vec<PushUrl>,

    /// How long one notification may keep failing before delivery to that webhook is abandoned and the reason recorded
    /// (`A2A_PUSH_GIVE_UP_AFTER_SECS`), 1 to 604800. Unset: adam's own default (3600).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 604_800), extend("format" = "int64"))]
    pub give_up_after_secs: Option<i64>,

    /// How long one request to a webhook may take (`A2A_PUSH_REQUEST_TIMEOUT_SECS`), 1 to 120. Unset: adam's own
    /// default (15).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 120))]
    pub request_timeout_secs: Option<i32>,
}

/// One entry of `push.allowedUrls`: 1 to 512 characters with no comma and no white space, as the variable joins the
/// entries with commas.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
#[schemars(extend("minLength" = 1, "maxLength" = 512, "pattern" = r"^[^,\s]+$"))]
pub struct PushUrl(pub String);

/// The signature of the agent card. The private key is a PKCS#8 PEM, ECDSA P-256 or Ed25519, that the operator mounts
/// **read-only as one file** (never a variable) in the pods that serve A2A; the server reads it at startup, so a
/// rotated key needs a restart (`kubectl rollout restart`), and publishes the public key at `/.well-known/jwks.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct A2aCardSigning {
    /// The Secret key that holds the private key (a PKCS#8 PEM file), in the namespace of the service.
    pub private_key_secret_ref: SecretKeyRef,

    /// The `kid` of the signature (`A2A_CARD_SIGNING_KEY_ID`). Unset: the key's RFC 7638 thumbprint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = MAX_CARD_SIGNING_TEXT), regex(pattern = r"^[!-~]+$"))]
    pub key_id: Option<String>,

    /// The `jku` in the signature's header (`A2A_CARD_SIGNING_JKU`): the https URL where clients fetch the key set, for
    /// example `https://agents.example.com/.well-known/jwks.json`. Unset: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = MAX_CARD_SIGNING_TEXT), regex(pattern = r"^https://[!-~]+$"))]
    pub jku: Option<String>,
}

/// A surface the v0 operator does not serve.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
pub struct UnsupportedInterface {
    /// Must be false in v0.
    #[serde(default)]
    #[x_kube(validation = Rule::new("self == false").message("v0 serves A2A only: this interface cannot be enabled"))]
    pub enabled: bool,
}

/// How many processes run, and in which topology.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("!has(self.front) || self.topology == 'split'").message("scaling.front is only allowed with topology: split"))]
#[x_kube(validation = Rule::new("has(self.idleTimeout) || (!has(self.wakeAhead) && !has(self.wakeTimeout))").message("scaling.wakeAhead and scaling.wakeTimeout need scaling.idleTimeout"))]
#[x_kube(validation = Rule::new("has(self.idleTimeout) || !has(self.activityProbe)").message("scaling.activityProbe needs scaling.idleTimeout"))]
pub struct Scaling {
    /// `combined`: one workload runs every role. `split`: a control plane (`<name>-front`) and workers.
    #[serde(default)]
    pub topology: Topology,

    /// Replicas of the workload `<name>` (the adam workers as pods).
    #[serde(default = "one")]
    #[schemars(range(min = 1))]
    pub workers: i32,

    /// The front of a `split` topology.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front: Option<Front>,

    /// How long the agent must report no work before it sleeps (scaled to zero). A duration such as
    /// `15m`, from `1m` to `24h`. Absent: the agent never sleeps (AD-058).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[x_kube(validation = Rule::new("self.matches('^[1-9][0-9]*[smh]$') && duration(self) >= duration('1m') && duration(self) <= duration('24h')").message("scaling.idleTimeout is a duration from 1m to 24h, such as 15m"))]
    pub idle_timeout: Option<String>,

    /// How long before a scheduled firing a sleeping agent is woken. A duration from `10s` to `1h`.
    /// Only with `idleTimeout`; absent: 2m.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[x_kube(validation = Rule::new("self.matches('^[1-9][0-9]*[smh]$') && duration(self) >= duration('10s') && duration(self) <= duration('1h')").message("scaling.wakeAhead is a duration from 10s to 1h, such as 2m"))]
    pub wake_ahead: Option<String>,

    /// How long a request waits for a sleeping agent to wake before the caller is told to retry.
    /// A duration from `5s` to `5m`. Only with `idleTimeout`; absent: 60s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[x_kube(validation = Rule::new("self.matches('^[1-9][0-9]*[smh]$') && duration(self) >= duration('5s') && duration(self) <= duration('5m')").message("scaling.wakeTimeout is a duration from 5s to 5m, such as 60s"))]
    pub wake_timeout: Option<String>,

    /// How the operator asks the agent whether it holds work (AD-075, the contract `activity/v1`), for an
    /// agent whose probe is not derived: an adam-rs agent's probe is the activity listener the operator
    /// renders. Off unless set, and it changes nothing without `idleTimeout`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_probe: Option<ActivityProbe>,
}

/// How the operator asks an agent whether it holds work (AD-075, the contract `activity/v1`): where the
/// agent serves the answer, the Secret its pod reads its copy of the bearer from, and how often and how
/// long to ask. It borrows the shape of a Kubernetes probe, not its effect: a bad answer restarts
/// nothing and removes nothing from a Service; it only decides whether the agent may be scaled to zero.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ActivityProbe {
    /// Where the agent serves the contract: its port and path.
    pub http_get: ActivityHttpGet,
    /// The Secret and key the **agent's pod** reads its copy of the bearer from, by reference only. The
    /// operator sends the bearer it holds in its own configuration and never reads this Secret (AD-024).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_secret_ref: Option<SecretKeyRef>,
    /// How often the agent is asked, in seconds: 1 to 3600. Default 30.
    #[serde(default = "thirty")]
    #[schemars(range(min = 1, max = 3600))]
    pub period_seconds: i32,
    /// How long one question may take, in seconds: 1 to 60. Default 2.
    #[serde(default = "two")]
    #[schemars(range(min = 1, max = 60))]
    pub timeout_seconds: i32,
}

/// The port and path of an [`ActivityProbe`] (AD-075). The host is the agent's own Service address.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
pub struct ActivityHttpGet {
    /// The port the agent serves the contract on: 1 to 65535.
    #[schemars(range(min = 1, max = 65535))]
    pub port: i32,
    /// The path: absolute, it starts with `/`.
    #[x_kube(validation = Rule::new("self.startsWith('/')").message("scaling.activityProbe.httpGet.path is an absolute path: it starts with `/`"))]
    pub path: String,
}

fn one() -> i32 {
    1
}

fn thirty() -> i32 {
    30
}

fn two() -> i32 {
    2
}

/// `scaling.wakeTimeout` when absent (AD-058, ANR-Q141): the one value the operator's idle loop and the activator share.
pub const DEFAULT_WAKE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// `15m`, `90s`, `2h`: the one shape the CRD's duration bounds admit (`^[1-9][0-9]*[smh]$`, here any positive whole number). The
/// operator's idle loop and the activator both read `scaling` through it, so they agree on what a value means; anything else is
/// `None`, and the caller says what an unreadable value does.
#[must_use]
pub fn parse_scaling_duration(text: &str) -> Option<std::time::Duration> {
    let unit = text.chars().last()?;
    let number: u64 = text[..text.len() - unit.len_utf8()].parse().ok()?;
    let seconds = match unit {
        's' => 1,
        'm' => 60,
        'h' => 3600,
        _ => return None,
    };
    (number > 0).then(|| std::time::Duration::from_secs(number.saturating_mul(seconds)))
}

impl Default for Scaling {
    fn default() -> Self {
        Self {
            topology: Topology::default(),
            workers: one(),
            front: None,
            idle_timeout: None,
            wake_ahead: None,
            wake_timeout: None,
            activity_probe: None,
        }
    }
}

/// The topology of a service's processes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Topology {
    /// One workload runs every role.
    #[default]
    Combined,
    /// A control plane (`<name>-front`) and the workers (`<name>`).
    Split,
}

/// The front (control plane) of a `split` topology.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Front {
    /// Replicas of `<name>-front`. A PodDisruptionBudget is made when there is more than one.
    #[serde(default = "one")]
    #[schemars(range(min = 1))]
    pub replicas: i32,
}

impl Default for Front {
    fn default() -> Self {
        Self { replicas: one() }
    }
}

/// Where the agent's durable run ledger lives.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Store {
    /// A PostgreSQL ledger.
    pub postgres: PostgresStore,
}

/// A PostgreSQL ledger: a Secret someone else owns, an operator-owned CloudNativePG cluster, or a database of its own on the
/// one shared PostgreSQL cluster the operator is configured with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("[has(self.secretRef), has(self.cnpg), has(self.shared), has(self.cnpgRef)].filter(x, x).size() == 1").message("exactly one of store.postgres.secretRef, store.postgres.cnpg, store.postgres.shared and store.postgres.cnpgRef"))]
pub struct PostgresStore {
    /// The Secret key that holds the connection string (`DATABASE_URL`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_ref: Option<SecretKeyRef>,

    /// An operator-owned CloudNativePG `Cluster` `<name>-db`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cnpg: Option<Cnpg>,

    /// A database and a role named `<name>` on the shared PostgreSQL cluster the operator is configured with. The operator
    /// makes both, and the Secret `<name>-db` (key `uri`) that holds the connection string. The deletion policy decides
    /// whether the database and role outlive the service (`Retain`) or are dropped (`Delete`). Set it to `{}`: the cluster is
    /// the operator's, not the service's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<SharedPostgres>,

    /// A CloudNativePG `Cluster` that someone else made in this namespace (AD-024, proposed). With only `cluster`, the operator makes
    /// a `Database` named for the service, its role and a Secret `<name>-db` (key `uri`) with a password it generates, and the pod
    /// reads that Secret. With `database` and `secretRef` it uses a `Database` someone else made, and only reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cnpg_ref: Option<CnpgRef>,
}

/// A CloudNativePG `Cluster` of the service's namespace that the operator does not own, and maybe a `Database` it does not own.
///
/// With `cluster` alone, the operator makes the database, its owner role and the Secret that holds the connection string, and the
/// password is one it generates: nobody types or sees it. The deletion policy decides whether the data outlives the service. With
/// `database`, the store is a `Database` someone else made, and `secretRef` is required: CloudNativePG makes no Secret for a role
/// of a `Database`, so the operator is told which one holds the connection string.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[x_kube(validation = Rule::new("has(self.database) == has(self.secretRef)").message("secretRef is required with database, and only then"))]
pub struct CnpgRef {
    /// The name of the `Cluster` (`postgresql.cnpg.io/v1`) of this namespace.
    pub cluster: String,

    /// The name of a `Database` (`postgresql.cnpg.io/v1`) of this namespace, made by someone else. It must name `cluster` in its
    /// `spec.cluster.name`. The store is ready when its `status.applied` is true. Unset: the operator makes the database.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database: Option<String>,

    /// The Secret key that holds the connection string of the database. Required with `database`; refused without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_ref: Option<SecretKeyRef>,
}

/// A database on the shared PostgreSQL cluster. It has no member: where the cluster is, and how the operator reaches it, is
/// the operator's own configuration, not a service's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SharedPostgres {}

/// An operator-owned CloudNativePG cluster.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Cnpg {
    /// Instances of the cluster.
    #[serde(default = "one")]
    #[schemars(range(min = 1))]
    pub instances: i32,

    /// Storage of each instance.
    pub storage: CnpgStorage,

    /// CPU and memory requests and limits of each instance. Unset: none (the pod is BestEffort).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resources: Option<ResourceRequirements>,

    /// A volume of its own for the write-ahead log. Unset: the log stays on the data volume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wal_storage: Option<CnpgStorage>,

    /// PostgreSQL parameters: only `shared_buffers`, `max_connections` and `work_mem`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub postgresql: Option<CnpgPostgresql>,
}

/// The PostgreSQL settings of a CloudNativePG cluster the operator makes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CnpgPostgresql {
    /// Parameter name to value. The names allowed are `shared_buffers`, `max_connections` and
    /// `work_mem` (the operator refuses any other); each value is at most 32 characters.
    #[schemars(length(max = 3), inner(length(min = 1, max = 32)))]
    pub parameters: std::collections::BTreeMap<String, String>,
}

/// The parameters a service's database may set.
pub const CNPG_PARAMETERS: [&str; 3] = ["shared_buffers", "max_connections", "work_mem"];

/// Storage of a CloudNativePG instance.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CnpgStorage {
    /// Size of the volume, e.g. `5Gi`.
    pub size: Quantity,

    /// Storage class. Unset: the cluster's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_class: Option<String>,
}

/// Who may reach the service, and who may use the agent.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
pub struct Access {
    /// Peers allowed to reach port 8080: the `from` of a NetworkPolicy ingress rule. There is no
    /// egress rule: the agent needs git hosts, the model gateway and registries.
    #[serde(default)]
    pub allow_from: Vec<NetworkPolicyPeer>,

    /// Who may use the agent in a client (AD-028): the values of the person's roles claim that
    /// admit them. By convention a value is the agent's use permission, `agent.use:<agent-name>`
    /// (10 characters and the name, so a name of at most 54 fits the 64 of a value; the dashboard
    /// makes names of at most 40); `*` admits everyone. Absent or empty: administrators only. The
    /// CRD checks only the shape; what the values mean is the consumer's rule. It reaches no pod: it
    /// goes to the registry item as `audience` (slice D3: each value once, in byte order), and
    /// nothing enforces it before slice D8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(max = 32), inner(length(min = 1, max = 64)))]
    #[x_kube(validation = Rule::new("!self.exists(a, a == '*') || self.size() == 1").message("access.audience: the value * is only allowed alone"))]
    #[x_kube(validation = Rule::new("self.all(a, a.matches('^[!-~]+$'))").message("access.audience: a value is visible ASCII characters, with no space or control character"))]
    pub audience: Option<Vec<String>>,
}

/// Who may use the agent, by a shared policy.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Authorization {
    /// The `AccessPolicy`, in the same namespace, whose audience the agent has.
    pub policy_ref: NameRef,
}

/// How the agent is listed in the agent registry.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Registry {
    /// Display title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,

    /// Free-form tags.
    #[serde(default)]
    pub tags: Vec<String>,
}

/// What happens to data when an AgentService is deleted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum DeletionPolicy {
    /// The compute is removed; the work volumes and an operator-owned database stay.
    #[default]
    Retain,
    /// The data goes too.
    Delete,
}
