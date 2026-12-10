//! The `AgentConfig` as a whole: its images, and the extra environment.

use std::collections::BTreeSet;

use aap_api::{AgentConfig, HarnessType};

use super::Issues;
use super::adam::{check_a2a, check_adam};
use super::environment::{check_environment, check_resources};
use super::model::check_model;
use super::tools::check_tools;
use crate::contract::env;
use crate::plan;
use crate::refs::Origins;
use crate::syntax::is_env_name;

/// `profiles_owned`: the operator writes the model's profile file itself (the `ModelEndpoint` gives the model a wire), so
/// `MODEL_ALIASES_FILE` is its variable; with no such profile the name is the agent's, as it was before the operator wrote one.
pub(super) fn check_config(
    v: &mut Issues,
    cfg: &AgentConfig,
    origins: &Origins,
    profiles_owned: bool,
) {
    let me = "AgentConfig";
    let spec = &cfg.spec;

    // Shape: what the CEL rules say, which `resolve` relies on.
    match spec.harness.kind {
        HarnessType::AdamRs => {
            if spec.harness.adam.is_none() || spec.harness.a2a.is_some() {
                v.add(
                    format!("{me} spec.harness"),
                    "type adam-rs needs the adam block and no a2a block",
                );
            }
            if spec.model.is_none() {
                v.add(format!("{me} spec.model"), "an adam-rs agent needs a model");
            }
        }
        HarnessType::A2a => {
            if spec.harness.a2a.is_none() || spec.harness.adam.is_some() {
                v.add(
                    format!("{me} spec.harness"),
                    "type a2a needs the a2a block and no adam block",
                );
            }
            if spec.model.is_some() {
                v.add(
                    format!("{me} spec.model"),
                    "an a2a image gets no model from the platform: it brings its own, in its own variables",
                );
            }
        }
    }

    if let Some(a2a) = plan::a2a(cfg) {
        check_a2a(v, cfg, a2a);
        // The resources are the pod's, whatever the harness: an a2a image with a quantity the API server
        // refuses must fail here, naming the field, not in the cluster.
        check_resources(v, cfg);
        return;
    }
    let Some(adam) = plan::adam(cfg) else {
        return;
    };
    check_adam(v, cfg, adam);
    check_model(v, cfg, origins);
    check_tools(v, cfg, origins);
    check_environment(v, cfg);
    check_extra_env(v, cfg, profiles_owned);
}

/// `extraEnv` and `secretEnv`: names the operator does not set.
fn check_extra_env(v: &mut Issues, cfg: &AgentConfig, profiles_owned: bool) {
    let me = "AgentConfig";
    let header_names: BTreeSet<&str> = plan::header_vars(&cfg.spec.tools).keys().copied().collect();
    let names = cfg
        .spec
        .extra_env
        .keys()
        .map(|n| ("extraEnv", n.as_str()))
        .chain(
            cfg.spec
                .secret_env
                .iter()
                .map(|s| ("secretEnv", s.name.as_str())),
        );
    for (field, name) in names {
        if !is_env_name(name) {
            v.add(
                format!("{me} spec.{field}.{name}"),
                "not a variable name ([A-Za-z_][A-Za-z0-9_]*)",
            );
        } else if env::FILE_OWNED.contains(&name) {
            v.add(
                format!("{me} spec.{field}.{name}"),
                "the operator writes this setting into adam's configuration file, /etc/adam/adam.yaml (AD-083): use the field that becomes it (`model.wire` for MODEL_WIRE, `model.oauth` for MODEL_OAUTH_*); a variable would beat the file",
            );
        } else if env::NEVER.contains(&name) {
            v.add(
                format!("{me} spec.{field}.{name}"),
                "the operator never sets this variable and an agent may not: it is for development, and on a cluster it would let the server reach the cluster's own network",
            );
        } else if (env::OPERATOR_SET.contains(&name)
            && (profiles_owned || name != env::MODEL_ALIASES_FILE))
            || header_names.contains(name)
        {
            v.add(
                format!("{me} spec.{field}.{name}"),
                "the operator sets this variable itself: use the field that becomes it (extraEnv and secretEnv are for names the operator does not own)",
            );
        }
    }
    let mut seen = BTreeSet::new();
    for s in &cfg.spec.secret_env {
        if cfg.spec.extra_env.contains_key(&s.name) {
            v.add(
                format!("{me} spec.secretEnv.{}", s.name),
                "also in extraEnv: a variable has one source",
            );
        } else if !seen.insert(s.name.as_str()) {
            v.add(
                format!("{me} spec.secretEnv.{}", s.name),
                "named more than once",
            );
        }
    }
}
