//! `AgentEnvironment`: the image, resources, cache, volumes and audience tokens of an agent's pods,
//! set once and named by the agents that use them (AD-023, AD-029).
//!
//! The spec has the shape of the inline `AgentConfig.spec.environment` ([`Environment`]), field for
//! field, and [`AgentEnvironmentSpec::to_environment`] is the one way from one to the other. Sidecar
//! services and capability requirements are not part of it: nothing in the operator reads them.

use k8s_openapi::api::core::v1::ResourceRequirements;
use kube::{CustomResource, KubeSchema};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::config::{AudienceToken, Cache, Environment, Image, Volume, VolumeScope, VolumeSource};
use crate::status::SharedStatus;

/// The most volumes of an environment. The CEL rules below iterate the list, so it is bounded.
pub const MAX_ENVIRONMENT_VOLUMES: usize = 16;

/// The most audience tokens of an environment.
pub const MAX_ENVIRONMENT_TOKENS: usize = 8;

/// The pod environment of an agent, set once. An `AgentConfig` names it with `spec.environmentRef` and the operator reads
/// it as if the config had written it inline. It holds no secret (AD-024): a volume names a claim, a token an audience.
// kube-derive's repeated `printcolumn(type_ = …)` trips this lint (a false positive).
#[allow(clippy::duplicated_attributes)]
#[derive(CustomResource, KubeSchema, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[kube(
    group = "agents.vymalo.com",
    version = "v1alpha1",
    kind = "AgentEnvironment",
    plural = "agentenvironments",
    namespaced,
    status = "SharedStatus",
    derive = "PartialEq",
    doc = "The image, resources, cache, volumes and audience tokens of an agent's pods, set once and named by the AgentConfigs that use them (spec.environmentRef).",
    printcolumn(name = "Image", type_ = "string", json_path = ".spec.image.ref"),
    printcolumn(
        name = "Age",
        type_ = "date",
        json_path = ".metadata.creationTimestamp"
    )
)]
#[serde(rename_all = "camelCase")]
#[x_kube(validation = Rule::new("!has(self.volumes) || self.volumes.all(v, self.volumes.filter(w, w.name == v.name).size() == 1)").message("two volumes have the same name"))]
#[x_kube(validation = Rule::new("!has(self.audienceTokens) || self.audienceTokens.all(t, self.audienceTokens.filter(u, u.name == t.name).size() == 1)").message("two audience tokens have the same name"))]
#[x_kube(validation = Rule::new("!has(self.audienceTokens) || !has(self.volumes) || self.audienceTokens.all(t, !self.volumes.exists(v, v.name == t.name))").message("an audience token has the name of a volume"))]
#[x_kube(validation = Rule::new("!has(self.volumes) || self.volumes.all(v, v.mountPath.startsWith('/'))").message("a volume's mountPath is an absolute path: it starts with `/`"))]
#[x_kube(validation = Rule::new("!has(self.audienceTokens) || self.audienceTokens.all(t, t.mountPath.startsWith('/'))").message("an audience token's mountPath is an absolute path: it starts with `/`"))]
pub struct AgentEnvironmentSpec {
    /// The image. Absent: the operator's default agent image, as for an inline environment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<Image>,

    /// CPU and memory of the agent container.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resources: Option<ResourceRequirements>,

    /// The shared package cache: a claim you manage, mounted at `/cache`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<Cache>,

    /// Volumes, at most 16. None: the operator renders a Deployment.
    #[serde(default)]
    #[schemars(length(max = 16))]
    pub volumes: Vec<EnvironmentVolume>,

    /// The pod's `terminationGracePeriodSeconds`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0))]
    pub termination_grace_period_seconds: Option<i64>,

    /// Projected service-account tokens, at most 8 (AD-063). The pod runs as a ServiceAccount named like the AgentConfig that
    /// uses this environment, which you create.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(length(max = 8))]
    pub audience_tokens: Vec<EnvironmentAudienceToken>,
}

/// A volume of the environment: the wire shape of an inline [`Volume`], with its `name` bounded at 63 characters, the
/// length of a DNS label, which the domain rules and a pod's volume name already require. The bound lets the API server
/// estimate the cost of the rules that compare names.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentVolume {
    /// The volume's name; the claim template of a StatefulSet is named after it.
    #[schemars(length(min = 1, max = 63))]
    pub name: String,

    /// Who shares the volume. v0 uses `agent`; the reconciler refuses the others.
    pub scope: VolumeScope,

    /// Where it is mounted.
    #[schemars(length(min = 1))]
    pub mount_path: String,

    /// What backs it.
    pub source: VolumeSource,
}

impl From<EnvironmentVolume> for Volume {
    fn from(v: EnvironmentVolume) -> Self {
        Self {
            name: v.name,
            scope: v.scope,
            mount_path: v.mount_path,
            source: v.source,
        }
    }
}

impl From<Volume> for EnvironmentVolume {
    fn from(v: Volume) -> Self {
        Self {
            name: v.name,
            scope: v.scope,
            mount_path: v.mount_path,
            source: v.source,
        }
    }
}

/// A projected service-account token of the environment: the wire shape of an inline [`AudienceToken`], with its `name`
/// bounded at 63 characters, the length of a DNS label, as for a volume.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentAudienceToken {
    /// The volume's name: a DNS label, unique among the volumes and tokens of the environment.
    #[schemars(length(min = 1, max = 63))]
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

impl From<EnvironmentAudienceToken> for AudienceToken {
    fn from(t: EnvironmentAudienceToken) -> Self {
        Self {
            name: t.name,
            audience: t.audience,
            expiration_seconds: t.expiration_seconds,
            mount_path: t.mount_path,
        }
    }
}

impl From<AudienceToken> for EnvironmentAudienceToken {
    fn from(t: AudienceToken) -> Self {
        Self {
            name: t.name,
            audience: t.audience,
            expiration_seconds: t.expiration_seconds,
            mount_path: t.mount_path,
        }
    }
}

impl AgentEnvironmentSpec {
    /// The inline form this spec stands for: what `AgentConfig.spec.environment` would hold if the config had written the
    /// same fields. Validation and resolution run on that form, so a reference and the same values inline are one agent.
    #[must_use]
    pub fn to_environment(&self) -> Environment {
        Environment {
            image: self.image.clone(),
            resources: self.resources.clone(),
            cache: self.cache.clone(),
            volumes: self.volumes.iter().cloned().map(Volume::from).collect(),
            termination_grace_period_seconds: self.termination_grace_period_seconds,
            audience_tokens: self
                .audience_tokens
                .iter()
                .cloned()
                .map(AudienceToken::from)
                .collect(),
        }
    }
}

impl From<&Environment> for AgentEnvironmentSpec {
    fn from(e: &Environment) -> Self {
        Self {
            image: e.image.clone(),
            resources: e.resources.clone(),
            cache: e.cache.clone(),
            volumes: e
                .volumes
                .iter()
                .cloned()
                .map(EnvironmentVolume::from)
                .collect(),
            termination_grace_period_seconds: e.termination_grace_period_seconds,
            audience_tokens: e
                .audience_tokens
                .iter()
                .cloned()
                .map(EnvironmentAudienceToken::from)
                .collect(),
        }
    }
}
