//! Which services a changed `ModelEndpoint`, `ToolProvider`, `ToolUniverse`, `SecurityProfile`, `AccessPolicy` or `AgentEnvironment` concerns (§60a, AD-029).
//!
//! A service names its config and a config names its referents, so the way from a referent to the
//! services is two hops through the caches the controllers already keep: the configs of the
//! namespace that reference it, then the services of the namespace that run those configs. Nothing is
//! asked of the API server. A deleted referent maps the same way, which is what makes a service whose
//! `ModelEndpoint` was deleted `ConfigInvalid` at once and not at its next timer.

use std::collections::BTreeSet;
use std::sync::Arc;

use aap_api::{
    AccessPolicy, AgentConfig, AgentEnvironment, AgentService, ModelEndpoint, SecurityProfile,
    ToolProvider, ToolUniverse,
};
use aap_domain::{References, references};
use kube::ResourceExt;
use kube::runtime::reflector::{ObjectRef, Store};

/// The services of `namespace` that run a config whose references satisfy `uses`.
fn services_using(
    services: &Store<AgentService>,
    configs: &Store<AgentConfig>,
    namespace: Option<&str>,
    uses: impl Fn(&References) -> bool,
) -> Vec<ObjectRef<AgentService>> {
    users(services, configs, namespace, uses)
        .iter()
        .map(|s| ObjectRef::from_obj(&**s))
        .collect()
}

/// The services themselves, for the status of a shared object (K2): the same two hops.
fn users(
    services: &Store<AgentService>,
    configs: &Store<AgentConfig>,
    namespace: Option<&str>,
    uses: impl Fn(&References) -> bool,
) -> Vec<Arc<AgentService>> {
    let Some(namespace) = namespace else {
        return Vec::new();
    };
    let names: BTreeSet<String> = configs
        .state()
        .iter()
        .filter(|c| c.namespace().as_deref() == Some(namespace) && uses(&references(c)))
        .map(|c| c.name_any())
        .collect();
    if names.is_empty() {
        return Vec::new();
    }
    services
        .state()
        .iter()
        .filter(|s| {
            s.namespace().as_deref() == Some(namespace) && names.contains(&s.spec.config_ref.name)
        })
        .cloned()
        .collect()
}

/// The services to reconcile when `endpoint` changes or is deleted: those whose config has it as
/// `spec.model.endpointRef`.
pub fn services_of_endpoint(
    services: &Store<AgentService>,
    configs: &Store<AgentConfig>,
    endpoint: &ModelEndpoint,
) -> Vec<ObjectRef<AgentService>> {
    let name = endpoint.name_any();
    services_using(services, configs, endpoint.namespace().as_deref(), |r| {
        r.model_endpoint.as_deref() == Some(name.as_str())
    })
}

/// The services to reconcile when `provider` changes or is deleted: those whose config has it as the
/// `providerRef` of any server.
pub fn services_of_provider(
    services: &Store<AgentService>,
    configs: &Store<AgentConfig>,
    provider: &ToolProvider,
) -> Vec<ObjectRef<AgentService>> {
    let name = provider.name_any();
    services_using(services, configs, provider.namespace().as_deref(), |r| {
        r.tool_providers.contains(&name)
    })
}

/// The services to reconcile when `environment` changes or is deleted: those whose config has it as `spec.environmentRef`.
pub fn services_of_environment(
    services: &Store<AgentService>,
    configs: &Store<AgentConfig>,
    environment: &AgentEnvironment,
) -> Vec<ObjectRef<AgentService>> {
    let name = environment.name_any();
    services_using(services, configs, environment.namespace().as_deref(), |r| {
        r.environment.as_deref() == Some(name.as_str())
    })
}

/// The services that run a config naming `environment` (the users of an `AgentEnvironment`).
pub(crate) fn users_of_environment(
    services: &Store<AgentService>,
    configs: &Store<AgentConfig>,
    environment: &AgentEnvironment,
) -> Vec<Arc<AgentService>> {
    let name = environment.name_any();
    users(services, configs, environment.namespace().as_deref(), |r| {
        r.environment.as_deref() == Some(name.as_str())
    })
}

