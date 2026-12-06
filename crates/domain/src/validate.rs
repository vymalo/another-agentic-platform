//! `validate`: the rules §59a leaves to the reconciler, because they need a second object or more
//! than a CRD schema can say. Each is reported with the field it is about; none stops at the first.

use std::collections::BTreeSet;
use std::fmt;

use aap_api::{
    AgentConfig, AgentService, Binary, HarnessType, MAX_CONTEXT_WINDOW, SecretKeyRef, Tools,
    Topology, VolumeScope,
};

use crate::contract::{self, env};
use crate::externals::Externals;
use crate::refs::{Materialized, Origins, materialize};
use crate::syntax::{
    MAX_WHEN_KEYWORDS, is_adam_group_name, is_adam_server_name, is_adam_tool_name, is_config_key,
    is_dns_label, is_dns_subdomain, is_env_name, is_http_token, is_mount_path,
    is_plain_http_remote, is_relative_file_path, is_size, parse_http_url, paths_overlap, shown_url,
    when_keyword_issue,
};
use crate::{convert, plan};

/// One reason an `AgentService` and its `AgentConfig` cannot be resolved. The controller reports
/// them as `ConfigResolved: False` with the reason `ConfigInvalid`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigIssue {
    /// The field, as a path from the object: `AgentConfig spec.tools.mcpServers[search].url`.
    pub field: String,
    /// What is wrong, and what to do about it.
    pub message: String,
}

impl fmt::Display for ConfigIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}

/// The longest service name: the StatefulSet's pod label `controller-revision-hash` is the name plus
/// eleven characters and a label value is at most 63 (*unverified* here: Kubernetes issue 64023).
const MAX_NAME: usize = 52;

pub(crate) struct Issues(pub(crate) Vec<ConfigIssue>);

impl Issues {
    fn add(&mut self, field: impl Into<String>, message: impl Into<String>) {
        self.0.push(ConfigIssue {
            field: field.into(),
            message: message.into(),
        });
    }
}

/// Check the rules the reconciler owns: the cross-object ones and the ones of the adam-rs chart's
/// `_validate.tpl`, so the same mistakes fail the same way (§59a, "Validation").
///
/// The objects the config references are read out of `externals` first (§60a, AD-029), and **checked
/// as the inline form is**: a `ToolProvider`'s URL, header names, prefixes and Secret references by the
/// rules of an inline server, a `ModelEndpoint`'s address and key by the rules of an inline model,
/// each issue naming the referent (`ToolProvider websearch spec.mcp.url`). A referent that is not in
/// `externals`, and a config with no image when there is no default, are issues too.
///
/// It also re-checks the shape rules the CRD's CEL states (one of two, a block that goes with a
/// binary): `resolve` relies on them, and an object that reached the controller without an API
/// server's CEL (a test, a CRD installed without the rules) must not be resolved into something
/// half-made.
///
/// # Errors
///
/// Every issue found, in a fixed order: the service, then the references and the image, then the
/// config.
pub fn validate(
    service: &AgentService,
    config: &AgentConfig,
    externals: &Externals,
) -> Result<(), Vec<ConfigIssue>> {
    check_all(service, &materialize(config, externals), externals)
}

