//! What `validate` and `resolve` read besides an `AgentService` and its `AgentConfig`: the objects the
//! config names, and the operator's own default (§60a, AD-029).
//!
//! The crate is pure and fetches nothing. A composition root finds the names with [`references`], reads
//! those objects however it reads objects, and gives them back in an [`Externals`]. An object that is not
//! in it is *missing*: `resolve` says so, naming it, and the controller reports `ConfigInvalid`.

use std::collections::{BTreeMap, BTreeSet};

use aap_api::{
    AccessPolicy, AccessTierCap, AgentConfig, AgentEnvironment, AgentService, GithubApp,
    ModelEndpoint, SecurityProfile, ToolProvider, ToolUniverse,
};

use crate::run_pods::RunPodSettings;
use crate::syntax::is_dns_subdomain;

/// The objects an `AgentConfig` may name, and the settings of the operator that fill what it leaves
/// out. [`Externals::default`] is the empty one: no object, no default image and no run pods, which is all an
/// inline config needs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Externals {
    /// The `ModelEndpoint`s of the config's namespace, by name.
    pub model_endpoints: BTreeMap<String, ModelEndpoint>,
    /// The `ToolProvider`s of the config's namespace, by name.
    pub tool_providers: BTreeMap<String, ToolProvider>,
    /// The `AgentEnvironment`s of the config's namespace, by name.
    pub environments: BTreeMap<String, AgentEnvironment>,
    /// The `AccessPolicy`s of the service's namespace, by name: the one `authorization.policyRef` names.
    pub access_policies: BTreeMap<String, AccessPolicy>,
    /// The `ToolUniverse`s of the config's namespace, by name: the one a config names and every one it extends.
    pub tool_universes: BTreeMap<String, ToolUniverse>,
    /// The `SecurityProfile`s of the config's namespace, by name.
    pub security_profiles: BTreeMap<String, SecurityProfile>,
    /// The operator's default agent image (the file's `defaults.agentImage`), used by a config that names none.
    /// `None` (or only white space): the operator has no default, and such a config is invalid.
    pub default_image: Option<String>,
    /// The shared kinds the cluster does not serve, by kind (`ModelEndpoint`, `ToolProvider`): their
    /// CustomResourceDefinition is not installed. A reference to one is missing for a reason other than a
    /// forgotten object, and the issue says so: nobody can create the referent until the CRDs are there.
    pub kinds_not_installed: BTreeSet<String>,
    /// What the operator's deployment says about run pods (the configuration file's `runPods`, slice D15a). `None`: this operator
    /// has no run pods (the chart's `runPods.enabled` is false), and a config that asks for them is invalid.
    pub run_pods: Option<RunPodSettings>,
    /// The claims the deployment allows as a package cache (the file key `defaults.cacheAllowedClaims`, K1): an `environment.cache` names one of
    /// these or is `ConfigInvalid`. **Empty (the default): no agent may have a cache**, because a claim of the namespace that
    /// is not the cache's (another agent's data, this agent's own work volume) must not be mountable by whoever writes a config.
    pub cache_claims: BTreeSet<String>,
    /// The highest access tier a config may ask for (the file key `defaults.maxAccessTier`, K1), `auto` by default, which is the coder's own.
    /// A config above it is `ConfigInvalid`; one that names none gets the ceiling when it is below `auto`.
    pub max_access_tier: AccessTierCap,
    /// The `RuntimeClass` of every agent's own pod (the configuration file's `defaults.agentRuntimeClass`, K14a, AD-052). `None`: no class, and the spec
    /// serialises exactly as it did before the field existed. **Named, it is part of the digest**, so naming it rolls the
    /// agents once, as a new image would.
    pub agent_runtime_class: Option<String>,
    /// How the operator polls an agent's activity (AD-058, ANR-1030a). `None` (the default): the operator does not,
    /// and an agent gets no listener, no port and no rule for it.
    pub activity: Option<ActivityExternals>,
    /// The GitHub App the service's person made for it, found by the operator (ADR 0131, decision 8). A config with
    /// `github.identity` reads it as if it had named the App. `None`: none was found, and such a config is invalid.
    pub github_app: Option<GithubApp>,
}

/// What the deployment says about the activity listener of the agents that may sleep (AD-058, ANR-1030a).
///
/// One token for the whole deployment: the operator never reads a Secret (AD-024), so the agent's pod takes the
/// listener's tokens from a key of a Secret that has this name in every namespace the operator watches, and the
/// operator sends the same value as its bearer. Decided by the owner on 2026-11-27 (ANR-Q142, option A).
///
/// The fields are private and [`ActivityExternals::new`] is the only way in, so no composition root can build one
/// that renders a policy that admits more than the operator: an empty pod-label map would render `podSelector: {}`,
/// which admits every pod of the operator's namespace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivityExternals {
    port: u16,
    tokens_secret: ActivitySecret,
    operator_peer: OperatorPeer,
}

/// A key of a Secret, by name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivitySecret {
    /// The Secret's name.
    pub name: String,
    /// The key.
    pub key: String,
}

