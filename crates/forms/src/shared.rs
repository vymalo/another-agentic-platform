//! The forms of the shared objects (§60a, *Models* and *Tool servers*): a model endpoint and a tool
//! server, set once and named by the agents that use them (AD-029).

use std::collections::BTreeMap;
use std::fmt;

use aap_api::{
    BaseUrl, McpHeader, McpWhen, ModelEndpoint, ModelEndpointSpec, ProviderMcp, ToolProvider,
    ToolProviderSpec,
};
use aap_ports::{Kind, SharedDraft, Stored};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use serde::{Deserialize, Serialize};

use crate::represent::{Loaded, Unrepresentable, differences, dropped};
use crate::resources::json;
use crate::secret::SecretPick;
use crate::syntax::redacted_url;
use aap_ports::{MANAGED_BY_DASHBOARD, MANAGED_BY_LABEL};

fn meta(name: &str, namespace: &str) -> ObjectMeta {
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

// ----------------------------------------------------------------- models

/// Where a model endpoint is: an address, or the Secret key that holds it (a deployment keeps the address
/// out of git when it must).
///
/// `Debug` hides the user name, password, query and fragment of an address (a form that is logged must not
/// print the password a person typed in it; validation refuses such an address, but a form is logged before it is
/// validated).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BaseUrlForm {
    /// The address itself: `http` or `https`, a host, no user name, password, query or fragment.
    Value(String),
    /// A reference to an offered Secret key that holds it.
    Secret(SecretPick),
}

impl fmt::Debug for BaseUrlForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Value(address) => f
                .debug_tuple("Value")
                .field(&redacted_url(address))
                .finish(),
            Self::Secret(pick) => f.debug_tuple("Secret").field(pick).finish(),
        }
    }
}

/// The model endpoint form (§60a, *Models*): an OpenAI-compatible endpoint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelEndpointForm {
    /// The object's name, `^[a-z][a-z0-9-]{0,62}$`. Fixed after the create.
    pub name: String,
    /// What the dashboard shows, 1 to 128 characters.
    pub title: String,
    /// Where the endpoint is.
    pub base_url: BaseUrlForm,
    /// The API key: **a reference** to an offered Secret key, which needs `platform:secrets.pick`. Absent for
    /// an endpoint that only injector agents use (AD-084).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<SecretPick>,
    /// The aliases the forms offer, at most 32. Informative: nothing checks that the endpoint serves them.
    #[serde(default)]
    pub models: Vec<String>,
    /// The reasoning levels each alias accepts (`spec.reasoning.<alias>.efforts`, ADR 0063), at most 32
    /// aliases. An alias with no entry takes no reasoning setting.
    #[serde(default)]
    pub reasoning: BTreeMap<String, Vec<aap_api::ReasoningEffort>>,
    /// How a level of an alias is sent (`spec.reasoning.<alias>.wire`): with it the alias is a model profile the
    /// operator gives the agents that use it (`MODEL_ALIASES_FILE`). An alias that has a wire has levels. Absent on
    /// the wire when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub reasoning_wires: BTreeMap<String, aap_api::ReasoningWire>,
    /// The token budget of each level but `none` of an alias on the `thinking_budget` wire
    /// (`spec.reasoning.<alias>.budgets`), each at least 1. Absent on the wire when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub reasoning_budgets: BTreeMap<String, BTreeMap<aap_api::ReasoningEffort, i32>>,
}

impl ModelEndpointForm {
    /// The secret keys the form names, each with its form field.
    pub fn secret_picks(&self) -> Vec<(String, &SecretPick)> {
        let mut picks: Vec<(String, &SecretPick)> = self
            .api_key
            .iter()
            .map(|p| ("apiKey".to_owned(), p))
            .collect();
        if let BaseUrlForm::Secret(p) = &self.base_url {
            picks.push(("baseUrl.secret".to_owned(), p));
        }
        picks
    }

    fn spec(&self) -> ModelEndpointSpec {
        ModelEndpointSpec {
            title: self.title.clone(),
            base_url: match &self.base_url {
                BaseUrlForm::Value(v) => BaseUrl {
                    value: Some(v.clone()),
                    secret_ref: None,
                },
                BaseUrlForm::Secret(p) => BaseUrl {
                    value: None,
                    secret_ref: Some(p.to_ref()),
                },
            },
            api_key_secret_ref: self.api_key.as_ref().map(SecretPick::to_ref),
            models: self.models.clone(),
            reasoning: self
                .reasoning
                .iter()
                .map(|(alias, efforts)| {
                    (
                        alias.clone(),
                        aap_api::ModelReasoning {
                            efforts: efforts.clone(),
                            wire: self.reasoning_wires.get(alias).copied(),
                            budgets: self
                                .reasoning_budgets
                                .get(alias)
                                .map(|b| {
                                    b.iter()
                                        .map(|(l, n)| (*l, aap_api::ReasoningBudget(*n)))
                                        .collect()
                                })
                                .unwrap_or_default(),
                        },
                    )
                })
                .collect(),
        }
    }