/// The issues of a service and a config whose references have been read.
pub(crate) fn check_all(
    service: &AgentService,
    read: &Materialized,
    externals: &Externals,
) -> Result<(), Vec<ConfigIssue>> {
    let mut v = Issues(Vec::new());
    check_service(&mut v, service, &read.config);
    v.0.extend(read.issues.iter().cloned());
    let profiles_owned =
        crate::resolve::model_profiles(&read.config, &read.origins, externals).is_some();
    check_config(&mut v, &read.config, &read.origins, profiles_owned);
    check_reasoning(&mut v, &read.config, &read.origins, externals);
    check_run_pods_offered(&mut v, &read.config, externals);
    check_deployment_limits(&mut v, service, &read.config, externals);
    if v.0.is_empty() { Ok(()) } else { Err(v.0) }
}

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
fn check_deployment_limits(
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
fn check_run_pods_offered(v: &mut Issues, cfg: &AgentConfig, externals: &Externals) {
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

/// Check an `AgentConfig` by itself: the rules of [`validate`] that need no `AgentService` and no
/// other object. The `AgentConfig` controller reports them as its `Valid` condition (§59a,
/// "Reconciliation"). A config that passes can still fail [`validate`]: the rules that read both objects
/// (a placement that fits the number of workers, a reference that names this config) are the
/// service's, and the objects the config references, and the operator's default image, are
/// `validate`'s `externals`. Here a reference is only checked to name something.
///
/// # Errors
///
/// Every issue found, in the order [`validate`] reports the config's.
pub fn validate_config(config: &AgentConfig) -> Result<(), Vec<ConfigIssue>> {
    let mut v = Issues(Vec::new());
    check_config(&mut v, config, &Origins::default(), false);
    if v.0.is_empty() { Ok(()) } else { Err(v.0) }
}

/// The address of a model: a URL, or the Secret key that holds one. Shared by an inline model and a `ModelEndpoint`.
fn check_base_url(v: &mut Issues, base_at: &str, base: &aap_api::BaseUrl) {
    match (&base.value, &base.secret_ref) {
        (Some(url), None) => {
            if let Err(why) = parse_http_url(url, false) {
                v.add(
                    format!("{base_at}.value"),
                    format!("{:?}: {why}", shown_url(url)),
                );
            }
        }
        (None, Some(r)) => secret_ref(v, &format!("{base_at}.secretRef"), r),
        _ => v.add(base_at, "exactly one of value and secretRef"),
    }
}

/// The URL of an MCP server: http or https, no credentials in it. Whether it parsed. Shared by an inline server
/// and a `ToolProvider`; the plain-http rule is the config's (`tools.allowInsecureHttp`) and stays there.
fn check_mcp_url(v: &mut Issues, url_at: &str, url: &str) -> bool {
    match parse_http_url(url, true) {
        Err(why) => {
            v.add(
                url_at,
                format!("{:?}: {why}. A URL is http or https with no user name, password or ${{VAR}} in it (a secret in a URL reaches the logs)", shown_url(url)),
            );
            false
        }
        Ok(_) => true,
    }
}

/// One header of an MCP server: its name, its prefix and the Secret key of its value.
fn check_header(v: &mut Issues, header_at: &str, name: &str, header: &aap_api::McpHeader) {
    if !is_http_token(name) {
        v.add(header_at, "not an HTTP header name");
    }
    if header.prefix.as_deref().is_some_and(|p| p.contains("${")) {
        v.add(
            format!("{header_at}.prefix"),
            "plain text such as \"Bearer \": the secret is added from the Secret, never written",
        );
    }
    secret_ref(v, &format!("{header_at}.secretRef"), &header.secret_ref);
}

/// Judge a `ModelEndpoint` on its own, by the rules an inline model's address and key meet inside an `AgentConfig`
/// (K2, §60a): the address is an http(s) URL with no credentials in it, or the Secret key that holds one, and the
/// key names a Secret and a key. The controller writes the result as the `Accepted` condition.
///
/// # Errors
///
/// Every issue found, each naming its field (`ModelEndpoint gateway spec.baseUrl.value`).
pub fn validate_endpoint(endpoint: &aap_api::ModelEndpoint) -> Result<(), Vec<ConfigIssue>> {
    let name = endpoint.metadata.name.as_deref().unwrap_or("(unnamed)");
    let at = format!("ModelEndpoint {name} spec");
    let spec = &endpoint.spec;
    let mut v = Issues(Vec::new());
    if spec.title.trim().is_empty() {
        v.add(format!("{at}.title"), "the title is empty");
    }
    check_base_url(&mut v, &format!("{at}.baseUrl"), &spec.base_url);
    if let Some(key) = &spec.api_key_secret_ref {
        secret_ref(&mut v, &format!("{at}.apiKeySecretRef"), key);
    }
    // ADR 0063: the levels each alias accepts, each once; the map's size is the schema's bound (32).
    for (alias, entry) in &spec.reasoning {
        let levels = entry;
        if alias.trim().is_empty() {
            v.add(format!("{at}.reasoning"), "an alias is empty");
        }
        let mut seen = std::collections::BTreeSet::new();
        for (i, level) in levels.efforts.iter().enumerate() {
            if !seen.insert(*level) {
                v.add(
                    format!("{at}.reasoning[{alias}].efforts[{i}]"),
                    "the level is listed twice: the levels are a set",
                );
            }
        }
        check_wire(&mut v, &format!("{at}.reasoning[{alias}]"), entry);
    }
    if v.0.is_empty() { Ok(()) } else { Err(v.0) }
}

/// The rules of adam's model profile for the wire of one alias (adam-rs `adam-model` `profiles.rs`, `validate`, *verified 2026-12-05*
/// at `b5d1c7e` and `main`): a wire needs a level and a level needs a wire to be written as a profile; the `thinking_budget`
/// wire has no `none` level and needs a budget for every other level and for no other; budgets belong to that wire.
fn check_wire(v: &mut Issues, at: &str, r: &aap_api::ModelReasoning) {
    use aap_api::{ReasoningEffort, ReasoningWire};
    if r.wire.is_some() && r.efforts.is_empty() {
        v.add(
            format!("{at}.wire"),
            "a wire needs at least one level in efforts: an alias with no level takes no reasoning setting",
        );
    }
    for (level, tokens) in &r.budgets {
        if tokens.0 < 1 {
            v.add(
                format!("{at}.budgets"),
                format!("the budget of {} must be at least 1 token", level.as_str()),
            );
        }
    }
    match r.wire {
        Some(ReasoningWire::ThinkingBudget) => {
            if r.efforts.contains(&ReasoningEffort::None) {
                v.add(
                    format!("{at}.efforts"),
                    "none is not available with the thinking_budget wire, which has no disabled form: leave it out or use another wire",
                );
            }
            for level in r.efforts.iter().filter(|l| **l != ReasoningEffort::None) {
                if !r.budgets.contains_key(level) {
                    v.add(
                        format!("{at}.budgets"),
                        format!("{} is a level but has no budget", level.as_str()),
                    );
                }
            }
            for level in r.budgets.keys() {
                if !r.efforts.contains(level) {
                    v.add(
                        format!("{at}.budgets"),
                        format!("{} is not one of the levels", level.as_str()),
                    );
                }
            }
        }
        _ => {
            if !r.budgets.is_empty() {
                v.add(
                    format!("{at}.budgets"),
                    "budgets need the thinking_budget wire",
                );
            }
        }
    }
}

/// Judge a `ToolProvider` on its own, by the rules an inline MCP server meets inside an `AgentConfig` (K2, §60a): the
/// URL, each header (its name, its prefix, its Secret key, which must be a variable name the operator does not set
/// itself) and each tool of the allow-list.
///
/// **What only a config can say is left to it:** a plain `http://` URL to another machine needs the config's
/// `tools.allowInsecureHttp`. A tool is named `<server>__<tool>` for the model (at most 64 characters), and the server's
/// name is the *config's* own key for it, which the object cannot know: here the **object's own name** stands for it, so a
/// provider whose name leaves no room for its tools is not accepted. An agent that names the provider under a shorter key
/// is still told its own verdict by `validate`.
///
/// # Errors
///
/// Every issue found, each naming its field (`ToolProvider search spec.mcp.tools[1]`).
pub fn validate_provider(provider: &aap_api::ToolProvider) -> Result<(), Vec<ConfigIssue>> {
    let name = provider.metadata.name.as_deref().unwrap_or("(unnamed)");
    let at = format!("ToolProvider {name} spec");
    let (spec, mcp) = (&provider.spec, &provider.spec.mcp);
    let mut v = Issues(Vec::new());
    if spec.title.trim().is_empty() {
        v.add(format!("{at}.title"), "the title is empty");
    }
    check_mcp_url(&mut v, &format!("{at}.mcp.url"), &mcp.url);
    for (header, h) in &mcp.headers {
        let header_at = format!("{at}.mcp.headers[{header}]");
        check_header(&mut v, &header_at, header, h);
        let key = h.secret_ref.key.as_str();
        if !key.trim().is_empty() {
            if !is_env_name(key) {
                v.add(
                    format!("{header_at}.secretRef.key"),
                    "the variable that carries a header's secret is named by the Secret key, so the key must be a variable name ([A-Za-z_][A-Za-z0-9_]*)",
                );
            } else if env::OPERATOR_SET.contains(&key) {
                v.add(
                    format!("{header_at}.secretRef.key"),
                    "this is a variable the operator sets for the agent itself: use another key in the Secret",
                );
            }
        }
    }
    if let Some(when) = &mcp.when {
        check_when(&mut v, &format!("{at}.mcp.when"), when);
    }
    for (i, tool) in mcp.tools.iter().enumerate() {
        if !is_adam_tool_name(name, tool) {
            v.add(
                format!("{at}.mcp.tools[{i}]"),
                format!("{tool:?} cannot be named <server>__{tool} for the model: adam-rs takes letters, digits, `-` and `_`, not starting with `_`, and at most 64 characters with the server's name and `__`"),
            );
        }
    }
    if v.0.is_empty() { Ok(()) } else { Err(v.0) }
}

/// The references file of the coder: exactly one of a ConfigMap key and a Secret key, each named by a DNS subdomain and a key that is a
/// file name. A secret is a reference and never a value (AD-024).
fn check_references(v: &mut Issues, at: &str, references: &aap_api::ReferencesFile) {
    let (kind, name, key) = match (&references.config_map_key_ref, &references.secret_key_ref) {
        (Some(c), None) => ("configMapKeyRef", &c.name, &c.key),
        (None, Some(s)) => ("secretKeyRef", &s.name, &s.key),
        _ => {
            v.add(
                at,
                "exactly one of configMapKeyRef and secretKeyRef names the file of references",
            );
            return;
        }
    };
    let name_at = format!("{at}.{kind}.name");
    if name.trim().is_empty() {
        v.add(&name_at, "the name is empty");
    } else if let Some(issue) = name_issue(&name_at, name) {
        v.0.push(issue);
    }
    if !is_config_key(key) {
        v.add(
            format!("{at}.{kind}.key"),
            "the key is the name of the file in the pod: 1 to 253 letters, digits, `-`, `_` and `.`, and not `.`, `..` or a name that starts with `..`",
        );
    }
}

/// The keywords of a `when`, by the rule of adam-rs `when_of`: 1 to 16, each a word adam can match (trimmed, not empty, at
/// most 64 characters, no control or format character). A keyword is never quoted: it may be anything a person typed.
fn check_when(v: &mut Issues, at: &str, when: &aap_api::McpWhen) {
    if when.keywords.is_empty() {
        v.add(
            format!("{at}.keywords"),
            "no keyword, so the server would never load: leave `when` out to load it for every run",
        );
    }
    if when.keywords.len() > MAX_WHEN_KEYWORDS {
        v.add(
            format!("{at}.keywords"),
            format!(
                "{} keywords: at most {MAX_WHEN_KEYWORDS}",
                when.keywords.len()
            ),
        );
    }
    for (i, word) in when.keywords.iter().enumerate() {
        if let Some(issue) = when_keyword_issue(word) {
            v.add(format!("{at}.keywords[{i}]"), issue);
        }
    }
}

/// The issue for `name`, written in `field`, when it cannot be the name of an object: not a DNS-1123
/// subdomain. A reference's name goes into the path of a request to the API server (`.../modelendpoints/<name>`),
/// so a name with a space makes the request fail for good and one with a `?` adds a query to it: such a
/// name is refused before anything is read. The CRD only requires a name to be non-empty, and says nothing
/// more on purpose (a pattern would tighten `configRef` too, which is a schema change), so this is where
/// it is held. An empty name is the caller's own issue.
///
/// `field` is the path the issue is about (`AgentConfig spec.model.endpointRef.name`).
#[must_use]
pub fn name_issue(field: impl Into<String>, name: &str) -> Option<ConfigIssue> {
    if name.trim().is_empty() || is_dns_subdomain(name) {
        return None;
    }
    let shown: String = name.chars().take(64).collect();
    let cut = if name.chars().count() > 64 { "…" } else { "" };
    Some(ConfigIssue {
        field: field.into(),
        message: format!(
            "{shown:?}{cut} is not the name of an object: a name is lower case letters, digits, `-` and `.`, starts and ends with a letter or a digit, and has at most 253 characters (a DNS-1123 subdomain)"
        ),
    })
}

pub(crate) fn secret_ref(v: &mut Issues, field: &str, r: &SecretKeyRef) {
    if r.name.trim().is_empty() || r.key.trim().is_empty() {
        v.add(field, "a Secret reference needs a name and a key");
    }
}

fn check_service(v: &mut Issues, svc: &AgentService, cfg: &AgentConfig) {
    let me = "AgentService";
    let name = svc.metadata.name.as_deref().unwrap_or_default();
    if !is_dns_label(name) || name.len() > MAX_NAME {
        v.add(
            format!("{me} metadata.name"),
            format!("{name:?} is not a DNS label of at most {MAX_NAME} characters: the operator derives `<name>-front`, `<name>-agent-<hash>` and `<name>-db-app` from it"),
        );
    }
    if let Some(owner) = &svc.spec.owner
        && !aap_api::is_owner_name(owner)
    {
        v.add(
            format!("{me} spec.owner"),
            "is not 1 to 63 characters of lower-case letters, digits, `-` and `_`, starting with a letter or a digit",
        );
    }
    let ns = svc.metadata.namespace.as_deref().unwrap_or_default();
    if ns.is_empty() {
        v.add(
            format!("{me} metadata.namespace"),
            "the object has no namespace",
        );
    }
    if svc.spec.config_ref.name != cfg.metadata.name.clone().unwrap_or_default() {
        v.add(
            format!("{me} spec.configRef.name"),
            format!(
                "names {:?}, and the AgentConfig given is {:?}",
                svc.spec.config_ref.name,
                cfg.metadata.name.clone().unwrap_or_default()
            ),
        );
    }
    if let (Some(a), Some(b)) = (&svc.metadata.namespace, &cfg.metadata.namespace)
        && a != b
    {
        v.add(
            format!("{me} spec.configRef"),
            format!("the AgentConfig is in namespace {b:?}, the service in {a:?}: a reference is to the same namespace"),
        );
    }

    let a2a = &svc.spec.interfaces.a2a;
    if !a2a.enabled {
        v.add(
            format!("{me} spec.interfaces.a2a.enabled"),
            "false: v0 serves A2A and nothing else, so a service with A2A off is not served at all (an adam agent would also fail closed without a token, exit 78)",
        );
    }
    match &a2a.bearer_tokens_secret_ref {
        Some(r) => secret_ref(v, &format!("{me} spec.interfaces.a2a.bearerTokensSecretRef"), r),
        // The platform's registry contract is that a listed agent accepts the orchestrator's token
        // (`AGENT_REGISTRY_AGENT_TOKEN`), which the operator passes to either harness as A2A_BEARER_TOKENS.
        None => v.add(
            format!("{me} spec.interfaces.a2a.bearerTokensSecretRef"),
            "no token, no server: a listed agent accepts the orchestrator's token, so the Secret key that holds A2A_BEARER_TOKENS is required",
        ),
    }
    if let Some(url) = a2a.public_url.as_deref().filter(|u| !u.is_empty())
        && let Err(why) = parse_http_url(url, false)
    {
        v.add(
            format!("{me} spec.interfaces.a2a.publicUrl"),
            format!("{:?}: {why}", shown_url(url)),
        );
    }
    check_a2a_server(v, a2a, plan::a2a(cfg).is_some());
    if svc.spec.interfaces.responses.enabled || svc.spec.interfaces.mcp.enabled {
        v.add(
            format!("{me} spec.interfaces"),
            "responses and mcp cannot be enabled: v0 serves A2A only",
        );
    }

    let scaling = &svc.spec.scaling;
    if scaling.workers < 1 {
        v.add(format!("{me} spec.scaling.workers"), "at least one worker");
    }
    if scaling.front.is_some() && scaling.topology != Topology::Split {
        v.add(
            format!("{me} spec.scaling.front"),
            "only allowed with topology: split",
        );
    }
    if scaling.front.as_ref().is_some_and(|f| f.replicas < 1) {
        v.add(
            format!("{me} spec.scaling.front.replicas"),
            "at least one replica",
        );
    }
    // A bring-your-own A2A image is one server (AD-054): a front and workers is adam's topology.
    if plan::a2a(cfg).is_some() && scaling.topology != Topology::Combined {
        v.add(
            format!("{me} spec.scaling.topology"),
            "an a2a image is one server: only topology combined is built for it",
        );
    }
    // The chart's rule: more than one worker needs a placement, or a run that lands on a worker
    // without its worktree forks into a second pull request. Only the coder has a worktree.
    if plan::is_coder(cfg) && scaling.workers > 1 && plan::placement(cfg).is_empty() {
        v.add(
            format!("{me} spec.scaling.workers"),
            format!(
                "{} workers need AgentConfig spec.harness.adam.coder.workspacePlacement (shared, affinity or isolated): runs move between workers at every step, and a run that lands on a worker without its worktree would fork into a second pull request",
                scaling.workers
            ),
        );
    }

    // The chart's rule for run pods: a run pod mounts one claim, and the per-replica claim of one worker cannot serve
    // the runs of the others.
    if plan::run_pods(cfg).is_some()
        && scaling.workers > 1
        && plan::work_volume(cfg).is_some_and(|w| w.source.persistent.per_replica)
    {
        v.add(
            format!("{me} spec.scaling.workers"),
            format!(
                "{} workers with run pods need the work volume to be one ReadWriteMany claim (perReplica: false, with workspacePlacement shared or affinity): a run pod mounts one claim, and the claim of one worker cannot serve the runs of the others",
                scaling.workers
            ),
        );
    }

    let store = &svc.spec.store.postgres;
    match (&store.secret_ref, &store.cnpg) {
        (Some(r), None) => secret_ref(v, &format!("{me} spec.store.postgres.secretRef"), r),
        (None, Some(c)) => {
            if c.instances < 1 {
                v.add(
                    format!("{me} spec.store.postgres.cnpg.instances"),
                    "at least one instance",
                );
            }
            if !is_size(&c.storage.size.0) {
                v.add(
                    format!("{me} spec.store.postgres.cnpg.storage.size"),
                    format!("{:?} is not a size such as 5Gi", c.storage.size.0),
                );
            }
            if let Some(w) = &c.wal_storage
                && !is_size(&w.size.0)
            {
                v.add(
                    format!("{me} spec.store.postgres.cnpg.walStorage.size"),
                    format!("{:?} is not a size such as 5Gi", w.size.0),
                );
            }
            if let Some(pg) = &c.postgresql {
                for key in pg.parameters.keys() {
                    if !aap_api::CNPG_PARAMETERS.contains(&key.as_str()) {
                        v.add(
                            format!("{me} spec.store.postgres.cnpg.postgresql.parameters"),
                            format!(
                                "{key:?} is not allowed; the parameters are {}",
                                aap_api::CNPG_PARAMETERS.join(", ")
                            ),
                        );
                    }
                }
            }
        }
        _ => v.add(
            format!("{me} spec.store.postgres"),
            "exactly one of secretRef and cnpg",
        ),
    }

    let (_, problems) = convert::peers(&svc.spec.access.allow_from);
    for (field, message) in problems {
        v.add(format!("{me} {field}"), message);
    }
}

/// `profiles_owned`: the operator writes the model's profile file itself (the `ModelEndpoint` gives the model a wire), so
/// `MODEL_ALIASES_FILE` is its variable; with no such profile the name is the agent's, as it was before the operator wrote one.
fn check_config(v: &mut Issues, cfg: &AgentConfig, origins: &Origins, profiles_owned: bool) {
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

/// The rules of the adam-rs block that need the config alone.
fn check_adam(v: &mut Issues, cfg: &AgentConfig, adam: &aap_api::Adam) {
    let me = "AgentConfig";
    let coder = adam.coder.as_ref();
    match adam.binary {
        Binary::AdamCoder => {
            if adam.agent.embedded.is_none() || adam.agent.folder.is_some() || coder.is_none() {
                v.add(
                    format!("{me} spec.harness.adam"),
                    "binary adam-coder needs agent.embedded and the coder block, and no folder",
                );
            }
            if adam.max_access_tier.is_some() {
                v.add(
                    format!("{me} spec.harness.adam.maxAccessTier"),
                    "maxAccessTier is for an agent folder; the coder has coder.maxAccessTier",
                );
            }
        }
        Binary::AdamAgent => {
            if adam.agent.folder.is_none() || adam.agent.embedded.is_some() || coder.is_some() {
                v.add(
                    format!("{me} spec.harness.adam"),
                    "binary adam-agent needs agent.folder and no coder block",
                );
            }
        }
    }

    if let Some(folder) = &adam.agent.folder {
        check_folder(v, folder);
    }
    if let Some(coder) = coder {
        check_coder(v, cfg, coder);
    }
    check_worker_settings(v, adam);
}

/// The bounds of adam for `maxParallelToolCalls` and `sessions` (adam-rs `crates/adam-service/src/config.rs`, *verified 2026-12-05*): the
/// CRD says the same, and adam would exit 78 on a value outside them, so a pod that cannot start is refused here, naming the field.
fn check_worker_settings(v: &mut Issues, adam: &aap_api::Adam) {
    let at = "AgentConfig spec.harness.adam";
    if let Some(n) = adam.uploads_inline_max_bytes
        && !(1..=268_435_456).contains(&n)
    {
        v.add(
            format!("{at}.uploadsInlineMaxBytes"),
            format!(
                "{n}: a whole number of bytes from 1 to 268435456 (256 MiB; adam exits 78 on anything else), or leave it out"
            ),
        );
    }
    if let Some(n) = adam.max_parallel_tool_calls
        && !(1..=32).contains(&n)
    {
        v.add(
            format!("{at}.maxParallelToolCalls"),
            format!(
                "{n}: a whole number from 1 to 32 (adam exits 78 on anything else), or leave it out"
            ),
        );
    }
    let Some(sessions) = &adam.sessions else {
        return;
    };
    let mut all_in_bounds = true;
    for (field, value, low, high) in [
        ("maxOpen", sessions.max_open, 1, 100),
        ("maxWorking", sessions.max_working, 1, 32),
        ("maxRounds", sessions.max_rounds, 2, 200),
        ("idleDays", sessions.idle_days, 1, 365),
    ] {
        if let Some(n) = value
            && !(low..=high).contains(&n)
        {
            all_in_bounds = false;
            v.add(
                format!("{at}.sessions.{field}"),
                format!("{n}: a whole number from {low} to {high} (adam exits 78 on anything else), or leave it out"),
            );
        }
    }
    // A bound that is wrong is its own issue: the pair is judged only when both are fine.
    if all_in_bounds && let Some(working) = sessions.max_working {
        let open = sessions
            .max_open
            .unwrap_or(aap_api::SESSION_MAX_OPEN_DEFAULT);
        if working > open {
            v.add(
                format!("{at}.sessions.maxWorking"),
                format!(
                    "{working} is more than maxOpen ({open}{}): adam exits 78 on a conflict",
                    if sessions.max_open.is_none() {
                        ", its default"
                    } else {
                        ""
                    }
                ),
            );
        }
    }
}

/// The rules of a bring-your-own A2A image (AD-054): its own fields, and the adam-rs fields it has no
/// use for and would otherwise be a lie.
/// A path that can be a URL's path as it is: absolute, and nothing that would end it or be escaped
/// (`?` starts a query, `#` a fragment, a space and a backslash are not the same byte in a URL).
fn is_url_path(path: &str) -> bool {
    path.starts_with('/')
        && !path
            .chars()
            .any(|c| matches!(c, '?' | '#' | ' ' | '\\') || c.is_control())
}

fn check_a2a(v: &mut Issues, cfg: &AgentConfig, a2a: &aap_api::A2a) {
    let me = "AgentConfig";
    let at = format!("{me} spec.harness.a2a");
    check_image_ref(v, &format!("{at}.image.ref"), &a2a.image.reference);
    if !(1..=65535).contains(&a2a.port) {
        v.add(
            format!("{at}.port"),
            format!("{}: a port number, 1 to 65535", a2a.port),
        );
    }
    if !is_url_path(&a2a.card_path) {
        v.add(
            format!("{at}.cardPath"),
            "an absolute path that is a path and nothing else: it starts with `/` and holds no `?`, `#`, space or backslash (the registry lists it as the card's URL)",
        );
    }
    if !is_url_path(&a2a.health_path) {
        v.add(
            format!("{at}.healthPath"),
            "an absolute path: it starts with `/` and holds no `?`, `#`, space or backslash",
        );
    }
    let mut names = BTreeSet::new();
    for (i, e) in a2a.env.iter().enumerate() {
        let env_at = format!("{at}.env[{i}]");
        if !is_env_name(&e.name) {
            v.add(
                format!("{env_at}.name"),
                "not a variable name ([A-Za-z_][A-Za-z0-9_]*)",
            );
        } else if !names.insert(e.name.as_str()) {
            v.add(
                format!("{env_at}.name"),
                "two variables of the image have this name",
            );
        }
        match (&e.value, &e.secret_key_ref) {
            (Some(_), None) => {}
            (None, Some(r)) => secret_ref(v, &format!("{env_at}.secretKeyRef"), r),
            _ => v.add(&env_at, "exactly one of value and secretKeyRef"),
        }
    }
    if a2a.env.len() as u64 > aap_api::MAX_A2A_ENV {
        v.add(
            format!("{at}.env"),
            format!(
                "{} variables: at most {} (a schema bound)",
                a2a.env.len(),
                aap_api::MAX_A2A_ENV
            ),
        );
    }

    // The adam-rs fields an A2A image has no use for: the platform would render them and the image
    // would never read them.
    if cfg.spec.environment.image.is_some() {
        v.add(
            format!("{me} spec.environment.image"),
            "an a2a harness names its image in spec.harness.a2a.image: one image, one source",
        );
    }
    if cfg.spec.environment.cache.is_some() {
        v.add(
            format!("{me} spec.environment.cache"),
            "an a2a image has no package cache: the platform mounts none",
        );
    }
    if !cfg.spec.environment.volumes.is_empty() {
        v.add(
            format!("{me} spec.environment.volumes"),
            "an a2a image has no work volume: the platform mounts none",
        );
    }
    if cfg.spec.tools != Tools::default() {
        v.add(
            format!("{me} spec.tools"),
            "an a2a image gets no tools from the platform: it brings its own",
        );
    }
    if !cfg.spec.extra_env.is_empty() {
        v.add(
            format!("{me} spec.extraEnv"),
            "an a2a image gets no extraEnv: spec.harness.a2a.env is the one way to set a variable",
        );
    }
    if !cfg.spec.secret_env.is_empty() {
        v.add(
            format!("{me} spec.secretEnv"),
            "an a2a image gets no secretEnv: spec.harness.a2a.env is the one way to set a variable",
        );
    }
}

/// `model.reasoningEffort` (ADR 0063): the level must be one the named `ModelEndpoint` declares for the
/// model, and a model with no entry (or an empty list) takes no reasoning setting, so a level for it is
/// `ConfigInvalid`. An inline model is left to the deployment's profile, which the platform does not
/// read: the field is not judged there.
fn check_reasoning(v: &mut Issues, cfg: &AgentConfig, origins: &Origins, externals: &Externals) {
    let me = "AgentConfig";
    let Some(model) = &cfg.spec.model else {
        return;
    };
    let Some(level) = model.reasoning_effort else {
        return;
    };
    // `materialize` reads the endpoint into the inline form, so `endpointRef` is gone here; the origin says
    // which endpoint the address and the key came from, and that is the object that declares the levels.
    let Some(name) = origins.endpoint.as_deref() else {
        return;
    };
    let Some(endpoint) = externals.model_endpoints.get(name) else {
        // `materialize` said the endpoint is missing; that issue is the one to fix.
        return;
    };
    let efforts = endpoint
        .spec
        .reasoning
        .get(&model.model)
        .map(|r| r.efforts.as_slice())
        .unwrap_or(&[]);
    if efforts.contains(&level)
        && endpoint
            .spec
            .reasoning
            .get(&model.model)
            .and_then(|r| r.wire)
            .is_none()
    {
        v.add(
            format!("{me} spec.model.reasoningEffort"),
            format!(
                "ModelEndpoint {} declares the levels of the model {} but no wire (spec.reasoning[{}].wire): the platform cannot write the model profile adam needs to send a level",
                name, model.model, model.model
            ),
        );
    }
    if !efforts.contains(&level) {
        let declared = if efforts.is_empty() {
            "none".to_owned()
        } else {
            efforts
                .iter()
                .map(|e| e.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        v.add(
            format!("{me} spec.model.reasoningEffort"),
            format!(
                "{}: ModelEndpoint {} declares no such level for the model {} (it declares {}); a model with no level takes none",
                level.as_str(),
                name,
                model.model,
                declared
            ),
        );
    }
}

/// The model of an adam-rs agent. With a `ModelEndpoint` the address and the key were read from it,
/// and an issue about them is about it: `ModelEndpoint gateway spec.baseUrl`, not a field the config
/// does not have.
fn check_model(v: &mut Issues, cfg: &AgentConfig, origins: &Origins) {
    let me = "AgentConfig";
    // `check_config` refused a config with no model already.
    let Some(model) = &cfg.spec.model else {
        return;
    };
    let (base_at, key_at) = match &origins.endpoint {
        Some(endpoint) => (
            format!("ModelEndpoint {endpoint} spec.baseUrl"),
            format!("ModelEndpoint {endpoint} spec.apiKeySecretRef"),
        ),
        None => (
            format!("{me} spec.model.baseUrl"),
            format!("{me} spec.model.apiKeySecretRef"),
        ),
    };
    if model.model.trim().is_empty() {
        v.add(format!("{me} spec.model.model"), "the model alias is empty");
    }
    match (
        &model.endpoint_ref,
        &model.base_url,
        &model.api_key_secret_ref,
    ) {
        // A reference `materialize` could not read: it said so. Here it only has to name something.
        (Some(r), None, None) => {
            let at = format!("{me} spec.model.endpointRef.name");
            if r.name.trim().is_empty() {
                v.add(&at, "the name is empty");
            } else if let Some(issue) = name_issue(&at, &r.name) {
                v.0.push(issue);
            }
        }
        (Some(_), _, _) => v.add(
            format!("{me} spec.model"),
            "endpointRef is exclusive with baseUrl and apiKeySecretRef",
        ),
        (None, Some(base), key) => {
            check_base_url(v, &base_at, base);
            // AD-084: `key` (the default) needs a key; `injector` holds none, and a key beside it is refused.
            // `device` holds none either: it signs in with the issuer's device grant, and adam exits 78 on a key beside it.
            match (model.auth.unwrap_or_default(), key) {
                (aap_api::ModelAuth::Key, Some(key)) => secret_ref(v, &key_at, key),
                (aap_api::ModelAuth::Key, None) => v.add(
                    &key_at,
                    "no key: model.auth is key, which needs one (an apiKeySecretRef, or a ModelEndpoint that has one), or set model.auth to injector or device",
                ),
                (aap_api::ModelAuth::Injector, Some(_)) => v.add(
                    &key_at,
                    "a key beside model.auth injector: the agent holds none, so remove the key (and use a ModelEndpoint that has none)",
                ),
                (aap_api::ModelAuth::Device, Some(_)) => v.add(
                    &key_at,
                    "a key beside model.auth device: the agent signs in and holds none, so remove the key (and use a ModelEndpoint that has none)",
                ),
                (aap_api::ModelAuth::Injector | aap_api::ModelAuth::Device, None) => {}
            }
        }
        (None, None, _) => v.add(
            format!("{me} spec.model"),
            "needs an endpointRef, or a baseUrl with an apiKeySecretRef (a baseUrl alone, with no key, when auth is injector or device)",
        ),
    }
    check_oauth(v, model);
    check_input_modalities(v, model);

    if let Some(body) = &model.extra_body {
        let size = crate::digest::canonical_json(&serde_json::Value::Object(body.clone())).len();
        if size > aap_api::MAX_EXTRA_BODY_BYTES {
            v.add(
                format!("{me} spec.model.extraBody"),
                format!(
                    "{size} bytes of JSON: at most {} (it is one environment variable of the pod)",
                    aap_api::MAX_EXTRA_BODY_BYTES
                ),
            );
        }
        for key in contract::MODEL_EXTRA_BODY_OWNED {
            if body.contains_key(key) {
                v.add(
                    format!("{me} spec.model.extraBody.{key}"),
                    "the runtime owns this member of every request: extraBody may not set it",
                );
            }
        }
    }
    if let Some(window) = model.context_window
        && !(1..=MAX_CONTEXT_WINDOW).contains(&window)
    {
        v.add(
            format!("{me} spec.model.contextWindow"),
            format!("{window}: a number of tokens from 1 to {MAX_CONTEXT_WINDOW} (adam exits 78 on anything else), or leave it out"),
        );
    }
}

/// `model.oauth`, the sign-in of `model.auth: device` (adam-rs ADR 0058; the rules of `adam-service`'s `device_provider`,
/// *verified 2026-12-05*): needed by `device` and refused beside any other mode, an issuer that is `https` (or `http` on a
/// loopback address) with no user name or password in it, and a client and scope with no blank in them. None of it is a secret.
fn check_oauth(v: &mut Issues, model: &aap_api::Model) {
    let at = "AgentConfig spec.model";
    let device = model.auth == Some(aap_api::ModelAuth::Device);
    let Some(oauth) = &model.oauth else {
        if device {
            v.add(
                format!("{at}.oauth"),
                "model.auth is device, which needs the issuer and the public client to sign in to (model.oauth)",
            );
        }
        return;
    };
    if !device {
        v.add(
            format!("{at}.oauth"),
            "model.oauth goes with model.auth device: adam exits 78 on a sign-in beside any other mode",
        );
    }
    let issuer = oauth.issuer.trim();
    match parse_http_url(issuer, false) {
        Err(why) => v.add(
            format!("{at}.oauth.issuer"),
            format!("{:?}: {why}", shown_url(issuer)),
        ),
        Ok(_) if is_plain_http_remote(issuer) => v.add(
            format!("{at}.oauth.issuer"),
            format!(
                "{:?}: plain http is for a loopback address only (adam exits 78): use https",
                shown_url(issuer)
            ),
        ),
        Ok(_) => {}
    }
    if oauth.issuer.chars().count() > aap_api::MAX_OAUTH_URL as usize {
        v.add(
            format!("{at}.oauth.issuer"),
            format!("at most {} characters", aap_api::MAX_OAUTH_URL),
        );
    }
    let word = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_graphic());
    if !word(oauth.client_id.trim())
        || oauth.client_id.chars().count() > aap_api::MAX_OAUTH_WORD as usize
    {
        v.add(
            format!("{at}.oauth.clientId"),
            format!(
                "the public client's id: 1 to {} visible characters, no space",
                aap_api::MAX_OAUTH_WORD
            ),
        );
    }
    if let Some(scope) = &oauth.scope
        && (scope.trim().is_empty()
            || scope.chars().count() > aap_api::MAX_OAUTH_WORD as usize
            || !scope.trim().split(' ').all(word))
    {
        v.add(
            format!("{at}.oauth.scope"),
            format!("words of visible characters joined by single spaces, 1 to {} characters, or leave it out (adam asks for offline_access)", aap_api::MAX_OAUTH_WORD),
        );
    }
}

/// `model.inputModalities`: `text`, or `text` and `image`, each once (adam's `parse_modalities`).
fn check_input_modalities(v: &mut Issues, model: &aap_api::Model) {
    let Some(modalities) = &model.input_modalities else {
        return;
    };
    let at = "AgentConfig spec.model.inputModalities";
    if !modalities.contains(&aap_api::InputModality::Text) {
        v.add(
            at,
            "includes text: adam exits 78 on a model that cannot read text",
        );
    }
    let set: BTreeSet<_> = modalities.iter().collect();
    if set.len() != modalities.len() {
        v.add(at, "names a modality twice");
    }
}

/// `interfaces.a2a.push` and `interfaces.a2a.cardSigning` (adam-rs ADR 0030; the chart's `_validate.tpl` rules, *verified
/// 2026-12-05*): the webhooks' allow-list, the bounds, and a signing key that is a Secret key. An image that serves A2A itself
/// gets neither: the operator invents no variable for it.
fn check_a2a_server(v: &mut Issues, a2a: &aap_api::A2aInterface, own_image: bool) {
    let at = "AgentService spec.interfaces.a2a";
    if own_image && (a2a.push.is_some() || a2a.card_signing.is_some()) {
        v.add(
            format!("{at}.{}", if a2a.push.is_some() { "push" } else { "cardSigning" }),
            "an a2a image serves A2A itself and gets only the variables of its own config (spec.harness.a2a.env): the platform sets none of adam's",
        );
    }
    if !a2a.enabled && (a2a.push.is_some() || a2a.card_signing.is_some()) {
        v.add(
            format!("{at}.enabled"),
            "push and cardSigning settle how the A2A server behaves, and A2A is off",
        );
    }
    if let Some(push) = &a2a.push {
        if push.allowed_urls.is_empty() {
            v.add(
                format!("{at}.push.allowedUrls"),
                "an empty list is push off: leave `push` out, or name the webhooks a client may use",
            );
        }
        if push.allowed_urls.len() as u64 > aap_api::MAX_PUSH_URLS {
            v.add(
                format!("{at}.push.allowedUrls"),
                format!(
                    "{} entries: at most {} (a schema bound)",
                    push.allowed_urls.len(),
                    aap_api::MAX_PUSH_URLS
                ),
            );
        }
        let mut seen = BTreeSet::new();
        for (i, url) in push.allowed_urls.iter().enumerate() {
            let field = format!("{at}.push.allowedUrls[{i}]");
            let text = url.0.as_str();
            if text.trim().is_empty()
                || text
                    .chars()
                    .any(|c| c == ',' || c.is_whitespace() || c.is_control())
            {
                v.add(&field, "non-empty text with no comma or space: a URL prefix such as https://hooks.example.com/a2a/, or a host such as hooks.example.com");
            } else if text.chars().count() > aap_api::MAX_PUSH_URL_LEN {
                v.add(
                    &field,
                    format!("at most {} characters", aap_api::MAX_PUSH_URL_LEN),
                );
            } else if text.to_ascii_lowercase().starts_with("http://") {
                v.add(&field, "plain http is refused: push webhooks are https (http is for a loopback webhook in development, which the platform does not offer)");
            } else if !seen.insert(text.to_ascii_lowercase()) {
                v.add(&field, "is in the list twice");
            }
        }
        for (field, value, high) in [
            (
                "giveUpAfterSecs",
                push.give_up_after_secs,
                aap_api::MAX_PUSH_GIVE_UP_SECS,
            ),
            (
                "requestTimeoutSecs",
                push.request_timeout_secs.map(i64::from),
                i64::from(aap_api::MAX_PUSH_REQUEST_SECS),
            ),
        ] {
            if let Some(n) = value
                && !(1..=high).contains(&n)
            {
                v.add(
                    format!("{at}.push.{field}"),
                    format!("{n}: a whole number from 1 to {high} (adam exits 78 on anything else), or leave it out"),
                );
            }
        }
    }
    if let Some(signing) = &a2a.card_signing {
        secret_ref(
            v,
            &format!("{at}.cardSigning.privateKeySecretRef"),
            &signing.private_key_secret_ref,
        );
        if let Some(id) = &signing.key_id
            && (id.is_empty()
                || id.chars().count() > aap_api::MAX_CARD_SIGNING_TEXT as usize
                || !id.chars().all(|c| c.is_ascii_graphic()))
        {
            v.add(
                format!("{at}.cardSigning.keyId"),
                format!("1 to {} visible characters, no space, or leave it out (the key's thumbprint is used)", aap_api::MAX_CARD_SIGNING_TEXT),
            );
        }
        if let Some(jku) = &signing.jku {
            let ok = jku.chars().count() <= aap_api::MAX_CARD_SIGNING_TEXT as usize
                && jku.to_ascii_lowercase().starts_with("https://")
                && parse_http_url(jku, false).is_ok();
            if !ok {
                v.add(
                    format!("{at}.cardSigning.jku"),
                    format!("{:?}: an https URL with a host and no user name or password, at most {} characters, where clients fetch the key set", shown_url(jku), aap_api::MAX_CARD_SIGNING_TEXT),
                );
            }
        }
    }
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

fn check_folder(v: &mut Issues, folder: &aap_api::Folder) {
    let me = "AgentConfig";
    match (&folder.files, &folder.config_map_ref) {
        (Some(files), None) => {
            let mut size = 0usize;
            for (path, content) in files {
                size += path.len() + content.len();
                if !is_relative_file_path(path) {
                    v.add(
                        format!("{me} spec.harness.adam.agent.folder.files[{path}]"),
                        "not a relative path inside the folder (no leading `/`, no `.` or `..`, no empty segment)",
                    );
                }
            }
            if size > contract::FOLDER_LIMIT_BYTES {
                v.add(
                    format!("{me} spec.harness.adam.agent.folder.files"),
                    format!("{size} bytes: a ConfigMap holds 1 MiB, which is the folder's size limit in v0 (use configMapRef with a ConfigMap you manage, or a smaller folder)"),
                );
            }
            let has_instructions = files.keys().any(|p| {
                p == "instructions.md"
                    || p == "agent/instructions.md"
                    || (p.starts_with("agents/") && p.ends_with("/instructions.md"))
            });
            if !has_instructions {
                v.add(
                    format!("{me} spec.harness.adam.agent.folder.files"),
                    "no instructions.md: adam-agent finds an agent by its instructions (verified 2026-10-05, docs/authoring.md at 0391809, \"Discovery rules\")",
                );
            }
        }
        (None, Some(r)) => {
            if r.name.trim().is_empty() {
                v.add(
                    format!("{me} spec.harness.adam.agent.folder.configMapRef.name"),
                    "the name is empty",
                );
            }
        }
        _ => v.add(
            format!("{me} spec.harness.adam.agent.folder"),
            "exactly one of files and configMapRef",
        ),
    }
}

fn check_coder(v: &mut Issues, cfg: &AgentConfig, coder: &aap_api::Coder) {
    let me = "AgentConfig";
    let base = "spec.harness.adam.coder";

    let placement = plan::placement(cfg);
    if placement == "a2a-only" {
        v.add(
            format!("{me} {base}.workspacePlacement"),
            "a2a-only is refused: every tool of the coder needs a workspace. Use shared, affinity or isolated",
        );
    } else if !matches!(placement.as_str(), "" | "shared" | "affinity" | "isolated") {
        v.add(
            format!("{me} {base}.workspacePlacement"),
            format!("{placement:?}: one of shared, affinity or isolated (or empty for the single-worker default)"),
        );
    }
    let work = plan::work_volume(cfg);
    let persistent = work.map(|w| &w.source.persistent);
    match placement.as_str() {
        "shared" | "affinity" => match persistent {
            Some(p) if !p.per_replica => {}
            Some(_) => v.add(
                format!("{me} spec.environment.volumes[{}]", contract::WORK_VOLUME),
                format!("placement {placement} mounts one ReadWriteMany volume for every worker: the volume `work` needs perReplica: false"),
            ),
            None => v.add(
                format!("{me} spec.environment.volumes"),
                format!("placement {placement} needs a volume named `work`, one ReadWriteMany claim (perReplica: false), whose class supports ReadWriteMany"),
            ),
        },
        "isolated" => match persistent {
            Some(p) if p.per_replica => {}
            Some(_) => v.add(
                format!("{me} spec.environment.volumes[{}]", contract::WORK_VOLUME),
                "placement isolated gives every worker a volume of its own: the volume `work` needs perReplica: true",
            ),
            None => v.add(
                format!("{me} spec.environment.volumes"),
                "placement isolated needs a volume named `work` with perReplica: true",
            ),
        },
        _ => {}
    }

    for (field, ok, what) in [
        (
            "workers",
            coder.workers.is_none_or(|n| n >= 1),
            "at least 1",
        ),
        (
            "maxCheckCycles",
            coder.max_check_cycles.is_none_or(|n| n >= 0),
            "0 or more",
        ),
        (
            "checkTimeoutSecs",
            coder.check_timeout_secs.is_none_or(|n| n >= 1),
            "at least 1",
        ),
        (
            "workspaceSweepSecs",
            coder.workspace_sweep_secs.is_none_or(|n| n >= 1),
            "at least 1",
        ),
    ] {
        if !ok {
            v.add(format!("{me} {base}.{field}"), what);
        }
    }

    if let Some(url) = coder.github_api_url.as_deref()
        && let Err(why) = parse_http_url(url, false)
    {
        v.add(
            format!("{me} {base}.githubApiUrl"),
            format!("{:?}: {why}", shown_url(url)),
        );
    }
    if let Some(a) = &coder.git_author
        && (a.name.trim().is_empty() || a.email.trim().is_empty())
    {
        v.add(
            format!("{me} {base}.gitAuthor"),
            "name and email are both needed",
        );
    }
    for (field, list) in [
        ("allowedRepoHosts", &coder.allowed_repo_hosts),
        ("createRepoOwners", &coder.create_repo_owners),
    ] {
        for (i, item) in list.iter().enumerate() {
            if item.trim().is_empty() || item.contains(|c: char| c == ',' || c.is_whitespace()) {
                v.add(
                    format!("{me} {base}.{field}[{i}]"),
                    format!("{item:?}: a name with no comma or space (the variable is a list joined with commas)"),
                );
            }
        }
    }

    if let Some(asked) = &coder.run_pods {
        check_run_pods(v, cfg, asked);
    }

    // The references file (adam-rs `ADAM_REFERENCES_FILE`): one key of a ConfigMap or a Secret, mounted as a file named by the key, so the
    // key is a file name and the object a name. The content is adam's to refuse at start (exit 78), and is never read here.
    if let Some(references) = &coder.references {
        check_references(v, &format!("{me} {base}.references"), references);
    }

    let github = &coder.github;
    match (&github.app, &github.token) {
        (Some(app), None) => {
            if app.id.trim().is_empty() {
                v.add(
                    format!("{me} {base}.github.app.id"),
                    "the App's id is empty",
                );
            }
            match (&app.owners, app.installation_id) {
                (Some(owners), None) => {
                    let names: Vec<&str> = owners.iter().map(|o| o.trim()).collect();
                    if names.is_empty()
                        || names.iter().any(|o| o.is_empty() || o.contains([',', ' ']))
                    {
                        v.add(
                            format!("{me} {base}.github.app.owners"),
                            "names with no comma or space, and at least one",
                        );
                    }
                    if names.contains(&"*") && names.len() > 1 {
                        v.add(
                            format!("{me} {base}.github.app.owners"),
                            "`*` (every account the App is installed on) is refused beside other names",
                        );
                    }
                }
                (None, Some(id)) => {
                    if id < 1 {
                        v.add(
                            format!("{me} {base}.github.app.installationId"),
                            "a positive integer",
                        );
                    }
                }
                _ => v.add(
                    format!("{me} {base}.github.app"),
                    "exactly one of installationId and owners",
                ),
            }
            secret_ref(
                v,
                &format!("{me} {base}.github.app.privateKeySecretRef"),
                &app.private_key_secret_ref,
            );
        }
        (None, Some(token)) => secret_ref(
            v,
            &format!("{me} {base}.github.token.secretRef"),
            &token.secret_ref,
        ),
        _ => v.add(
            format!("{me} {base}.github"),
            "exactly one of app and token",
        ),
    }
}

/// The rules of `coder.runPods` that need the config alone (the deployment's side is `check_run_pods_offered`).
fn check_run_pods(v: &mut Issues, cfg: &AgentConfig, asked: &aap_api::RunPods) {
    let me = "AgentConfig";
    let at = "spec.harness.adam.coder.runPods";
    if !is_dns_label(&asked.size_class) {
        v.add(
            format!("{me} {at}.sizeClass"),
            format!(
                "{:?} is not the name of a class (lower case letters, digits and -, at most 63 characters)",
                asked.size_class
            ),
        );
    }
    // The run pod mounts the coder's work volume, whole, at the same path (the coder replaces that mount by the
    // run's own directory), and the guard allows its claim and no other.
    if plan::work_volume(cfg).is_none() {
        v.add(
            format!("{me} spec.environment.volumes"),
            format!(
                "run pods mount the coder's work volume, and there is none: add a volume named `{}` (the chart's `workspace`)",
                contract::WORK_VOLUME
            ),
        );
    }
    for name in cfg.spec.extra_env.keys() {
        if contract::run_pods::SET.contains(&name.as_str()) {
            v.add(
                format!("{me} spec.extraEnv.{name}"),
                "the operator sets this variable itself when run pods are on (runPods)",
            );
        }
    }
    if cfg
        .spec
        .extra_env
        .get("DEVCONTAINER_RUNTIME")
        .is_some_and(|r| r.trim().eq_ignore_ascii_case("podman"))
    {
        v.add(
            format!("{me} spec.extraEnv.DEVCONTAINER_RUNTIME"),
            "podman: the commands of a run run in a pod of their own or in the repository's devcontainer, not both, and the coder refuses to start (exit 78) with RUN_ENVIRONMENT=kubernetes and DEVCONTAINER_RUNTIME=podman",
        );
    }
    // The volumes and directories the operator makes the coder pod of a coder with run pods from: the template, the
    // account's credentials and the git sandbox's socket and `/tmp` (a user volume of those names would be a second volume of the
    // same name in the pod; one mounted over them would hide them). Of the person's volumes the sandbox mounts only the
    // work volume, beside its own `/tmp`, so only that one may not overlap `/tmp`.
    use contract::run_pods as rp;
    for vol in &cfg.spec.environment.volumes {
        if [
            rp::TEMPLATE_VOLUME,
            rp::ACCOUNT_VOLUME,
            rp::git_sandbox::SOCKET_VOLUME,
            rp::git_sandbox::TMP_VOLUME,
        ]
        .contains(&vol.name.as_str())
        {
            v.add(
                format!("{me} spec.environment.volumes[{}]", vol.name),
                "the operator uses this volume name itself when run pods are on",
            );
        }
        if is_mount_path(&vol.mount_path) {
            let sandbox_tmp =
                (vol.name == contract::WORK_VOLUME).then_some(rp::git_sandbox::TMP_DIR);
            for dir in [
                rp::TEMPLATE_DIR,
                rp::ACCOUNT_DIR,
                rp::git_sandbox::SOCKET_DIR,
            ]
            .into_iter()
            .chain(sandbox_tmp)
            {
                if paths_overlap(&vol.mount_path, dir) {
                    v.add(
                        format!("{me} spec.environment.volumes[{}].mountPath", vol.name),
                        format!(
                            "overlaps {dir}, which the operator mounts itself when run pods are on"
                        ),
                    );
                }
            }
        }
    }
}

fn check_tools(v: &mut Issues, cfg: &AgentConfig, origins: &Origins) {
    let me = "AgentConfig";
    let tools = &cfg.spec.tools;

    if let Some(g) = &tools.github_mcp {
        if !(1..=65535).contains(&g.port) {
            v.add(
                format!("{me} spec.tools.githubMcp.port"),
                format!("{}: a port number, 1 to 65535", g.port),
            );
        }
        if g.host
            .as_deref()
            .is_some_and(|h| h.contains(char::is_whitespace))
        {
            v.add(
                format!("{me} spec.tools.githubMcp.host"),
                "a host name, with no space",
            );
        }
    }

    for (id, server) in &tools.mcp_servers {
        let at = format!("{me} spec.tools.mcpServers[{id}]");
        // The URL and the headers of a server that came from a ToolProvider are the provider's: an issue
        // about them is about `ToolProvider websearch spec.mcp.url`, which is what a person has to edit.
        let origin = origins.servers.get(id);
        let content = origin.map_or_else(
            || at.clone(),
            |o| format!("ToolProvider {} spec.mcp", o.provider),
        );
        // The model sees the tools of a server as `<id>__<tool>`: adam-rs refuses a file with a server
        // that has another kind of name (`is_adam_server_name`), at every start.
        if !is_adam_server_name(id) {
            v.add(
                &at,
                "the server's name is letters, digits, `-` and `_`, at most 64 characters, with no `__` and not ending in `_`: the model sees its tools as <name>__<tool>, and adam-rs refuses the file of a server named otherwise (the pod would restart for ever)",
            );
        }
        // `when` (adam-rs ADR 0066): the server's name becomes its group's name, and adam refuses a `when` server whose
        // name is not one (it never renames, because a rename would change the names of its tools).
        if let Some(when) = &server.when {
            let when_at = match origin {
                Some(o) if o.when_is_providers => format!("{content}.when"),
                _ => format!("{at}.when"),
            };
            check_when(v, &when_at, when);
            if !is_adam_group_name(id) {
                v.add(
                    &when_at,
                    format!("the server's name becomes its group's name, so a server with a `when` is named with lower-case letters and digits, single `_` between them, and at most 40 characters; {id:?} is not: rename the server in spec.tools.mcpServers (its tools are then named <name>__<tool>)"),
                );
            }
        }
        match (&server.provider_ref, &server.url) {
            // A reference `materialize` could not read: it said so. Here it only has to name something.
            (Some(r), None) => {
                if !server.headers.is_empty() {
                    v.add(
                        format!("{at}.headers"),
                        "providerRef is exclusive with url and headers",
                    );
                }
                let name_at = format!("{at}.providerRef.name");
                if r.name.trim().is_empty() {
                    v.add(&name_at, "the name is empty");
                } else if let Some(issue) = name_issue(&name_at, &r.name) {
                    v.0.push(issue);
                }
            }
            (Some(_), Some(_)) => v.add(&at, "providerRef is exclusive with url and headers"),
            (None, None) => v.add(&at, "needs a url, or a providerRef"),
            (None, Some(url)) => {
                let url_at = if origin.is_some() {
                    format!("{content}.url")
                } else {
                    format!("{at}.url")
                };
                if check_mcp_url(v, &url_at, url)
                    && is_plain_http_remote(url)
                    && !tools.allow_insecure_http
                {
                    v.add(
                        &url_at,
                        "a plain http:// URL to another machine: adam refuses such a server at startup unless tools.allowInsecureHttp of the AgentConfig is true (knowing that it covers every MCP server of the agent and the endpoints a sender announces, and that the bearer crosses the network in the clear); or use https",
                    );
                }
            }
        }
        for (name, header) in &server.headers {
            check_header(v, &format!("{content}.headers[{name}]"), name, header);
        }
        // The allow-list of a provider (`mcp.tools`) becomes the server's `tools` in the file, and adam
        // refuses a file with an entry it cannot name for the model (exit 78): so is the entry.
        if let Some(o) = origin {
            for (i, tool) in o.tools.iter().enumerate() {
                if !is_adam_tool_name(id, tool) {
                    v.add(
                        format!("ToolProvider {} spec.mcp.tools[{i}]", o.provider),
                        format!("{tool:?} cannot be named {id}__{tool} for the model: adam-rs takes letters, digits, `-` and `_`, not starting with `_`, and at most 64 characters with the server's name ({id:?} here, the name the config gives the server) and `__`"),
                    );
                }
            }
        }
    }

    // A header variable is named by its Secret key, so the key must be a variable name, must not be
    // one the operator sets, and must not want two different Secrets. This is the rule for the
    // headers of every server of the agent, a provider's and an inline one's alike: the variable is
    // one per agent.
    for (var, wanted) in plan::header_vars(tools) {
        let at = format!("{me} spec.tools.mcpServers (header Secret key {var:?})");
        if !is_env_name(var) {
            v.add(
                &at,
                "the variable that carries a header's secret is named by the Secret key, so the key must be a variable name ([A-Za-z_][A-Za-z0-9_]*)",
            );
        } else if env::OPERATOR_SET.contains(&var) {
            v.add(&at, "this is a variable the operator sets for the agent itself: use another key in the Secret");
        }
        if wanted.len() > 1 {
            v.add(
                &at,
                format!(
                    "two headers want the variable {var} from different Secrets ({}): one variable carries one value. They are {}",
                    wanted.iter().map(|r| r.name.as_str()).collect::<Vec<_>>().join(", "),
                    header_users(tools, origins, var).join(", ")
                ),
            );
        }
    }
}

/// Who wants the variable `var`: `ToolProvider websearch header Authorization (Secret s)`, or the same
/// for a server of the config.
fn header_users(tools: &Tools, origins: &Origins, var: &str) -> Vec<String> {
    let mut users = Vec::new();
    for (id, server) in &tools.mcp_servers {
        for (header, h) in &server.headers {
            if h.secret_ref.key == var {
                let owner = origins.servers.get(id).map_or_else(
                    || format!("mcpServers[{id}]"),
                    |o| format!("ToolProvider {}", o.provider),
                );
                users.push(format!(
                    "{owner} header {header} (Secret {})",
                    h.secret_ref.name
                ));
            }
        }
    }
    users
}

/// An image reference: not empty and with no space in it.
fn check_image_ref(v: &mut Issues, at: &str, image: &str) {
    if image.is_empty() || image.contains(char::is_whitespace) {
        v.add(at, "an image reference with no space");
    }
}

/// The pod's resources, for either harness: a quantity the API server would refuse is reported here, with
/// the field's name.
fn check_resources(v: &mut Issues, cfg: &AgentConfig) {
    let (_, problems) = convert::resources(cfg.spec.environment.resources.as_ref());
    for (field, message) in problems {
        v.add(format!("AgentConfig {field}"), message);
    }
}

fn check_environment(v: &mut Issues, cfg: &AgentConfig) {
    let me = "AgentConfig";
    let e = &cfg.spec.environment;
    match &e.image {
        // The operator's default, or an issue `materialize` already raised: either way not this rule's.
        None => {}
        Some(image) => check_image_ref(
            v,
            &format!("{me} spec.environment.image.ref"),
            &image.reference,
        ),
    }
    check_resources(v, cfg);

    if let Some(cache) = &e.cache
        && !is_dns_subdomain(&cache.existing_claim)
    {
        v.add(
            format!("{me} spec.environment.cache.existingClaim"),
            "the name of a PersistentVolumeClaim: lower-case letters, digits, `-` and `.`, at most 253 characters",
        );
    }
    let cache_on = e.cache.is_some();
    let mut names = BTreeSet::new();
    let mut mounts: Vec<&str> = Vec::new();
    for vol in &e.volumes {
        let at = format!("{me} spec.environment.volumes[{}]", vol.name);
        if !is_dns_label(&vol.name) {
            v.add(
                &at,
                "a volume's name is a DNS label: a claim is named after it",
            );
        } else if contract::RESERVED_VOLUMES.contains(&vol.name.as_str())
            || (cache_on && vol.name == contract::CACHE_VOLUME)
        {
            v.add(&at, "the operator uses this volume name itself");
        }
        if !names.insert(vol.name.as_str()) {
            v.add(&at, "two volumes have this name");
        }
        if vol.scope != VolumeScope::Agent {
            v.add(
                format!("{at}.scope"),
                "v0 uses `agent`: run and project scopes are not built",
            );
        }
        if !is_mount_path(&vol.mount_path) {
            v.add(
                format!("{at}.mountPath"),
                "an absolute path with no empty, `.` or `..` segment",
            );
        } else {
            let cache_dir = cache_on.then_some(contract::CACHE_DIR);
            for reserved in contract::RESERVED_MOUNTS.iter().copied().chain(cache_dir) {
                if paths_overlap(&vol.mount_path, reserved) {
                    v.add(
                        format!("{at}.mountPath"),
                        format!("overlaps {reserved}, which the operator mounts itself"),
                    );
                }
            }
            for other in &mounts {
                if paths_overlap(&vol.mount_path, other) {
                    v.add(
                        format!("{at}.mountPath"),
                        format!("overlaps the mount {other} of another volume"),
                    );
                }
            }
            mounts.push(&vol.mount_path);
        }
        if !is_size(&vol.source.persistent.size.0) {
            v.add(
                format!("{at}.source.persistent.size"),
                format!(
                    "{:?} is not a size such as 20Gi",
                    vol.source.persistent.size.0
                ),
            );
        }
    }
    for tok in &e.audience_tokens {
        let at = format!("{me} spec.environment.audienceTokens[{}]", tok.name);
        if !is_dns_label(&tok.name) {
            v.add(&at, "a token's name is a DNS label");
        } else if contract::RESERVED_VOLUMES.contains(&tok.name.as_str()) {
            v.add(&at, "the operator uses this volume name itself");
        }
        if !names.insert(tok.name.as_str()) {
            v.add(&at, "two volumes or tokens have this name");
        }
        if tok.audience.is_empty()
            || tok.audience.trim() != tok.audience
            || tok.audience.len() > 256
        {
            v.add(
                format!("{at}.audience"),
                "an audience with no white space at its ends, at most 256 bytes",
            );
        }
        if !(aap_ports::AUDIENCE_TOKEN_MIN_SECS..=aap_ports::AUDIENCE_TOKEN_MAX_SECS)
            .contains(&tok.expiration_seconds)
        {
            v.add(
                format!("{at}.expirationSeconds"),
                format!("600 to 86400, got {}", tok.expiration_seconds),
            );
        }
        if !is_mount_path(&tok.mount_path) {
            v.add(
                format!("{at}.mountPath"),
                "an absolute path with no empty, `.` or `..` segment",
            );
        } else {
            let cache_dir = cache_on.then_some(contract::CACHE_DIR);
            for reserved in contract::RESERVED_MOUNTS.iter().copied().chain(cache_dir) {
                if paths_overlap(&tok.mount_path, reserved) {
                    v.add(
                        format!("{at}.mountPath"),
                        format!("overlaps {reserved}, which the operator mounts itself"),
                    );
                }
            }
            for other in &mounts {
                if paths_overlap(&tok.mount_path, other) {
                    v.add(
                        format!("{at}.mountPath"),
                        format!("overlaps the mount {other} of another volume"),
                    );
                }
            }
            mounts.push(&tok.mount_path);
        }
    }
}
