//! The forms of the four shared kinds an agent can name besides a model and a tool server (AD-023, AD-029, AD-089, AD-091): an
//! environment, a security profile, a tool universe and an access policy.
//!
//! Each form is the kind's spec as flat fields, plus the `name`. The nested types are the CRD's own (`Image`, `Cache`, the
//! profile's `capabilities`), so a form cannot say what the object cannot. **None of them holds a secret**: an environment
//! names a size, a claim or an audience; a universe's server names a provider, and the provider holds the headers. An
//! object that has a header on one of its servers is therefore YAML only, and a save from a form is refused for it.

use std::collections::BTreeMap;

use aap_api::{
    AccessPolicy, AccessPolicySpec, AgentEnvironment, AgentEnvironmentSpec, Cache,
    EnvironmentAudienceToken, EnvironmentVolume, FsGroupChangePolicy, GithubMcp, Image, McpWhen,
    NameRef, ProfileCapabilities, ProfileFilesystem, ProfileImages, ProfileNetworking,
    SecurityProfile, SecurityProfileSpec, ToolUniverse, ToolUniverseSpec, UniverseMcpServer,
    UniverseRef,
};
use aap_ports::{Kind, SharedDraft, Stored};
use k8s_openapi::api::core::v1::ResourceRequirements;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use serde::{Deserialize, Serialize};

use crate::represent::{Loaded, Unrepresentable, differences, dropped};
use crate::resources::json;
use crate::shared::WhenForm;
use aap_ports::{MANAGED_BY_DASHBOARD, MANAGED_BY_LABEL};

pub(crate) fn meta(name: &str, namespace: &str) -> ObjectMeta {
    ObjectMeta {
        name: Some(name.to_owned()),
        namespace: Some(namespace.to_owned()),
        labels: Some(BTreeMap::from([(
            MANAGED_BY_LABEL.to_owned(),
            MANAGED_BY_DASHBOARD.to_owned(),
        )])),
        ..ObjectMeta::default()
    }
}

/// The spec in `object` as `S`, or the one reason a form cannot hold it.
pub(crate) fn read<S: serde::de::DeserializeOwned>(
    kind: Kind,
    object: &Stored,
) -> Result<S, Vec<Unrepresentable>> {
    serde_json::from_value(object.spec.clone()).map_err(|e| {
        vec![Unrepresentable {
            object: kind,
            path: "spec".to_owned(),
            reason: format!("is not the shape of a {kind} ({:?})", e.classify()),
        }]
    })
}

/// The answer of a `load`: a form when the spec says nothing the form cannot, else the reasons.
pub(crate) fn loaded<S: Serialize, F>(
    kind: Kind,
    object: &Stored,
    spec: &S,
    form: F,
    spec_of: impl Fn(&F) -> Value,
) -> Loaded<F> {
    let owner = object.owner();
    let mut reasons = dropped(kind, &object.spec, &json(spec));
    differences(kind, &json(spec), &spec_of(&form), &mut reasons);
    if reasons.is_empty() {
        Loaded::form_of(owner, form)
    } else {
        Loaded::yaml_only(owner, reasons)
    }
}

use serde_json::Value;

// ------------------------------------------------------------ environments

/// The environment form: what the pods of the agents that name it are made of (`AgentEnvironment`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EnvironmentForm {
    /// The object's name, `^[a-z][a-z0-9-]{0,62}$`. Fixed after the create.
    pub name: String,
    /// The agent image. Absent: the operator's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<Image>,
    /// The resource requests and limits of the agent container.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resources: Option<ResourceRequirements>,
    /// A cache the operator mounts: the name of an existing claim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<Cache>,
    /// The volumes of the pods, at most 16, each name once.
    #[serde(default)]
    pub volumes: Vec<EnvironmentVolume>,
    /// The grace period of the pods, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub termination_grace_period_seconds: Option<i64>,
    /// The projected service-account tokens, at most 8, each name once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audience_tokens: Vec<EnvironmentAudienceToken>,
}