/// Where the operator's pods are: one namespace and the labels of its pods.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperatorPeer {
    /// The operator's namespace (matched by `kubernetes.io/metadata.name`).
    pub namespace: String,
    /// Labels of the operator's pods; every one must match. Never empty.
    pub pod_labels: BTreeMap<String, String>,
}

/// Why an [`ActivityExternals`] was refused: the deployment's setting, not an agent's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivityConfigError(String);

impl std::fmt::Display for ActivityConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ActivityConfigError {}

impl ActivityExternals {
    /// Check and keep the deployment's settings.
    ///
    /// # Errors
    ///
    /// An empty pod-label map (it would admit every pod of the operator's namespace), an empty namespace, an empty
    /// Secret name or key, or a port that is below 1024 (the container runs as a non-root user, so it could not bind
    /// it; this also refuses 0) or 8080 (the A2A port).
    pub fn new(
        port: u16,
        tokens_secret: ActivitySecret,
        operator_peer: OperatorPeer,
    ) -> Result<Self, ActivityConfigError> {
        let refuse = |m: &str| Err(ActivityConfigError(m.to_owned()));
        if port < 1024 {
            return refuse("the activity port is below 1024: a non-root container cannot bind it");
        }
        if port == crate::contract::PORT {
            return refuse("the activity port is the A2A port, 8080");
        }
        if tokens_secret.name.trim().is_empty() || tokens_secret.key.trim().is_empty() {
            return refuse("the activity tokens' Secret name and key are required");
        }
        if operator_peer.namespace.trim().is_empty() {
            return refuse("the operator's namespace is required");
        }
        if operator_peer.pod_labels.is_empty() {
            return refuse(
                "the operator's pod labels are required: an empty selector admits every pod of its namespace",
            );
        }
        Ok(Self {
            port,
            tokens_secret,
            operator_peer,
        })
    }

    /// The port the listener binds.
    #[must_use]
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The Secret key of the listener's tokens.
    #[must_use]
    pub fn tokens_secret(&self) -> &ActivitySecret {
        &self.tokens_secret
    }

    /// The only peer that may reach the listener.
    #[must_use]
    pub fn operator_peer(&self) -> &OperatorPeer {
        &self.operator_peer
    }
}

impl Externals {
    /// The App found for the service's identity.
    #[must_use]
    pub fn with_github_app(mut self, app: GithubApp) -> Self {
        self.github_app = Some(app);
        self
    }

    /// The deployment's activity listener (AD-058, ANR-1030a).
    #[must_use]
    pub fn with_activity(mut self, activity: ActivityExternals) -> Self {
        self.activity = Some(activity);
        self
    }

    /// The default image of the operator.
    #[must_use]
    pub fn with_default_image(mut self, image: impl Into<String>) -> Self {
        self.default_image = Some(image.into());
        self
    }

    /// The claims the deployment allows as a package cache.
    #[must_use]
    pub fn with_cache_claims<I, S>(mut self, claims: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.cache_claims = claims.into_iter().map(Into::into).collect();
        self
    }

    /// The deployment's ceiling of the access tier.
    #[must_use]
    pub fn with_max_access_tier(mut self, ceiling: AccessTierCap) -> Self {
        self.max_access_tier = ceiling;
        self
    }

    /// The deployment's settings for run pods.
    #[must_use]
    pub fn with_run_pods(mut self, settings: RunPodSettings) -> Self {
        self.run_pods = Some(settings);
        self
    }

    /// The `RuntimeClass` of every agent's own pod (K14a, AD-052). Empty: none, as before the setting existed.
    #[must_use]
    pub fn with_agent_runtime_class(mut self, class: impl Into<String>) -> Self {
        let class = class.into();
        let class = class.trim();
        self.agent_runtime_class = (!class.is_empty()).then(|| class.to_owned());
        self
    }

    /// A shared kind (`ModelEndpoint` or `ToolProvider`) whose CRD the cluster does not have.
    #[must_use]
    pub fn with_kind_not_installed(mut self, kind: impl Into<String>) -> Self {
        self.kinds_not_installed.insert(kind.into());
        self
    }

    /// A `ModelEndpoint`, kept under its name.
    #[must_use]
    pub fn with_model_endpoint(mut self, endpoint: ModelEndpoint) -> Self {
        let name = endpoint.metadata.name.clone().unwrap_or_default();
        self.model_endpoints.insert(name, endpoint);
        self
    }

    /// Whether `wanted` names an object that this does not hold: one that is missing, or whose whole kind is not served.
    #[must_use]
    pub fn lacks(&self, wanted: &References) -> bool {
        wanted
            .model_endpoint
            .as_ref()
            .is_some_and(|n| !self.model_endpoints.contains_key(n))
            || wanted
                .environment
                .as_ref()
                .is_some_and(|n| !self.environments.contains_key(n))
            || wanted
                .tool_universe
                .as_ref()
                .is_some_and(|n| self.lacks_universe(n))
            || wanted
                .security_profile
                .as_ref()
                .is_some_and(|n| !self.security_profiles.contains_key(n))
            || wanted
                .tool_providers
                .iter()
                .any(|n| !self.tool_providers.contains_key(n))
    }