/// The environment of a namespace that `config` names.
pub(crate) fn environment_of_config(config: &AgentConfig) -> Vec<ObjectRef<AgentEnvironment>> {
    let (Some(ns), Some(name)) = (config.namespace(), references(config).environment) else {
        return Vec::new();
    };
    vec![ObjectRef::new(&name).within(&ns)]
}

/// `root` and every universe of `namespace` that `root` extends, however far, as the cache has them.
fn universes_below(
    universes: &Store<ToolUniverse>,
    namespace: &str,
    root: &str,
) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut todo = vec![root.to_owned()];
    while let Some(name) = todo.pop() {
        if !seen.insert(name.clone()) {
            continue;
        }
        if let Some(universe) =
            universes.get(&ObjectRef::<ToolUniverse>::new(&name).within(namespace))
        {
            todo.extend(universe.spec.extends.iter().map(|e| e.name.clone()));
        }
    }
    seen
}

/// `name` and every universe of `namespace` that extends it, however far: the universes whose edit is also an edit of `name`'s
/// users' tools, read the other way round.
pub(crate) fn universes_above(
    universes: &Store<ToolUniverse>,
    namespace: &str,
    name: &str,
) -> BTreeSet<String> {
    universes_above_all(universes, namespace, BTreeSet::from([name.to_owned()]))
}

/// Every name of `seeds`, and every universe of `namespace` that extends one of them, however far.
fn universes_above_all(
    universes: &Store<ToolUniverse>,
    namespace: &str,
    seeds: BTreeSet<String>,
) -> BTreeSet<String> {
    let all: Vec<Arc<ToolUniverse>> = universes
        .state()
        .into_iter()
        .filter(|u| u.namespace().as_deref() == Some(namespace))
        .collect();
    let mut set = seeds;
    loop {
        let before = set.len();
        for u in &all {
            if u.spec.extends.iter().any(|e| set.contains(&e.name)) {
                set.insert(u.name_any());
            }
        }
        if set.len() == before {
            return set;
        }
    }
}

/// The services to reconcile when `universe` changes or is deleted: those whose config names it, or a universe that extends it
/// (a third hop: universe, universe, config, service).
pub fn services_of_tool_universe(
    services: &Store<AgentService>,
    configs: &Store<AgentConfig>,
    universes: &Store<ToolUniverse>,
    universe: &ToolUniverse,
) -> Vec<ObjectRef<AgentService>> {
    let Some(ns) = universe.namespace() else {
        return Vec::new();
    };
    let reaching = universes_above(universes, &ns, &universe.name_any());
    services_using(services, configs, Some(&ns), |r| {
        r.tool_universe
            .as_ref()
            .is_some_and(|n| reaching.contains(n))
    })
}

/// The services that run a config whose universe is, or extends, `universe` (the users of a `ToolUniverse`). Without the cache
/// of the universes only the ones that name it directly are found.
pub(crate) fn users_of_tool_universe(
    services: &Store<AgentService>,
    configs: &Store<AgentConfig>,
    universes: Option<&Store<ToolUniverse>>,
    universe: &ToolUniverse,
) -> Vec<Arc<AgentService>> {
    let Some(ns) = universe.namespace() else {
        return Vec::new();
    };
    let name = universe.name_any();
    let reaching = universes.map_or_else(
        || BTreeSet::from([name.clone()]),
        |u| universes_above(u, &ns, &name),
    );
    users(services, configs, Some(&ns), |r| {
        r.tool_universe
            .as_ref()
            .is_some_and(|n| reaching.contains(n))
    })
}

/// The universes of `namespace` whose servers name `provider`, and every universe that extends one of them.
pub(crate) fn universes_using_provider(
    universes: &Store<ToolUniverse>,
    namespace: &str,
    provider: &str,
) -> BTreeSet<String> {
    let direct = universes
        .state()
        .iter()
        .filter(|u| u.namespace().as_deref() == Some(namespace))
        .filter(|u| {
            u.spec
                .mcp_servers
                .values()
                .any(|s| s.provider_ref.as_ref().is_some_and(|r| r.name == provider))
        })
        .map(|u| u.name_any())
        .collect();
    universes_above_all(universes, namespace, direct)
}