impl EnvironmentForm {
    fn spec(&self) -> AgentEnvironmentSpec {
        AgentEnvironmentSpec {
            image: self.image.clone(),
            resources: self.resources.clone(),
            cache: self.cache.clone(),
            volumes: self.volumes.clone(),
            termination_grace_period_seconds: self.termination_grace_period_seconds,
            audience_tokens: self.audience_tokens.clone(),
        }
    }

    /// The object, in `namespace`, carrying the label of the dashboard.
    pub fn to_resource(&self, namespace: &str) -> AgentEnvironment {
        let mut object = AgentEnvironment::new(&self.name, self.spec());
        object.metadata = meta(&self.name, namespace);
        object
    }

    /// What to give [`AgentObjects::put_shared`](aap_ports::AgentObjects::put_shared).
    pub fn draft(&self) -> SharedDraft {
        SharedDraft {
            name: self.name.clone(),
            spec: json(&self.spec()),
        }
    }

    /// Read a stored `AgentEnvironment` as a form, or say why not.
    pub fn load(object: &Stored) -> Loaded<Self> {
        let spec: AgentEnvironmentSpec = match read(Kind::AgentEnvironment, object) {
            Ok(spec) => spec,
            Err(reasons) => return Loaded::yaml_only(object.owner(), reasons),
        };
        let form = Self {
            name: object.name.clone(),
            image: spec.image.clone(),
            resources: spec.resources.clone(),
            cache: spec.cache.clone(),
            volumes: spec.volumes.clone(),
            termination_grace_period_seconds: spec.termination_grace_period_seconds,
            audience_tokens: spec.audience_tokens.clone(),
        };
        loaded(Kind::AgentEnvironment, object, &spec, form, |f| {
            json(&f.spec())
        })
    }
}

// -------------------------------------------------------- security profiles

/// The security profile form (`SecurityProfile`): the pod's numbers, and the fixed hardening restated at its safe value.
///
/// The safe values are the only ones the object takes: a form that says `privileged: true` is refused on that field.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SecurityProfileForm {
    /// The object's name, `^[a-z][a-z0-9-]{0,62}$`. Fixed after the create.
    pub name: String,
    /// What the dashboard shows, 1 to 128 characters.
    pub title: String,
    /// The user the agent runs as.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_as_user: Option<i64>,
    /// The group the agent runs as.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_as_group: Option<i64>,
    /// The group of the volumes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fs_group: Option<i64>,
    /// When the volumes are made to match `fsGroup`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fs_group_change_policy: Option<FsGroupChangePolicy>,
    /// Only `true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_as_non_root: Option<bool>,
    /// Only `drop: [ALL]` and no `add`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<ProfileCapabilities>,
    /// Only `false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub privileged: Option<bool>,
    /// Only `false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_network: Option<bool>,
    /// Only `false`.
    #[serde(default, rename = "hostPID", skip_serializing_if = "Option::is_none")]
    pub host_pid: Option<bool>,
    /// Only `allowHostPath: false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filesystem: Option<ProfileFilesystem>,
    /// Only `defaultEgress: allow`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub networking: Option<ProfileNetworking>,
    /// `requireDigest`: refuse an agent whose image has no digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<ProfileImages>,
}

impl SecurityProfileForm {
    fn spec(&self) -> SecurityProfileSpec {
        SecurityProfileSpec {
            title: self.title.clone(),
            run_as_user: self.run_as_user,
            run_as_group: self.run_as_group,
            fs_group: self.fs_group,
            fs_group_change_policy: self.fs_group_change_policy,
            run_as_non_root: self.run_as_non_root,
            capabilities: self.capabilities.clone(),
            privileged: self.privileged,
            host_network: self.host_network,
            host_pid: self.host_pid,
            filesystem: self.filesystem.clone(),
            networking: self.networking.clone(),
            images: self.images.clone(),
        }
    }

