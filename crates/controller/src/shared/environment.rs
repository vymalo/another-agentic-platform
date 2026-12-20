//! `AgentEnvironment`: its judgement, its users and its pass.

use std::sync::Arc;

use aap_api::{AgentEnvironment, AgentService, SharedStatus};
use aap_domain::{ConfigIssue, validate_environment};
use aap_tool_probe::ProbeOutcome;

use super::{Shared, SharedContext};
use crate::watches::users_of_environment;

impl Shared for AgentEnvironment {
    const CONTROLLER: &'static str = "agentenvironment";
    fn judge(&self) -> Result<(), Vec<ConfigIssue>> {
        validate_environment(self)
    }
    fn users(&self, ctx: &SharedContext) -> Vec<Arc<AgentService>> {
        users_of_environment(&ctx.services, &ctx.configs, self)
    }
    fn current(&self) -> Option<&SharedStatus> {
        self.status.as_ref()
    }
    async fn probe(&self, _ctx: &SharedContext, _accepted: bool) -> Option<ProbeOutcome> {
        None
    }
}
