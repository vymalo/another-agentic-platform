//! `AgentRevision`: an immutable snapshot of one revision of one released service (AD-088).
//!
//! The operator writes it, once, when a service that has `spec.release` gets a new revision `<service>-r<n>`. A person never
//! writes one. The object records what the revision was: the config it came from, the digests of what it resolved to, and the
//! config itself with its references read. It holds no Secret value (AD-024): a field that needs one names a Secret key, as in
//! an `AgentConfig`. The phase of a revision stays in `AgentService.status.revisions`; this object repeats nothing that changes.

use k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::{
    CustomResourceDefinition, JSONSchemaProps, ValidationRule,
};
use kube::{CustomResource, CustomResourceExt, KubeSchema};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::common::NameRef;
use crate::config::{AgentConfigSpec, Binary, HarnessType};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::Condition;

/// What the operator recorded of one revision. Its identity and its digests are immutable: an update that changes `serviceRef`,
/// `number`, `source` or `resolved` is refused. `config` is free-form, so its size cannot be bounded and no rule can
/// compare it; the operator never patches the spec of a snapshot, and `resolved.digest` (immutable) is what the
/// `Reproducible` condition checks, so a `config` that was changed shows as `Reproducible=False`.
// kube-derive's repeated `printcolumn(type_ = …)` trips this lint (a false positive).
#[allow(clippy::duplicated_attributes)]
#[derive(CustomResource, KubeSchema, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[kube(
    group = "agents.vymalo.com",
    version = "v1alpha1",
    kind = "AgentRevision",
    plural = "agentrevisions",
    namespaced,
    status = "AgentRevisionStatus",
    derive = "PartialEq",
    doc = "An immutable snapshot of one revision of a released service, written by the operator when the revision is made. Named <service>-r<n>.",
    printcolumn(
        name = "Service",
        type_ = "string",
        json_path = ".spec.serviceRef.name"
    ),
    printcolumn(name = "Number", type_ = "integer", json_path = ".spec.number"),
    printcolumn(
        name = "Config",
        type_ = "string",
        json_path = ".spec.source.configRef.name"
    ),
    printcolumn(
        name = "Age",
        type_ = "date",
        json_path = ".metadata.creationTimestamp"
    )
)]
#[serde(rename_all = "camelCase")]
pub struct AgentRevisionSpec {
    /// The service this is a revision of.
    #[schemars(schema_with = "service_ref_schema")]
    #[x_kube(validation = Rule::new("self == oldSelf").message(IMMUTABLE_MESSAGE))]
    pub service_ref: NameRef,

    /// `n` of `<service>-r<n>`, from 1. The service's own count: a number is never given twice.
    #[schemars(range(min = 1))]
    #[x_kube(validation = Rule::new("self == oldSelf").message(IMMUTABLE_MESSAGE))]
    pub number: u32,

    /// Where the revision came from.
    #[x_kube(validation = Rule::new("self == oldSelf").message(IMMUTABLE_MESSAGE))]
    pub source: RevisionSource,

    /// What the revision resolved to when it was made.
    #[x_kube(validation = Rule::new("self == oldSelf").message(IMMUTABLE_MESSAGE))]
    pub resolved: RevisionResolved,

    /// The `AgentConfig` spec the revision ran, with every reference read: the model endpoint, the tool providers and the
    /// default image are in it as values. The operator checks it by reading it as an `AgentConfig` spec; the schema does not
    /// repeat that one, so this CRD does not copy its rules. It is not covered by the immutability rules, which an API
    /// server only accepts on a bounded value.
    #[schemars(schema_with = "free_form_config")]
    pub config: Value,
}

/// The config a revision was cut from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RevisionSource {
    /// The `AgentConfig` a release channel named when the revision was made. It may have changed or gone since.
    #[schemars(schema_with = "config_ref_schema")]
    pub config_ref: NameRef,

    /// That config's `metadata.generation` then, when the operator knew it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<i64>,
}

/// The digests and the identity of what a revision resolved to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RevisionResolved {
    /// `sha256:<hex>` of the resolved runtime: the `digest` of this revision in `AgentService.status.revisions`.
    #[schemars(length(min = 71, max = 71))]
    pub digest: String,

    /// The harness type of the config.
    pub harness: RevisionHarness,

    /// The agent image the revision ran. Absent for none (an image the harness names itself is here too).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(max = 512))]
    pub image: Option<String>,

    /// The tools each MCP server of the config may offer, by server name, as the `ToolProvider` it was read from allowed them
    /// (`mcp.tools`). A provider's allow-list has no field in an inline server, so it is kept beside the config. A server
    /// with no entry offers every tool.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    #[schemars(schema_with = "provider_tools_schema")]
    pub provider_tools: std::collections::BTreeMap<String, Vec<String>>,

    /// The text of the model's profile file (JSON), when the `ModelEndpoint` the model was read from gave the model a reasoning
    /// wire. Like the allow-lists, it is read from an object the config no longer names, so it is kept beside the config.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(max = 65536))]
    pub model_profiles: Option<String>,

    /// `sha256:<hex>` of the canonical JSON of the config's environment, after its reference was read.
    #[schemars(length(min = 71, max = 71))]
    pub environment_digest: String,

    /// The same, for the tools.
    #[schemars(length(min = 71, max = 71))]
    pub tools_digest: String,

    /// The same, for the security block.
    #[schemars(length(min = 71, max = 71))]
    pub security_digest: String,
}

