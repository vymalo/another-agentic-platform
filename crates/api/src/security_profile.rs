//! `SecurityProfile`: the pod's security context set once and named by the agents that share it
//! (AD-023 gives the inline `security` its kind; AD-089 adds `images.requireDigest`).

use kube::{CustomResource, KubeSchema};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::config::FsGroupChangePolicy;
use crate::status::SharedStatus;

/// The pod's security context of the agents that name this profile. It holds the four numbers of the inline
/// `AgentConfig.spec.security`, and the invariants the operator fixes for every agent as fields that accept
/// only their safe value: a profile cannot loosen what the operator sets, and the API server refuses one that
/// tries. The fields exist so the guarantee is written where an author looks for it. The one setting with an
/// effect of its own is `images.requireDigest`.
// kube-derive's repeated `printcolumn(type_ = …)` trips this lint (a false positive).
#[allow(clippy::duplicated_attributes)]
#[derive(CustomResource, KubeSchema, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[kube(
    group = "agents.vymalo.com",
    version = "v1alpha1",
    kind = "SecurityProfile",
    plural = "securityprofiles",
    namespaced,
    status = "SharedStatus",
    derive = "PartialEq",
    doc = "The pod security context of an agent, set once and named by the AgentConfigs that share it. The operator's fixed hardening can be restated here, never loosened.",
    printcolumn(name = "Title", type_ = "string", json_path = ".spec.title"),
    printcolumn(
        name = "Age",
        type_ = "date",
        json_path = ".metadata.creationTimestamp"
    )
)]
#[serde(rename_all = "camelCase")]
pub struct SecurityProfileSpec {
    /// What the dashboard shows. 1 to 128 characters.
    #[schemars(length(min = 1, max = 128))]
    pub title: String,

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

    /// The pod runs as a non-root user. The operator always sets it; only `true` is accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[x_kube(validation = Rule::new("self == true").message("SecurityProfile runAsNonRoot can only be true: the operator always runs agents as a non-root user"))]
    pub run_as_non_root: Option<bool>,

    /// The container's capabilities. The operator always drops all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<ProfileCapabilities>,

    /// A privileged container. The operator never sets it; only `false` is accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[x_kube(validation = Rule::new("self == false").message("SecurityProfile privileged can only be false: an agent never runs privileged"))]
    pub privileged: Option<bool>,

    /// The host's network namespace. The operator never shares it; only `false` is accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[x_kube(validation = Rule::new("self == false").message("SecurityProfile hostNetwork can only be false: an agent never shares the host network"))]
    pub host_network: Option<bool>,

    /// The host's process namespace. The operator never shares it; only `false` is accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[x_kube(validation = Rule::new("self == false").message("SecurityProfile hostPID can only be false: an agent never shares the host process namespace"))]
    #[serde(rename = "hostPID")]
    pub host_pid: Option<bool>,

    /// What the pod may mount from the node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filesystem: Option<ProfileFilesystem>,

    /// What the pod may reach.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub networking: Option<ProfileNetworking>,

    /// What images the agents may run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<ProfileImages>,
}

/// The container's capabilities: the operator drops them all and adds none.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProfileCapabilities {
    /// Only `[ALL]`, or nothing, is accepted.
    #[serde(default)]
    #[schemars(length(max = 1))]
    #[x_kube(validation = Rule::new("self.all(c, c == 'ALL')").message("SecurityProfile capabilities.drop can only be [ALL]"))]
    pub drop: Vec<String>,

    /// No capability is ever added: the list must be empty.
    #[serde(default)]
    #[schemars(length(max = 8))]
    #[x_kube(validation = Rule::new("self.size() == 0").message("SecurityProfile capabilities.add must be empty: an agent never gains a capability"))]
    pub add: Vec<String>,
}

/// What the pod may mount from the node.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProfileFilesystem {
    /// A `hostPath` volume. Never allowed; only `false` is accepted.
    #[serde(default)]
    #[x_kube(validation = Rule::new("self == false").message("SecurityProfile filesystem.allowHostPath can only be false: an agent never mounts the node's files"))]
    pub allow_host_path: bool,
}

/// What the pod may reach.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, KubeSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProfileNetworking {
    /// `allow`: the agent's NetworkPolicy limits what reaches it and nothing it reaches. `deny` is refused until
    /// egress allow-lists exist: a profile must not say one thing and do another.
    #[serde(default)]
    #[x_kube(validation = Rule::new("self == 'allow'").message("SecurityProfile networking.defaultEgress deny is refused: egress allow-lists are not built yet"))]
    pub default_egress: DefaultEgress,
}

/// The default of what an agent may reach.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum DefaultEgress {
    /// Egress is not limited by the agent's NetworkPolicy.
    #[default]
    Allow,
    /// Refused today.
    Deny,
}

/// What images the agents may run.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProfileImages {
    /// Refuse an agent whose image reference has no `@sha256:` digest: the agent image, and the images of the
    /// sidecars the operator renders from the config. Off by default.
    #[serde(default)]
    pub require_digest: bool,
}
