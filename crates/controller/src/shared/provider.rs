//! `ToolProvider`: its judgement, its users, its probe and its pass.

use std::sync::Arc;
use std::time::Duration;

use aap_api::{AgentService, SharedStatus, ToolProvider};
use aap_domain::{ConfigIssue, validate_provider};
use aap_tool_probe::{ProbeOutcome, ProbeReason};
use kube::runtime::controller::Action;

use super::{Shared, SharedContext, policy, reconcile_shared};
use crate::error::Error;
use crate::watches::{users_of_provider, users_of_provider_through_universes};

impl Shared for ToolProvider {
    const CONTROLLER: &'static str = "toolprovider";
    fn judge(&self) -> Result<(), Vec<ConfigIssue>> {
        validate_provider(self)
    }
    fn users(&self, ctx: &SharedContext) -> Vec<Arc<AgentService>> {
        let mut users = users_of_provider(&ctx.services, &ctx.configs, self);
        // Through the universes that name it, when the controller keeps their cache.
        if let Some(universes) = &ctx.universes {
            users.extend(users_of_provider_through_universes(
                &ctx.services,
                &ctx.configs,
                universes,
                self,
            ));
        }
        users
    }
    fn current(&self) -> Option<&SharedStatus> {
        self.status.as_ref()
    }
    async fn probe(&self, ctx: &SharedContext, accepted: bool) -> Option<ProbeOutcome> {
        if !ctx.probe.enabled {
            return None;
        }
        if !accepted {
            return Some(ProbeOutcome::new(ProbeReason::Invalid));
        }
        // A header's value is a Secret the operator does not read (AD-024): the server is `Unknown`, not probed.
        if !self.spec.mcp.headers.is_empty() {
            return Some(ProbeOutcome::new(ProbeReason::NeedsHeader));
        }
        // A probe must not outlive the pass: the pass's own deadline would cut it, and the status would never say
        // `Timeout`. Leave five seconds of the pass for the status write, and at least one for the probe.
        let timeout = ctx
            .probe
            .timeout
            .min(ctx.pass_timeout.saturating_sub(Duration::from_secs(5)))
            .max(Duration::from_secs(1));
        Some(aap_tool_probe::probe(&self.spec.mcp.url, timeout).await)
    }
}

/// One pass over a `ToolProvider`.
///
/// # Errors
///
/// The status could not be written.
pub async fn reconcile_provider(
    provider: Arc<ToolProvider>,
    ctx: Arc<SharedContext>,
) -> Result<Action, Error> {
    reconcile_shared(provider, ctx).await
}

/// The error policy of [`reconcile_provider`].
pub fn provider_error_policy(
    provider: Arc<ToolProvider>,
    err: &Error,
    ctx: Arc<SharedContext>,
) -> Action {
    policy(&*provider, err, &ctx)
}
