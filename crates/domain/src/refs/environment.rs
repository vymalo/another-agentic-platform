//! `environmentRef`: a shared `AgentEnvironment` read into the inline `spec.environment` (AD-023, AD-029).

use aap_api::AgentConfig;

use super::Origins;
use crate::environment_ref::resolve_environment;
use crate::externals::Externals;
use crate::validate::ConfigIssue;

/// Copy the environment the config names into `out`, and say which object it came from. A reference that cannot be
/// read stays in `out`, with the issue that says why. The names of the objects of `externals` are those of the config's
/// namespace, which is where the object is looked for and no other.
pub(super) fn read(
    config: &AgentConfig,
    externals: &Externals,
    out: &mut AgentConfig,
    origins: &mut Origins,
    issues: &mut Vec<ConfigIssue>,
) {
    let Some(r) = &config.spec.environment_ref else {
        return;
    };
    let inline = (!config.spec.environment.is_default()).then_some(&config.spec.environment);
    match resolve_environment(
        inline,
        Some(r),
        config.metadata.namespace.as_deref(),
        &externals.environments,
        &externals.kinds_not_installed,
    ) {
        Ok(read) => {
            out.spec.environment = read.environment;
            out.spec.environment_ref = None;
            origins.environment = read.origin;
        }
        Err(found) => issues.extend(found),
    }
}
