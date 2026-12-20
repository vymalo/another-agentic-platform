//! `ToolUniverse`: its judgement, its users and its pass.

use std::sync::Arc;

use aap_api::{AgentService, SharedStatus, ToolUniverse};
use aap_domain::{ConfigIssue, validate_tool_universe};
use aap_tool_probe::ProbeOutcome;

use super::{Shared, SharedContext};
use crate::watches::users_of_tool_universe;

impl Shared for ToolUniverse {
    const CONTROLLER: &'static str = "tooluniverse";
    fn judge(&self) -> Result<(), Vec<ConfigIssue>> {
        validate_tool_universe(self)
    }
    fn users(&self, ctx: &SharedContext) -> Vec<Arc<AgentService>> {
        users_of_tool_universe(&ctx.services, &ctx.configs, ctx.universes.as_ref(), self)
    }
    fn current(&self) -> Option<&SharedStatus> {
        self.status.as_ref()
    }
    async fn probe(&self, _ctx: &SharedContext, _accepted: bool) -> Option<ProbeOutcome> {
        None
    }
}