    /// The object, in `namespace`, carrying the label of the dashboard.
    pub fn to_resource(&self, namespace: &str) -> ModelEndpoint {
        let mut object = ModelEndpoint::new(&self.name, self.spec());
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

    /// Read a stored `ModelEndpoint` as a form, or say why not (see [`load_agent`](crate::load_agent)).
    pub fn load(object: &Stored) -> Loaded<Self> {
        let owner = object.owner();
        let spec: ModelEndpointSpec = match serde_json::from_value(object.spec.clone()) {
            Ok(spec) => spec,
            Err(e) => {
                return Loaded::yaml_only(
                    owner,
                    vec![Unrepresentable {
                        object: Kind::ModelEndpoint,
                        path: "spec".to_owned(),
                        reason: format!("is not the shape of a ModelEndpoint ({:?})", e.classify()),
                    }],
                );
            }
        };
        let mut reasons = dropped(Kind::ModelEndpoint, &object.spec, &json(&spec));
        let form = Self {
            name: object.name.clone(),
            title: spec.title.clone(),
            base_url: match (&spec.base_url.value, &spec.base_url.secret_ref) {
                (Some(v), None) => BaseUrlForm::Value(v.clone()),
                (None, Some(r)) => BaseUrlForm::Secret(SecretPick::from_ref(r)),
                // Both or neither: the CRD refuses it; a form cannot say it.
                _ => BaseUrlForm::Value(String::new()),
            },
            api_key: spec.api_key_secret_ref.as_ref().map(SecretPick::from_ref),
            models: spec.models.clone(),
            reasoning: spec
                .reasoning
                .iter()
                .map(|(alias, r)| (alias.clone(), r.efforts.clone()))
                .collect(),
            reasoning_wires: spec
                .reasoning
                .iter()
                .filter_map(|(alias, r)| r.wire.map(|w| (alias.clone(), w)))
                .collect(),
            reasoning_budgets: spec
                .reasoning
                .iter()
                .filter(|(_, r)| !r.budgets.is_empty())
                .map(|(alias, r)| {
                    (
                        alias.clone(),
                        r.budgets.iter().map(|(l, b)| (*l, b.0)).collect(),
                    )
                })
                .collect(),
        };
        differences(
            Kind::ModelEndpoint,
            &json(&spec),
            &json(&form.spec()),
            &mut reasons,
        );
        if reasons.is_empty() {
            Loaded::form_of(owner, form)
        } else {
            Loaded::yaml_only(owner, reasons)
        }
    }
}

// ------------------------------------------------------------ tool servers

/// A header of a tool server: a plain-text prefix and a Secret key that holds the rest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HeaderForm {
    /// Plain text put in front of the secret: **an authentication scheme and one space**, `Bearer ` or `Basic `
    /// (validation refuses free text: a person pastes a token where they are asked for a prefix, and the prefix
    /// is written to the object, the export and the logs). Never `${…}`: the secret is added from the Secret. The
    /// inline form of an `AgentConfig` takes any text but `${`; the dashboard takes less.
    #[serde(default)]
    pub prefix: Option<String>,
    /// The Secret key that holds the value: **a reference** to an offered key.
    pub secret: SecretPick,
}