/// The services to reconcile when `provider` changes or is deleted and a universe names it: those whose config names that
/// universe, or one that extends it. The providers of the config itself are [`services_of_provider`]'s.
pub(crate) fn services_of_provider_through_universes(
    services: &Store<AgentService>,
    configs: &Store<AgentConfig>,
    universes: &Store<ToolUniverse>,
    provider: &ToolProvider,
) -> Vec<ObjectRef<AgentService>> {
    let Some(ns) = provider.namespace() else {
        return Vec::new();
    };
    let reaching = universes_using_provider(universes, &ns, &provider.name_any());
    services_using(services, configs, Some(&ns), |r| {
        r.tool_universe
            .as_ref()
            .is_some_and(|n| reaching.contains(n))
    })
}

/// The services that run a config whose universes name `provider` (its users beyond the ones that name it themselves).
pub(crate) fn users_of_provider_through_universes(
    services: &Store<AgentService>,
    configs: &Store<AgentConfig>,
    universes: &Store<ToolUniverse>,
    provider: &ToolProvider,
) -> Vec<Arc<AgentService>> {
    let Some(ns) = provider.namespace() else {
        return Vec::new();
    };
    let reaching = universes_using_provider(universes, &ns, &provider.name_any());
    users(services, configs, Some(&ns), |r| {
        r.tool_universe
            .as_ref()
            .is_some_and(|n| reaching.contains(n))
    })
}

/// The tool providers of a namespace that `config` names: its own, and those the servers of its universes name. A closure over
/// the cache of the universes, because the chain is read from it.
pub(crate) fn providers_of_config_through_universes(
    universes: Store<ToolUniverse>,
) -> impl Fn(&AgentConfig) -> Vec<ObjectRef<ToolProvider>> + Clone + Send + Sync + 'static {
    move |config| {
        let mut out = providers_of_config(config);
        if let (Some(ns), Some(root)) = (config.namespace(), references(config).tool_universe) {
            for name in universes_below(&universes, &ns, &root) {
                let Some(universe) =
                    universes.get(&ObjectRef::<ToolUniverse>::new(&name).within(&ns))
                else {
                    continue;
                };
                for server in universe.spec.mcp_servers.values() {
                    if let Some(r) = &server.provider_ref {
                        out.push(ObjectRef::new(&r.name).within(&ns));
                    }
                }
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out.dedup();
        out
    }
}

/// The universes of a namespace that `config` names: the one it names and every one that one extends. What a changed or
/// deleted config or service triggers. A closure over the cache of the universes, because the chain is read from it.
pub(crate) fn tool_universes_of_config(
    universes: Store<ToolUniverse>,
) -> impl Fn(&AgentConfig) -> Vec<ObjectRef<ToolUniverse>> + Clone + Send + Sync + 'static {
    move |config| {
        let (Some(ns), Some(root)) = (config.namespace(), references(config).tool_universe) else {
            return Vec::new();
        };
        universes_below(&universes, &ns, &root)
            .into_iter()
            .map(|name| ObjectRef::new(&name).within(&ns))
            .collect()
    }
}

/// The services to reconcile when `profile` changes or is deleted: those whose config has it as `spec.securityRef`.
pub fn services_of_security_profile(
    services: &Store<AgentService>,
    configs: &Store<AgentConfig>,
    profile: &SecurityProfile,
) -> Vec<ObjectRef<AgentService>> {
    let name = profile.name_any();
    services_using(services, configs, profile.namespace().as_deref(), |r| {
        r.security_profile.as_deref() == Some(name.as_str())
    })
}

