//! `SecurityProfile`: its judgement, its users and its pass.

use std::sync::Arc;

use aap_api::{AgentService, SecurityProfile, SharedStatus};
use aap_domain::{ConfigIssue, validate_security_profile};
use aap_tool_probe::ProbeOutcome;

use super::{Shared, SharedContext};
use crate::watches::users_of_security_profile;

impl Shared for SecurityProfile {
    const CONTROLLER: &'static str = "securityprofile";
    fn judge(&self) -> Result<(), Vec<ConfigIssue>> {
        validate_security_profile(self)
    }
    fn users(&self, ctx: &SharedContext) -> Vec<Arc<AgentService>> {
        users_of_security_profile(&ctx.services, &ctx.configs, self)
    }
    fn current(&self) -> Option<&SharedStatus> {
        self.status.as_ref()
    }
    async fn probe(&self, _ctx: &SharedContext, _accepted: bool) -> Option<ProbeOutcome> {
        None
    }
}
