//! `AgentRoute`: the hostnames one agent answers to (AD-090). The route names the agent; `AgentService` has no
//! `routes` field and only reports the routes that name it (`status.routes`, a later slice).

use k8s_openapi::apimachinery::pkg::apis::meta::v1::Condition;
use kube::{CustomResource, KubeSchema};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::common::NameRef;

/// The most hostnames one route lists.
pub const MAX_ROUTE_HOSTNAMES: usize = 8;

/// Hostnames for one agent. A `RouteProvider` of the operator's file (`routes.providers.<providerRef.name>`) makes them
/// reach the agent's Service. The agent keeps its own policy and digest: a route never rolls its pods.
// kube-derive's repeated `printcolumn(type_ = …)` trips this lint (a false positive).
#[allow(clippy::duplicated_attributes)]
#[derive(CustomResource, KubeSchema, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[kube(
    group = "agents.vymalo.com",
    version = "v1alpha1",
    kind = "AgentRoute",
    plural = "agentroutes",
    namespaced,
    status = "AgentRouteStatus",
    derive = "PartialEq",
    doc = "Hostnames for one agent of the namespace, made real by a route provider of the operator's file. Public routes are refused unless the provider allows them.",
    printcolumn(name = "Agent", type_ = "string", json_path = ".spec.agentRef.name"),
    printcolumn(
        name = "Provider",
        type_ = "string",
        json_path = ".spec.providerRef.name"
    ),
    printcolumn(
        name = "Public",
        type_ = "boolean",
        json_path = ".spec.visibility.public"
    ),
    printcolumn(
        name = "Age",
        type_ = "date",
        json_path = ".metadata.creationTimestamp"
    )
)]
#[serde(rename_all = "camelCase")]
pub struct AgentRouteSpec {
    /// The `AgentService` this route exposes, of the same namespace. The backend is its front Service.
    pub agent_ref: NameRef,

    /// The hostnames, 1 to 8: lowercase DNS names of two or more labels, no wildcard, each once. A hostname
    /// names one route of a namespace.
    #[schemars(length(min = 1, max = MAX_ROUTE_HOSTNAMES), inner(length(max = 253)))]
    #[x_kube(validation = Rule::new("self.all(h, size(h) <= 253 && h.matches('^([a-z0-9]([-a-z0-9]{0,61}[a-z0-9])?[.])+[a-z0-9]([-a-z0-9]{0,61}[a-z0-9])?$'))").message("hostnames: each is a lowercase DNS name of two or more labels, at most 253 characters"))]
    #[x_kube(validation = Rule::new("self.all(h, !h.contains('*'))").message("hostnames: a wildcard is not allowed"))]
    #[x_kube(validation = Rule::new("self.all(h, self.exists_one(x, x == h))").message("hostnames: each is listed once"))]
    pub hostnames: Vec<String>,

    /// A provider of the operator's file, by its key under `routes.providers`. It is not an object: an unknown
    /// name makes the route `Accepted=False`.
    pub provider_ref: NameRef,

    /// Who may reach the hostnames. Absent: the cluster's own network only.
    #[serde(default)]
    pub visibility: RouteVisibility,

    /// A TLS Secret of the namespace, by name. Never a value (AD-024).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls_secret_ref: Option<NameRef>,
}

/// Who may reach a route.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RouteVisibility {
    /// Reachable beyond the cluster's own network. Refused unless the provider allows public routes.
    #[serde(default)]
    pub public: bool,
}

/// What the operator observed of an `AgentRoute`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentRouteStatus {
    /// The `metadata.generation` the controller last judged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_generation: Option<i64>,

    /// `Accepted` (the route passed every check) and `Programmed` (the provider made the hostnames reach the agent).
    /// The reasons are in [`route_reason`].
    #[serde(default)]
    pub conditions: Vec<Condition>,
}

/// Condition types of an `AgentRoute`.
pub mod route_condition {
    /// The route passed every check: its agent exists and serves A2A with a bearer, its provider is known, no
    /// hostname is claimed twice, and a public route has the provider's leave.
    pub const ACCEPTED: &str = "Accepted";
    /// The provider made the hostnames reach the agent. False for the `none` provider.
    pub const PROGRAMMED: &str = "Programmed";
}

/// Reasons of an `Accepted=False` condition of an `AgentRoute`.
pub mod route_reason {
    /// `providerRef` names no provider of the operator's file.
    pub const UNKNOWN_PROVIDER: &str = "UnknownProvider";
    /// Another route of the namespace claims a hostname.
    pub const HOSTNAME_CLAIMED: &str = "HostnameClaimed";
    /// The agent does not exist in the namespace.
    pub const AGENT_NOT_FOUND: &str = "AgentNotFound";
    /// The agent serves no A2A, or has no bearer token: a route must not suggest it can be reached.
    pub const AGENT_NOT_SERVING: &str = "AgentNotServing";
    /// The route is public and its provider does not allow public routes.
    pub const PUBLIC_NOT_ALLOWED: &str = "PublicNotAllowed";
    /// The route is not a spec any provider accepts. The CRD's rules keep this from happening; it is a second check.
    pub const INVALID: &str = "Invalid";
}

/// Reasons of the other conditions of an `AgentRoute`: what is true and what is not.
pub mod route_state_reason {
    /// `Accepted=True`: the route passed every check.
    pub const ACCEPTED: &str = "Accepted";
    /// `Programmed=True`: the provider made the hostnames reach the agent.
    pub const PROGRAMMED: &str = "Programmed";
    /// `Programmed=False` for the `none` provider: the route is valid and nothing is exposed.
    pub const NOT_EXPOSED: &str = "NotExposed";
    /// `Programmed=False`: the route was not accepted, so nothing was made for this spec.
    pub const NOT_ACCEPTED: &str = "NotAccepted";
}