/// The services that run a config naming `profile` (the users of a `SecurityProfile`).
pub(crate) fn users_of_security_profile(
    services: &Store<AgentService>,
    configs: &Store<AgentConfig>,
    profile: &SecurityProfile,
) -> Vec<Arc<AgentService>> {
    let name = profile.name_any();
    users(services, configs, profile.namespace().as_deref(), |r| {
        r.security_profile.as_deref() == Some(name.as_str())
    })
}

/// The security profile of a namespace that `config` names.
pub(crate) fn security_profile_of_config(config: &AgentConfig) -> Vec<ObjectRef<SecurityProfile>> {
    let (Some(ns), Some(name)) = (config.namespace(), references(config).security_profile) else {
        return Vec::new();
    };
    vec![ObjectRef::new(&name).within(&ns)]
}

/// The services that run a config naming `endpoint`, as the caches have them (K2: the users of a `ModelEndpoint`).
pub(crate) fn users_of_endpoint(
    services: &Store<AgentService>,
    configs: &Store<AgentConfig>,
    endpoint: &ModelEndpoint,
) -> Vec<Arc<AgentService>> {
    let name = endpoint.name_any();
    users(services, configs, endpoint.namespace().as_deref(), |r| {
        r.model_endpoint.as_deref() == Some(name.as_str())
    })
}

/// The services that run a config naming `provider` (K2: the users of a `ToolProvider`).
pub(crate) fn users_of_provider(
    services: &Store<AgentService>,
    configs: &Store<AgentConfig>,
    provider: &ToolProvider,
) -> Vec<Arc<AgentService>> {
    let name = provider.name_any();
    users(services, configs, provider.namespace().as_deref(), |r| {
        r.tool_providers.contains(&name)
    })
}

/// The shared objects of a namespace that `config` names: the endpoint, then the providers. What a changed or
/// deleted config or service triggers (K2).
pub(crate) fn endpoint_of_config(config: &AgentConfig) -> Vec<ObjectRef<ModelEndpoint>> {
    let (Some(ns), Some(name)) = (config.namespace(), references(config).model_endpoint) else {
        return Vec::new();
    };
    vec![ObjectRef::new(&name).within(&ns)]
}

/// The tool providers of a namespace that `config` names.
pub(crate) fn providers_of_config(config: &AgentConfig) -> Vec<ObjectRef<ToolProvider>> {
    let Some(ns) = config.namespace() else {
        return Vec::new();
    };
    references(config)
        .tool_providers
        .iter()
        .map(|name| ObjectRef::new(name).within(&ns))
        .collect()
}

/// The services of the policy's namespace whose `authorization.policyRef` names it. One hop: a policy is named by the
/// service itself, not through its config.
fn named_by(policy: &AccessPolicy, service: &AgentService) -> bool {
    service.namespace() == policy.namespace()
        && service
            .spec
            .authorization
            .as_ref()
            .is_some_and(|a| a.policy_ref.name == policy.name_any())
}

/// The services to reconcile when `policy` changes or is deleted: those that name it.
pub fn services_of_access_policy(
    services: &Store<AgentService>,
    policy: &AccessPolicy,
) -> Vec<ObjectRef<AgentService>> {
    services
        .state()
        .iter()
        .filter(|s| named_by(policy, s))
        .map(|s| ObjectRef::from_obj(&**s))
        .collect()
}

/// The services that name `policy` (its users).
pub(crate) fn users_of_access_policy(
    services: &Store<AgentService>,
    policy: &AccessPolicy,
) -> Vec<Arc<AgentService>> {
    services
        .state()
        .iter()
        .filter(|s| named_by(policy, s))
        .cloned()
        .collect()
}

/// The policy `service` names, in its own namespace.
pub(crate) fn policy_of_service(service: &AgentService) -> Vec<ObjectRef<AccessPolicy>> {
    let (Some(ns), Some(authorization)) = (service.namespace(), &service.spec.authorization) else {
        return Vec::new();
    };
    vec![ObjectRef::new(&authorization.policy_ref.name).within(&ns)]
}

/// No policy is named by a config.
pub(crate) fn no_policy_of_config(_config: &AgentConfig) -> Vec<ObjectRef<AccessPolicy>> {
    Vec::new()
}