    /// An `AgentEnvironment`, kept under its name.
    #[must_use]
    pub fn with_environment(mut self, environment: AgentEnvironment) -> Self {
        let name = environment.metadata.name.clone().unwrap_or_default();
        self.environments.insert(name, environment);
        self
    }

    /// Whether `service` names an `AccessPolicy` that this does not hold (it is missing, or the kind is not served).
    #[must_use]
    pub fn lacks_policy(&self, service: &AgentService) -> bool {
        service
            .spec
            .authorization
            .as_ref()
            .is_some_and(|a| !self.access_policies.contains_key(&a.policy_ref.name))
    }

    /// An `AccessPolicy`, kept under its name.
    #[must_use]
    pub fn with_access_policy(mut self, policy: AccessPolicy) -> Self {
        let name = policy.metadata.name.clone().unwrap_or_default();
        self.access_policies.insert(name, policy);
        self
    }

    /// Whether the universe `root`, or one it extends (however far), is not here, or names a provider that is not.
    fn lacks_universe(&self, root: &str) -> bool {
        let mut seen = BTreeSet::new();
        let mut todo = vec![root];
        while let Some(name) = todo.pop() {
            if !seen.insert(name) {
                continue;
            }
            match self.tool_universes.get(name) {
                None => return true,
                Some(u) => {
                    // A provider a server of a universe names is read like one the config names.
                    let provider_missing = u.spec.mcp_servers.values().any(|s| {
                        s.provider_ref
                            .as_ref()
                            .is_some_and(|r| !self.tool_providers.contains_key(&r.name))
                    });
                    if provider_missing {
                        return true;
                    }
                    todo.extend(u.spec.extends.iter().map(|e| e.name.as_str()));
                }
            }
        }
        false
    }

    /// A `ToolUniverse`, kept under its name.
    #[must_use]
    pub fn with_tool_universe(mut self, universe: ToolUniverse) -> Self {
        let name = universe.metadata.name.clone().unwrap_or_default();
        self.tool_universes.insert(name, universe);
        self
    }

    /// A `SecurityProfile`, kept under its name.
    #[must_use]
    pub fn with_security_profile(mut self, profile: SecurityProfile) -> Self {
        let name = profile.metadata.name.clone().unwrap_or_default();
        self.security_profiles.insert(name, profile);
        self
    }

    /// A `ToolProvider`, kept under its name.
    #[must_use]
    pub fn with_tool_provider(mut self, provider: ToolProvider) -> Self {
        let name = provider.metadata.name.clone().unwrap_or_default();
        self.tool_providers.insert(name, provider);
        self
    }
}

/// The names of the objects an `AgentConfig` references, in its own namespace.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct References {
    /// `spec.model.endpointRef.name`.
    pub model_endpoint: Option<String>,
    /// `spec.environmentRef.name`.
    pub environment: Option<String>,
    /// `spec.toolUniverseRef.name`: the universe the config names. The ones it extends are read from it.
    pub tool_universe: Option<String>,
    /// `spec.securityRef.name`.
    pub security_profile: Option<String>,
    /// Every `spec.tools.mcpServers.<n>.providerRef.name`, once each, in name order.
    pub tool_providers: BTreeSet<String>,
}

impl References {
    /// Whether the config references nothing.
    pub fn is_empty(&self) -> bool {
        self.model_endpoint.is_none()
            && self.environment.is_none()
            && self.tool_universe.is_none()
            && self.security_profile.is_none()
            && self.tool_providers.is_empty()
    }
}

/// What `config` references. A composition root reads these, and a controller that watches the kinds
/// uses it to find the configs a changed object concerns. A reference whose name is empty, or is not the
/// name of an object (a DNS-1123 subdomain), is not one: `validate` reports it, and nothing is ever
/// requested of the API server under such a name.
pub fn references(config: &AgentConfig) -> References {
    let spec = &config.spec;
    References {
        model_endpoint: spec
            .model
            .as_ref()
            .and_then(|m| m.endpoint_ref.as_ref())
            .map(|r| r.name.clone())
            .filter(|n| is_dns_subdomain(n)),
        environment: spec
            .environment_ref
            .as_ref()
            .map(|r| r.name.clone())
            .filter(|n| is_dns_subdomain(n)),
        tool_universe: spec
            .tool_universe_ref
            .as_ref()
            .map(|r| r.name.clone())
            .filter(|n| is_dns_subdomain(n)),
        security_profile: spec
            .security_ref
            .as_ref()
            .map(|r| r.name.clone())
            .filter(|n| is_dns_subdomain(n)),
        tool_providers: spec
            .tools
            .mcp_servers
            .values()
            .filter_map(|s| s.provider_ref.as_ref())
            .map(|r| r.name.clone())
            .filter(|n| is_dns_subdomain(n))
            .collect(),
    }
}
