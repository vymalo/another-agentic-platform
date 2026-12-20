//! `ModelEndpoint`: its judgement, its users and its pass.

use std::sync::Arc;

use aap_api::{AgentService, ModelEndpoint, SharedStatus};
use aap_domain::{ConfigIssue, validate_endpoint};
use aap_tool_probe::ProbeOutcome;
use kube::runtime::controller::Action;

use super::{Shared, SharedContext, policy, reconcile_shared};
use crate::error::Error;
use crate::watches::users_of_endpoint;

impl Shared for ModelEndpoint {
    const CONTROLLER: &'static str = "modelendpoint";
    fn judge(&self) -> Result<(), Vec<ConfigIssue>> {
        validate_endpoint(self)
    }
    fn users(&self, ctx: &SharedContext) -> Vec<Arc<AgentService>> {
        users_of_endpoint(&ctx.services, &ctx.configs, self)
    }
    fn current(&self) -> Option<&SharedStatus> {
        self.status.as_ref()
    }
    async fn probe(&self, _ctx: &SharedContext, _accepted: bool) -> Option<ProbeOutcome> {
        None
    }
}

/// One pass over a `ModelEndpoint`.
///
/// # Errors
///
/// The status could not be written.
pub async fn reconcile_endpoint(
    endpoint: Arc<ModelEndpoint>,
    ctx: Arc<SharedContext>,
) -> Result<Action, Error> {
    reconcile_shared(endpoint, ctx).await
}

/// The error policy of [`reconcile_endpoint`].
pub fn endpoint_error_policy(
    endpoint: Arc<ModelEndpoint>,
    err: &Error,
    ctx: Arc<SharedContext>,
) -> Action {
    policy(&*endpoint, err, &ctx)
}
