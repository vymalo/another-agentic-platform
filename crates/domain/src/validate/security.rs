//! A `SecurityProfile` that requires image digests (AD-089): every image the operator makes a container of must be
//! pinned. The profile's numbers are read by `refs`; this is the one rule that needs the rest of the config.

use std::collections::BTreeMap;

use aap_api::AgentConfig;

use super::Issues;
use crate::externals::Externals;
use crate::plan;
use crate::refs::Origins;
use crate::security_profile::{SecurityIssue, check_images};

/// The images of the pods the operator makes for `cfg`, each once, with the roles it has and the field to name:
/// the agent's (`spec.environment.image`, or the a2a image), the git sandbox and the GitHub MCP sidecars, which run the agent's
/// image, and the run pods' workspace image, which is the deployment's.
fn images(cfg: &AgentConfig, externals: &Externals) -> Vec<(String, String, String)> {
    let mut found: Vec<(String, String, String)> = Vec::new();
    let mut add = |role: &str, image: &str, field: &str| {
        if let Some(one) = found.iter_mut().find(|(_, i, _)| i == image) {
            one.0 = format!("{} and {role}", one.0);
        } else {
            found.push((role.to_owned(), image.to_owned(), field.to_owned()));
        }
    };
    let agent = match plan::a2a(cfg) {
        Some(a2a) => Some((
            a2a.image.reference.as_str(),
            "AgentConfig spec.harness.a2a.image.ref",
        )),
        None => cfg.spec.environment.image.as_ref().map(|i| {
            (
                i.reference.as_str(),
                "AgentConfig spec.environment.image.ref",
            )
        }),
    };
    if let Some((image, field)) = agent {
        add("agent", image, field);
        if plan::run_pods(cfg).is_some() {
            add("git sandbox sidecar", image, field);
        }
        if cfg
            .spec
            .tools
            .github_mcp
            .as_ref()
            .is_some_and(|g| g.sidecar)
        {
            add("GitHub MCP sidecar", image, field);
        }
    }
    if let (Some(_), Some(settings)) = (plan::run_pods(cfg), &externals.run_pods) {
        add(
            "run pod",
            &settings.image.reference(),
            "operator runPods.image",
        );
    }
    found
}

/// With a profile that requires digests, one issue for each image of `images` that has none.
pub(super) fn check_security_images(
    v: &mut Issues,
    cfg: &AgentConfig,
    origins: &Origins,
    externals: &Externals,
) {
    let Some(resolved) = origins.security.as_ref().filter(|s| s.require_digest) else {
        return;
    };
    let images = images(cfg, externals);
    let by_image: BTreeMap<&str, &str> = images
        .iter()
        .map(|(_, image, field)| (image.as_str(), field.as_str()))
        .collect();
    let asked: Vec<(&str, &str)> = images
        .iter()
        .map(|(role, image, _)| (role.as_str(), image.as_str()))
        .collect();
    for issue in check_images(resolved, &asked) {
        if let SecurityIssue::ImageWithoutDigest { image, .. } = &issue {
            let field = by_image
                .get(image.as_str())
                .copied()
                .unwrap_or("AgentConfig spec.securityRef");
            v.add(field, issue.to_string());
        }
    }
}