    /// The object, in `namespace`, carrying the label of the dashboard.
    pub fn to_resource(&self, namespace: &str) -> SecurityProfile {
        let mut object = SecurityProfile::new(&self.name, self.spec());
        object.metadata = meta(&self.name, namespace);
        object
    }

    /// What to give [`AgentObjects::put_shared`](aap_ports::AgentObjects::put_shared).
    pub fn draft(&self) -> SharedDraft {
        SharedDraft {
            name: self.name.clone(),
            spec: json(&self.spec()),
        }
    }

    /// Read a stored `SecurityProfile` as a form, or say why not.
    pub fn load(object: &Stored) -> Loaded<Self> {
        let spec: SecurityProfileSpec = match read(Kind::SecurityProfile, object) {
            Ok(spec) => spec,
            Err(reasons) => return Loaded::yaml_only(object.owner(), reasons),
        };
        let form = Self {
            name: object.name.clone(),
            title: spec.title.clone(),
            run_as_user: spec.run_as_user,
            run_as_group: spec.run_as_group,
            fs_group: spec.fs_group,
            fs_group_change_policy: spec.fs_group_change_policy,
            run_as_non_root: spec.run_as_non_root,
            capabilities: spec.capabilities.clone(),
            privileged: spec.privileged,
            host_network: spec.host_network,
            host_pid: spec.host_pid,
            filesystem: spec.filesystem.clone(),
            networking: spec.networking.clone(),
            images: spec.images.clone(),
        };
        loaded(Kind::SecurityProfile, object, &spec, form, |f| {
            json(&f.spec())
        })
    }
}

// ---------------------------------------------------------- tool universes

/// One server of a tool universe: a provider by name, or a URL, and what narrows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UniverseServerForm {
    /// The `ToolProvider` the server is. Exactly one of `provider` and `url`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// The server's own URL, with no header (a server that needs one is a provider). Exactly one of `provider` and `url`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The agent starts without it when it is unreachable.
    #[serde(default)]
    pub optional: bool,
    /// Load the server on demand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<WhenForm>,
    /// Share the files its tools return.
    #[serde(default)]
    pub files: bool,
    /// The tools that wait for the person's yes, at most 32: a name, or its start and a `*`. Added to the provider's own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub require_approval: Vec<String>,
    /// The tools of the provider to keep, at most 32. Needs `provider`. Empty: the provider's own list.
    #[serde(default)]
    pub include: Vec<String>,
}

/// The tool universe form (`ToolUniverse`): a set of tools, built from other sets.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolUniverseForm {
    /// The object's name, `^[a-z][a-z0-9-]{0,62}$`. Fixed after the create.
    pub name: String,
    /// The universes it builds on, at most 8, in the order they apply: a later one wins. Each is a universe that exists.
    #[serde(default)]
    pub extends: Vec<String>,
    /// The `github-mcp` sidecar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_mcp: Option<GithubMcp>,
    /// The servers by name, at most 32. A server of the same name in a universe it extends is replaced whole.
    #[serde(default)]
    pub mcp_servers: BTreeMap<String, UniverseServerForm>,
    /// Allow a server at a plain `http://` address. Read only from the universe an agent names, never inherited.
    #[serde(default)]
    pub allow_insecure_http: bool,
}

impl ToolUniverseForm {
    fn spec(&self) -> ToolUniverseSpec {
        ToolUniverseSpec {
            extends: self
                .extends
                .iter()
                .map(|name| UniverseRef { name: name.clone() })
                .collect(),
            github_mcp: self.github_mcp.clone(),
            mcp_servers: self
                .mcp_servers
                .iter()
                .map(|(name, s)| {
                    (
                        name.clone(),
                        UniverseMcpServer {
                            provider_ref: s.provider.as_ref().map(|p| NameRef { name: p.clone() }),
                            url: s.url.clone(),
                            headers: BTreeMap::new(),
                            optional: s.optional,
                            when: s.when.as_ref().map(|w| McpWhen {
                                keywords: w.keywords.clone(),
                            }),
                            files: s.files,
                            require_approval: s.require_approval.clone(),
                            include: s.include.clone(),
                        },
                    )
                })
                .collect(),
            allow_insecure_http: self.allow_insecure_http,
        }
    }

