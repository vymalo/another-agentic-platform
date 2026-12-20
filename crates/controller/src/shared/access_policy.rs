//! `AccessPolicy`: its judgement, its users and its pass.

use std::sync::Arc;

use aap_api::{AccessPolicy, AgentService, SharedStatus};
use aap_domain::{ConfigIssue, validate_access_policy};
use aap_tool_probe::ProbeOutcome;
use kube::runtime::reflector::ObjectRef;

use super::{Shared, SharedContext};
use crate::watches::{policy_of_service, users_of_access_policy};

impl Shared for AccessPolicy {
    const CONTROLLER: &'static str = "accesspolicy";
    fn judge(&self) -> Result<(), Vec<ConfigIssue>> {
        validate_access_policy(self)
    }
    fn users(&self, ctx: &SharedContext) -> Vec<Arc<AgentService>> {
        users_of_access_policy(&ctx.services, self)
    }
    fn current(&self) -> Option<&SharedStatus> {
        self.status.as_ref()
    }
    /// A policy is named by the service itself, and not through its config.
    fn named_by_service(service: &AgentService) -> Vec<ObjectRef<Self>> {
        policy_of_service(service)
    }
    async fn probe(&self, _ctx: &SharedContext, _accepted: bool) -> Option<ProbeOutcome> {
        None
    }
}
