//! The deployment's limits and the claims the operator owns.

use aap_api::{AgentConfig, AgentService, Topology};

use super::Issues;
use crate::externals::Externals;
use crate::plan;

/// Why a claim name is the operator's or an operator's dependency's, and so never a package cache, whatever the deployment
/// lists: the claim a StatefulSet makes for a pod of an agent (`<volume>-<service>-<n>`, so any name ending in `-<n>`), the
/// claims of a CloudNativePG cluster (`<service>-db-<n>`, `<service>-db-<n>-wal`), a shared claim (`<service>-<volume>`, which
/// for the volume `work` is `<service>-work`) and the work volume's usual name. `service` and `volumes` are this agent's.
pub(crate) fn operator_claim_reason(
    claim: &str,
    service: &str,
    volumes: &[&str],
) -> Option<&'static str> {
    let ordinal = |s: &str| {
        s.rsplit_once('-')
            .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    if volumes
        .iter()
        .any(|v| claim == format!("{service}-{v}") || claim.starts_with(&format!("{v}-{service}-")))
    {
        return Some("a claim of this agent's own volumes");
    }
    if claim == format!("{service}-db") || claim.starts_with(&format!("{service}-db-")) {
        return Some("a claim of this agent's own database");
    }
    if ordinal(claim) || claim.strip_suffix("-wal").is_some_and(ordinal) {
        return Some(
            "named like a claim a StatefulSet or a CloudNativePG cluster makes (`<name>-<n>`, `<name>-<n>-wal`): the data of an agent",
        );
    }
    if claim.starts_with("work-")
        || claim.ends_with("-work")
        || claim.contains("-db-")
        || claim.ends_with("-db")
    {
        return Some(
            "named like a work volume or a database volume of an agent (`work-<x>-<n>`, `<x>-work`, `<x>-db-<n>`)",
        );
    }
    None
}

/// The rules the deployment makes (K1, §59a): the package cache's claim is one the deployment lists, and the access tier is
/// at most its ceiling.
pub(super) fn check_deployment_limits(
    v: &mut Issues,
    service: &AgentService,
    cfg: &AgentConfig,
    externals: &Externals,
) {
    let me = "AgentConfig";
    if let Some(cache) = &cfg.spec.environment.cache {
        let at = format!("{me} spec.environment.cache.existingClaim");
        let claim = cache.existing_claim.as_str();
        let name = service.metadata.name.as_deref().unwrap_or_default();
        let volumes: Vec<&str> = cfg
            .spec
            .environment
            .volumes
            .iter()
            .map(|v| v.name.as_str())
            .collect();
        if let Some(why) = operator_claim_reason(claim, name, &volumes) {
            v.add(
                &at,
                format!("{claim:?} is {why}: a package cache is a claim of its own, which nothing else of the namespace uses"),
            );
        }
        if externals.cache_claims.is_empty() {
            v.add(
                &at,
                "this operator allows no package cache: its deployment lists the claims that may be one (the operator chart's `cacheAllowedClaims`, the file key `defaults.cacheAllowedClaims`); ask whoever runs the operator to list a claim made for it, or remove `environment.cache`",
            );
        } else if !externals.cache_claims.contains(claim) {
            v.add(
                &at,
                format!(
                    "{claim:?} is not a claim this operator allows as a package cache; it allows {}",
                    externals
                        .cache_claims
                        .iter()
                        .map(|c| format!("{c:?}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            );
        }
    }
    check_activity(v, service, cfg, externals);
    // The tier of a coder (`coder.maxAccessTier`) or of an agent folder (`maxAccessTier`): neither may be above the ceiling.
    let adam = plan::adam(cfg);
    for (asked, field) in [
        (
            adam.and_then(|a| a.coder.as_ref())
                .and_then(|c| c.max_access_tier),
            "spec.harness.adam.coder.maxAccessTier",
        ),
        (
            adam.and_then(|a| a.max_access_tier),
            "spec.harness.adam.maxAccessTier",
        ),
    ] {
        let Some(asked) = asked.filter(|a| *a > externals.max_access_tier) else {
            continue;
        };
        v.add(
            format!("{me} {field}"),
            format!(
                "{:?} is above the ceiling of this operator, {:?} (its `maxAccessTier`, the file key `defaults.maxAccessTier`): ask for that tier or a lower one",
                asked.as_str(),
                externals.max_access_tier.as_str()
            ),
        );
    }
}

/// What an agent that gets the activity listener (AD-058, ANR-1030a) must not collide with. The deployment's own port is
/// checked when it is built (`ActivityExternals::new`), so this judges only the agent: the GitHub sidecar's port (adam
/// exits 78 on a shared one, and the sidecar shares the pod's network), and the A2A token list.
fn check_activity(
    v: &mut Issues,
    service: &AgentService,
    cfg: &AgentConfig,
    externals: &Externals,
) {
    let Some(activity) = plan::activity(service, cfg, externals) else {
        return;
    };
    // With `split` the sidecar runs on the workers and the listener on the front: they never share a pod.
    if service.spec.scaling.topology != Topology::Split
        && let Some(g) = cfg.spec.tools.github_mcp.as_ref().filter(|g| g.sidecar)
        && i64::from(g.port) == i64::from(activity.port())
    {
        v.add(
            "AgentConfig spec.tools.githubMcp.port",
            format!(
                "{} is the port of this operator's activity listener, which an agent with scaling.idleTimeout binds in the same pod: choose another port",
                g.port
            ),
        );
    }
    // adam exits 78 when a token is in both lists. Only the same Secret key can be seen here: the operator reads no Secret.
    if let Some(r) = &service.spec.interfaces.a2a.bearer_tokens_secret_ref
        && r.name == activity.tokens_secret().name
        && r.key == activity.tokens_secret().key
    {
        v.add(
            "AgentService spec.interfaces.a2a.bearerTokensSecretRef",
            "this is the Secret key of the operator's activity tokens: adam refuses a token that is in both lists and exits 78. Use another key (different keys that hold the same value cannot be checked, because the operator reads no Secret)",
        );
    }
}

/// What a config that asks for run pods needs of the deployment: settings, and the size class among them.
pub(super) fn check_run_pods_offered(v: &mut Issues, cfg: &AgentConfig, externals: &Externals) {
    let Some(asked) = plan::run_pods(cfg) else {
        return;
    };
    let at = "AgentConfig spec.harness.adam.coder.runPods";
    let Some(settings) = &externals.run_pods else {
        v.add(
            at,
            "this operator has no run pods: its chart has runPods.enabled false (so no admission policy guards the pods the coder would make, and the operator makes no right to make them), or this is a build or a test without the settings; turn run pods on in the operator's chart (runPods.enabled, runPodClasses), or remove the field",
        );
        return;
    };
    if !settings.classes.contains_key(&asked.size_class) {
        v.add(
            format!("{at}.sizeClass"),
            format!(
                "{:?} is not a size class of this operator; it has {}",
                asked.size_class,
                settings
                    .classes
                    .keys()
                    .map(|c| format!("{c:?}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
    }
}