    /// The object, in `namespace`, carrying the label of the dashboard.
    pub fn to_resource(&self, namespace: &str) -> ToolUniverse {
        let mut object = ToolUniverse::new(&self.name, self.spec());
        object.metadata = meta(&self.name, namespace);
        object
    }

    /// What to give [`AgentObjects::put_shared`](aap_ports::AgentObjects::put_shared).
    pub fn draft(&self) -> SharedDraft {
        SharedDraft {
            name: self.name.clone(),
            spec: json(&self.spec()),
        }
    }

    /// Read a stored `ToolUniverse` as a form, or say why not. A server with a header is YAML only.
    pub fn load(object: &Stored) -> Loaded<Self> {
        let spec: ToolUniverseSpec = match read(Kind::ToolUniverse, object) {
            Ok(spec) => spec,
            Err(reasons) => return Loaded::yaml_only(object.owner(), reasons),
        };
        let form = Self {
            name: object.name.clone(),
            extends: spec.extends.iter().map(|e| e.name.clone()).collect(),
            github_mcp: spec.github_mcp.clone(),
            mcp_servers: spec
                .mcp_servers
                .iter()
                .map(|(name, s)| {
                    (
                        name.clone(),
                        UniverseServerForm {
                            provider: s.provider_ref.as_ref().map(|r| r.name.clone()),
                            url: s.url.clone(),
                            optional: s.optional,
                            when: s.when.as_ref().map(|w| WhenForm {
                                keywords: w.keywords.clone(),
                            }),
                            files: s.files,
                            require_approval: s.require_approval.clone(),
                            include: s.include.clone(),
                        },
                    )
                })
                .collect(),
            allow_insecure_http: spec.allow_insecure_http,
        };
        loaded(Kind::ToolUniverse, object, &spec, form, |f| json(&f.spec()))
    }
}

// ------------------------------------------------------------------ policies

/// The access policy form (`AccessPolicy`): who may use the agents that name it. It grants nothing by itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PolicyForm {
    /// The object's name, `^[a-z][a-z0-9-]{0,62}$`. Fixed after the create.
    pub name: String,
    /// What the dashboard shows, 1 to 128 characters.
    pub title: String,
    /// The values of a person's roles claim that admit them, by convention `agent.use:<name>`: at most 32, each 1 to 64 visible
    /// ASCII characters. `["*"]` admits everyone and is only allowed alone. Empty: administrators only.
    #[serde(default)]
    pub audience: Vec<String>,
}

impl PolicyForm {
    fn spec(&self) -> AccessPolicySpec {
        AccessPolicySpec {
            title: self.title.clone(),
            audience: self.audience.clone(),
        }
    }

    /// The object, in `namespace`, carrying the label of the dashboard.
    pub fn to_resource(&self, namespace: &str) -> AccessPolicy {
        let mut object = AccessPolicy::new(&self.name, self.spec());
        object.metadata = meta(&self.name, namespace);
        object
    }

    /// What to give [`AgentObjects::put_shared`](aap_ports::AgentObjects::put_shared).
    pub fn draft(&self) -> SharedDraft {
        SharedDraft {
            name: self.name.clone(),
            spec: json(&self.spec()),
        }
    }

    /// Read a stored `AccessPolicy` as a form, or say why not.
    pub fn load(object: &Stored) -> Loaded<Self> {
        let spec: AccessPolicySpec = match read(Kind::AccessPolicy, object) {
            Ok(spec) => spec,
            Err(reasons) => return Loaded::yaml_only(object.owner(), reasons),
        };
        let form = Self {
            name: object.name.clone(),
            title: spec.title.clone(),
            audience: spec.audience.clone(),
        };
        loaded(Kind::AccessPolicy, object, &spec, form, |f| json(&f.spec()))
    }
}
