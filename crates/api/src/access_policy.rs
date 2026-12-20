//! `AccessPolicy`: an audience set once and named by the agents that share it (AD-029 applied to
//! the audience of AD-028).

use kube::{CustomResource, KubeSchema};
use serde::{Deserialize, Serialize};

use crate::status::SharedStatus;

/// Who may use the agents that name this policy: a list of audience values, the same as an
/// `AgentService`'s `spec.access.audience` and with the same bounds. The registry publishes the list as
/// the audience of each agent that names the policy; the policy grants nothing by itself (Keycloak
/// says who holds an `agent.use:` role, AD-032) and holds no rule, only values. A policy that is
/// missing or lists no value gives its agents an empty audience: administrators only (fail closed).
// kube-derive's repeated `printcolumn(type_ = …)` trips this lint (a false positive).
#[allow(clippy::duplicated_attributes)]
#[derive(CustomResource, KubeSchema, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[kube(
    group = "agents.vymalo.com",
    version = "v1alpha1",
    kind = "AccessPolicy",
    plural = "accesspolicies",
    namespaced,
    status = "SharedStatus",
    derive = "PartialEq",
    doc = "Who may use an agent, set once and named by the AgentServices that share it. An audience list only: it grants nothing by itself.",
    printcolumn(name = "Title", type_ = "string", json_path = ".spec.title"),
    printcolumn(
        name = "Age",
        type_ = "date",
        json_path = ".metadata.creationTimestamp"
    )
)]
#[serde(rename_all = "camelCase")]
pub struct AccessPolicySpec {
    /// What the dashboard shows. 1 to 128 characters.
    #[schemars(length(min = 1, max = 128))]
    pub title: String,

    /// The audience: at most 32 values of 1 to 64 visible ASCII characters (no space, no control
    /// character), as `access.audience` of an `AgentService`. `*` admits everyone and is only
    /// allowed alone. Empty: administrators only. The CRD checks only the shape; what a value means
    /// is the consumer's rule (the orchestrator enforces it).
    #[serde(default)]
    #[schemars(length(max = 32), inner(length(min = 1, max = 64)))]
    #[x_kube(validation = Rule::new("!self.exists(a, a == '*') || self.size() == 1").message("AccessPolicy audience: the value * is only allowed alone"))]
    #[x_kube(validation = Rule::new("self.all(a, a.matches('^[!-~]+$'))").message("AccessPolicy audience: a value is visible ASCII characters, with no space or control character"))]
    pub audience: Vec<String>,
}