/// The harness of a revision, in the two fields that tell revisions apart at a glance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RevisionHarness {
    /// `adam-rs` or `a2a`.
    #[serde(rename = "type")]
    pub kind: HarnessType,

    /// The adam binary, for `adam-rs`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binary: Option<Binary>,
}

/// The message of the immutability rules.
const IMMUTABLE_MESSAGE: &str = "an AgentRevision is immutable: its spec cannot change";

/// The longest name of a service: a DNS label.
pub const MAX_SERVICE_NAME: u64 = 63;
/// The longest name of an object (a DNS subdomain), for the config a revision was cut from.
pub const MAX_OBJECT_NAME: u64 = 253;
/// The most servers `providerTools` names, and the most tools it lists for one: the ToolUniverse include limits.
pub const MAX_PROVIDER_TOOLS: u64 = 32;
/// The longest tool name of `providerTools`.
pub const MAX_TOOL_NAME: u64 = 64;

/// A reference by name with its length bounded, so a rule that reads it has a cost.
fn bounded_ref(max: u64) -> schemars::Schema {
    schemars::json_schema!({
        "type": "object",
        "properties": { "name": { "type": "string", "minLength": 1, "maxLength": max } },
        "required": ["name"]
    })
}

fn service_ref_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    bounded_ref(MAX_SERVICE_NAME)
}

fn config_ref_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    bounded_ref(MAX_OBJECT_NAME)
}

fn provider_tools_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({
        "type": "object",
        "maxProperties": MAX_PROVIDER_TOOLS,
        "additionalProperties": {
            "type": "array",
            "maxItems": MAX_PROVIDER_TOOLS,
            "items": { "type": "string", "maxLength": MAX_TOOL_NAME }
        }
    })
}

/// An object whose members the schema does not describe: the typed `AgentConfig` spec is read from it by the operator.
fn free_form_config(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({
        "type": "object",
        "x-kubernetes-preserve-unknown-fields": true
    })
}

impl AgentRevisionSpec {
    /// The recorded config, read as an `AgentConfig` spec.
    ///
    /// # Errors
    ///
    /// The value is not an `AgentConfigSpec`: an object somebody else wrote.
    pub fn config_spec(&self) -> Result<AgentConfigSpec, serde_json::Error> {
        serde_json::from_value(self.config.clone())
    }
}

/// What the operator observed of an `AgentRevision`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentRevisionStatus {
    /// `Reproducible`: whether resolving `spec.config` now gives `spec.resolved.digest`. `False` is expected after the
    /// deployment's own settings changed (the run pod classes, for one); it is a fact, never a refusal.
    #[serde(default)]
    pub conditions: Vec<Condition>,
}

/// The rule that holds the name to the spec. It is at the root of the schema, the one place a rule may read
/// `metadata.name`, so the derive cannot write it.
///
/// It says `name == service + '-r' + string(number)` in two parts: an API server prices `string(number)` inside a
/// concatenation as an unbounded string and refuses the one-line form, but accepts the comparison of a suffix with it.
const NAME_RULE: &str = "self.metadata.name.startsWith(self.spec.serviceRef.name + '-r') && self.metadata.name.substring(self.spec.serviceRef.name.size() + 2) == string(self.spec.number)";

/// The message of [`NAME_RULE`].
pub const NAME_MESSAGE: &str = "an AgentRevision is named <serviceRef.name>-r<number>";

/// The CustomResourceDefinition of `AgentRevision`: the derived one with the rule on its name at the root.
#[must_use]
pub fn revision_crd() -> CustomResourceDefinition {
    let mut crd = AgentRevision::crd();
    if let Some(root) = crd
        .spec
        .versions
        .first_mut()
        .and_then(|v| v.schema.as_mut())
        .and_then(|s| s.open_api_v3_schema.as_mut())
    {
        // The name has a length in the schema, so the rule that reads it has a cost: a name is a DNS subdomain.
        root.properties
            .get_or_insert_with(Default::default)
            .insert("metadata".to_owned(), metadata_schema());
        root.x_kubernetes_validations
            .get_or_insert_with(Vec::new)
            .push(ValidationRule {
                rule: NAME_RULE.to_owned(),
                message: Some(NAME_MESSAGE.to_owned()),
                ..ValidationRule::default()
            });
    }
    crd
}

/// `metadata` with the one constraint a schema may put on it: the length of the name.
fn metadata_schema() -> JSONSchemaProps {
    JSONSchemaProps {
        type_: Some("object".to_owned()),
        properties: Some(
            [(
                "name".to_owned(),
                JSONSchemaProps {
                    type_: Some("string".to_owned()),
                    max_length: Some(MAX_OBJECT_NAME as i64),
                    ..JSONSchemaProps::default()
                },
            )]
            .into(),
        ),
        ..JSONSchemaProps::default()
    }
}