/// The tool server form (§60a, *Tool servers*): one remote MCP server.
///
/// `Debug` hides the user name, password, query and fragment of the `url`, as [`BaseUrlForm`]'s does.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolServerForm {
    /// The object's name, `^[a-z][a-z0-9-]{0,30}$`: the prefix of its tools, `<name>__<tool>`. Fixed after the
    /// create.
    pub name: String,
    /// What the dashboard shows, 1 to 128 characters.
    pub title: String,
    /// The server's URL: `http` or `https`, a host, no user name, password, query or fragment.
    pub url: String,
    /// Request headers, by header name (an HTTP token), at most 32.
    #[serde(default)]
    pub headers: BTreeMap<String, HeaderForm>,
    /// The tools the agent may call, at most 32. Empty: every tool of the server.
    #[serde(default)]
    pub tools: Vec<String>,
    /// The agent starts without it when it is unreachable. The screen offers it on.
    #[serde(default)]
    pub optional: bool,
    /// Load the server on demand (`mcp.when`, adam-rs ADR 0066): its tools are offered only to a run whose task
    /// mentions one of the keywords, and the model loads them otherwise. The server's name is its group's name,
    /// so it is then lower-case letters and digits with single `_`, at most 40 characters. Absent: loaded for every
    /// run, and absent on the wire when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<WhenForm>,
    /// Share the files its tools return (images, audio, blobs) with the person as files of the run, instead of
    /// describing them to the model (`mcp.files`).
    #[serde(default)]
    pub files: bool,
    /// The tools that wait for the person's yes before each call (`mcp.requireApproval`), at most 32: a tool's name, or
    /// its start and a `*`. An agent can add to it and not take from it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub require_approval: Vec<String>,
}

/// When a tool server's tools are loaded: the words of a task that load them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WhenForm {
    /// The words, any one of which in the task (ignoring case) loads the tools: 1 to 16, each 1 to 64 characters.
    pub keywords: Vec<String>,
}

impl fmt::Debug for ToolServerForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolServerForm")
            .field("name", &self.name)
            .field("title", &self.title)
            .field("url", &redacted_url(&self.url))
            .field("headers", &self.headers)
            .field("tools", &self.tools)
            .field("optional", &self.optional)
            .field("when", &self.when)
            .field("files", &self.files)
            .field("require_approval", &self.require_approval)
            .finish()
    }
}

impl ToolServerForm {
    /// The secret keys the form names, each with its form field.
    pub fn secret_picks(&self) -> Vec<(String, &SecretPick)> {
        self.headers
            .iter()
            .map(|(name, h)| (format!("headers[{name}].secret"), &h.secret))
            .collect()
    }

    fn spec(&self) -> ToolProviderSpec {
        ToolProviderSpec {
            title: self.title.clone(),
            provider_type: None,
            visibility: None,
            mcp: ProviderMcp {
                url: self.url.clone(),
                transport: None,
                headers: self
                    .headers
                    .iter()
                    .map(|(name, h)| {
                        (
                            name.clone(),
                            McpHeader {
                                prefix: h.prefix.clone(),
                                secret_ref: h.secret.to_ref(),
                            },
                        )
                    })
                    .collect(),
                tools: self.tools.clone(),
                optional: self.optional,
                when: self.when.as_ref().map(|w| McpWhen {
                    keywords: w.keywords.clone(),
                }),
                files: self.files,
                require_approval: self.require_approval.clone(),
            },
        }
    }

    /// The object, in `namespace`, carrying the label of the dashboard.
    pub fn to_resource(&self, namespace: &str) -> ToolProvider {
        let mut object = ToolProvider::new(&self.name, self.spec());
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

    /// Read a stored `ToolProvider` as a form, or say why not.
    pub fn load(object: &Stored) -> Loaded<Self> {
        let owner = object.owner();
        let spec: ToolProviderSpec = match serde_json::from_value(object.spec.clone()) {
            Ok(spec) => spec,
            Err(e) => {
                return Loaded::yaml_only(
                    owner,
                    vec![Unrepresentable {
                        object: Kind::ToolProvider,
                        path: "spec".to_owned(),
                        reason: format!("is not the shape of a ToolProvider ({:?})", e.classify()),
                    }],
                );
            }
        };
        let mut reasons = dropped(Kind::ToolProvider, &object.spec, &json(&spec));
        let form = Self {
            name: object.name.clone(),
            title: spec.title.clone(),
            url: spec.mcp.url.clone(),
            headers: spec
                .mcp
                .headers
                .iter()
                .map(|(name, h)| {
                    (
                        name.clone(),
                        HeaderForm {
                            prefix: h.prefix.clone(),
                            secret: SecretPick::from_ref(&h.secret_ref),
                        },
                    )
                })
                .collect(),
            tools: spec.mcp.tools.clone(),
            optional: spec.mcp.optional,
            when: spec.mcp.when.as_ref().map(|w| WhenForm {
                keywords: w.keywords.clone(),
            }),
            files: spec.mcp.files,
            require_approval: spec.mcp.require_approval.clone(),
        };
        differences(
            Kind::ToolProvider,
            &json(&spec),
            &json(&form.spec()),
            &mut reasons,
        );
        if reasons.is_empty() {
            Loaded::form_of(owner, form)
        } else {
            Loaded::yaml_only(owner, reasons)
        }
    }
}
