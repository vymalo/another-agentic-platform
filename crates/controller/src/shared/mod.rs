//! The status of the shared kinds, `ModelEndpoint` and `ToolProvider` (K2, §60a): who uses the object, whether it is valid
//! on its own, and whether the agents that use it are `Ready`.
//!
//! Two controllers, one per kind, and one pass each ([`reconcile_endpoint`], [`reconcile_provider`]): judge the object with
//! [`validate_endpoint`] or [`validate_provider`], find its users in the caches of the configs and the services, and write
//! a [`SharedStatus`] **only when it differs from the one the object has**. A pass reads nothing from the API server and
//! writes at most one status; the operator gains `patch` on `modelendpoints/status` and `toolproviders/status` and nothing
//! wider (still no Secret).
//!
//! # Users
//!
//! The users of an object are the `AgentService`s of its own namespace that run a config that names it, by the same two hops
//! as [`services_of_endpoint`](crate::services_of_endpoint). The caches are the controllers' **own reflectors** of
//! `AgentConfig` and `AgentService`, one pair for both controllers (`Operator::run` makes them), because a trigger mapped from
//! a second watcher of the same kind could reach the pass before the cache it reads has the change, and the status would
//! be one event behind until the next timer. Their cost is those two watches and caches, beside the services controller's.
//!
//! # What triggers a pass
//!
//! The object; a changed or deleted config or service, mapped to the objects its config names **and** to those whose
//! `status.usedBy` already lists that service, so a config that stops naming an endpoint, or a service that moves to another
//! config, updates the endpoint it left; and a timer ([`RESYNC`]), because a signal is never the truth (a user beyond the
//! 64 listed is found by the timer when it leaves).

mod access_policy;
mod endpoint;
mod environment;
mod provider;
mod security_profile;
mod tool_universe;

pub use endpoint::{endpoint_error_policy, reconcile_endpoint};
pub use provider::{provider_error_policy, reconcile_provider};

use std::sync::Arc;
use std::time::Duration;

use aap_api::{
    AgentConfig, AgentService, MAX_USED_BY, ProbeStatus, ServiceState, SharedStatus, ToolUniverse,
    condition_type, reason,
};
use aap_domain::ConfigIssue;
use aap_tool_probe::{ProbeOutcome, ProbeReason};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{Condition, Time};
use kube::api::{Patch, PatchParams};
use kube::runtime::controller::Action;
use kube::runtime::reflector::{ObjectRef, Store};
use kube::{Api, Resource, ResourceExt};
use serde_json::json;

use crate::context::{Clock, FIELD_MANAGER, Retries, failed, system_clock};
use crate::error::Error;
use crate::metrics::{Metrics, name};
use crate::options::Probe;
use crate::pass::bounded;
use aap_trace::{Step, step};

/// How often an object is looked at with nothing having signalled.
pub const RESYNC: Duration = Duration::from_secs(600);

/// How many names of agents that are not ready a message holds.
const NAMED_NOT_READY: usize = 5;

/// What the two shared reconcilers need: the API, the counters and the caches of the configs and the services.
pub struct SharedContext {
    pub(crate) client: kube::Client,
    pub(crate) metrics: Arc<Metrics>,
    pub(crate) clock: Clock,
    pub(crate) retries: Retries,
    pub(crate) pass_timeout: Duration,
    pub(crate) configs: Store<AgentConfig>,
    pub(crate) services: Store<AgentService>,
    pub(crate) tracer: aap_trace::Tracer,
    pub(crate) probe: Probe,
    /// The cache of the `ToolUniverse`s, for the users of one: a universe's users are those of the universes that extend it.
    pub(crate) universes: Option<Store<ToolUniverse>>,
}

impl SharedContext {
    /// A context with the real clock and the default limit on a pass. The caches are read, never written, here.
    pub fn new(
        client: kube::Client,
        metrics: Arc<Metrics>,
        configs: Store<AgentConfig>,
        services: Store<AgentService>,
    ) -> Self {
        Self {
            client,
            metrics,
            clock: system_clock(),
            retries: Retries::default(),
            pass_timeout: crate::options::PASS_TIMEOUT,
            configs,
            services,
            tracer: aap_trace::Tracer::off(),
            probe: Probe::default(),
            universes: None,
        }
    }

    /// Read the users of a `ToolUniverse` through the universes that extend it, from this cache.
    #[must_use]
    pub fn with_universes(mut self, universes: Store<ToolUniverse>) -> Self {
        self.universes = Some(universes);
        self
    }

    /// Probe the MCP servers of `ToolProvider`s with `probe` (K3b, AD-053). Off by default: no request is made and the
    /// status has no `Reachable` condition.
    #[must_use]
    pub fn with_probe(mut self, probe: Probe) -> Self {
        self.probe = probe;
        self
    }

    /// Make a span of every pass with `tracer` (K5). Off by default.
    #[must_use]
    pub fn with_tracer(mut self, tracer: aap_trace::Tracer) -> Self {
        self.tracer = tracer;
        self
    }

    /// Cut a pass short after `limit`.
    #[must_use]
    pub fn with_pass_timeout(mut self, limit: Duration) -> Self {
        self.pass_timeout = limit;
        self
    }

    /// Take the time from `clock`.
    #[must_use]
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }
}

/// What the two kinds have in common for a pass.
pub(crate) trait Shared:
    Resource<DynamicType = (), Scope = kube::core::NamespaceResourceScope>
    + Clone
    + serde::de::DeserializeOwned
    + serde::Serialize
    + std::fmt::Debug
    + Send
    + Sync
    + 'static
{
    const CONTROLLER: &'static str;
    /// Whether an edit of a `ToolUniverse` can change this kind's own status ([`woken_by_universe`](Self::woken_by_universe)).
    const WOKEN_BY_UNIVERSES: bool = false;
    /// Whether an edit of a `ToolProvider` can change this kind's own status ([`woken_by_provider`](Self::woken_by_provider)).
    const WOKEN_BY_PROVIDERS: bool = false;
    fn judge(&self) -> Result<(), Vec<ConfigIssue>>;
    fn users(&self, ctx: &SharedContext) -> Vec<Arc<AgentService>>;
    fn current(&self) -> Option<&SharedStatus>;
    /// The objects of this kind a `service` names itself, and not through its config. Most kinds are named through the
    /// config only, and take the default: none.
    fn named_by_service(_service: &AgentService) -> Vec<ObjectRef<Self>> {
        Vec::new()
    }
    /// What the object says of itself beyond its own fields (`ToolUniverse`: its `extends` chain and its `include` names), read
    /// from the cluster. `accepted` is the verdict of [`judge`](Self::judge). Most kinds say nothing, and take the default.
    fn resolve(
        &self,
        _ctx: &SharedContext,
        _accepted: bool,
    ) -> impl std::future::Future<Output = Result<Resolution, Error>> + Send {
        async { Ok(Resolution::default()) }
    }
    /// The objects of this kind whose status a change of `universe` can alter, besides its users' (`ToolUniverse`: itself and
    /// the universes that extend it).
    fn woken_by_universe(
        _universe: &ToolUniverse,
        _universes: &Store<ToolUniverse>,
    ) -> Vec<ObjectRef<Self>> {
        Vec::new()
    }
    /// The objects of this kind whose status a change or deletion of `provider` can alter (`ToolUniverse`: those whose servers
    /// name it, and those that extend them).
    fn woken_by_provider(
        _provider: &aap_api::ToolProvider,
        _universes: &Store<ToolUniverse>,
    ) -> Vec<ObjectRef<Self>> {
        Vec::new()
    }
    /// Probe the object's MCP server, if it has one and the deployment probes (K3b, AD-053). `accepted` is the verdict of
    /// [`judge`](Self::judge): an invalid object is not probed.
    fn probe(
        &self,
        ctx: &SharedContext,
        accepted: bool,
    ) -> impl std::future::Future<Output = Option<ProbeOutcome>> + Send;
}

/// What an object says of itself beyond its own fields: the faults of the objects it builds on, and what it asks for that does not
/// exist. Both are read from the cluster, so `judge` (a pure function of the object) cannot give them.
#[derive(Default)]
pub(crate) struct Resolution {
    /// Faults of the chain the object extends (a loop, a missing parent, over the limits). They make `Accepted` false.
    pub(crate) chain: Vec<ConfigIssue>,
    /// Per server, the `include` names its provider does not list. `None`: not judged (the object is not accepted, or says
    /// nothing of the kind); `Some` and empty: all resolve. Informs only; it never makes `Accepted` false.
    pub(crate) unknown: Option<std::collections::BTreeMap<String, Vec<String>>>,
}

/// The condition `type_`, keeping the time of the transition when the truth did not change.
pub(crate) fn condition(
    previous: &[Condition],
    type_: &str,
    status: &str,
    why: &str,
    message: String,
    generation: Option<i64>,
    now: &Time,
) -> Condition {
    let since = previous
        .iter()
        .find(|c| c.type_ == type_ && c.status == status)
        .map_or_else(|| now.clone(), |c| c.last_transition_time.clone());
    Condition {
        type_: type_.to_owned(),
        status: status.to_owned(),
        reason: why.to_owned(),
        message,
        observed_generation: generation,
        last_transition_time: since,
    }
}

/// The status an object should have: what the validation said, who uses it, and whether they are ready.
///
/// The message of `Accepted: False` is the issues, each with its field; **no message holds a value of the object**: the
/// issues quote a URL through `shown_url` (credentials cut) and the names of tools, headers and Secrets, never a Secret's
/// content, which the operator cannot read. A service is *ready* when its state is `Ready` or `Suspended` (healthy).
pub(crate) fn shared_status(
    verdict: &Result<(), Vec<ConfigIssue>>,
    generation: Option<i64>,
    users: &[Arc<AgentService>],
    previous: &[Condition],
    now: &Time,
    probe: Option<&ProbeOutcome>,
    resolution: &Resolution,
) -> SharedStatus {
    let mut names: Vec<String> = users.iter().map(|s| s.name_any()).collect();
    names.sort();
    names.dedup();
    let more = names.len().saturating_sub(MAX_USED_BY);
    names.truncate(MAX_USED_BY);

    let accepted = match verdict {
        Ok(()) if !resolution.chain.is_empty() => condition(
            previous,
            condition_type::ACCEPTED,
            "False",
            reason::BROKEN_CHAIN,
            join_issues(&resolution.chain),
            generation,
            now,
        ),
        Ok(()) => condition(
            previous,
            condition_type::ACCEPTED,
            "True",
            reason::VALID,
            "valid on its own; an agent that names it is validated again".to_owned(),
            generation,
            now,
        ),
        Err(issues) => condition(
            previous,
            condition_type::ACCEPTED,
            "False",
            reason::INVALID,
            join_issues(issues.iter().chain(&resolution.chain)),
            generation,
            now,
        ),
    };

    let total = names.len() + more;
    let in_use = if total == 0 {
        condition(
            previous,
            condition_type::IN_USE,
            "False",
            reason::UNREFERENCED,
            "no agent names it".to_owned(),
            generation,
            now,
        )
    } else {
        let tail = if more == 0 {
            String::new()
        } else {
            format!(" ({more} are not listed in usedBy)")
        };
        condition(
            previous,
            condition_type::IN_USE,
            "True",
            reason::REFERENCED,
            format!(
                "named by {total} agent{}{tail}",
                if total == 1 { "" } else { "s" }
            ),
            generation,
            now,
        )
    };

    let mut not_ready: Vec<String> = users
        .iter()
        .filter(|s| {
            !matches!(
                s.status.as_ref().and_then(|st| st.state),
                Some(ServiceState::Ready | ServiceState::Suspended)
            )
        })
        .map(|s| s.name_any())
        .collect();
    not_ready.sort();
    not_ready.dedup();
    let agents_ready = if users.is_empty() {
        condition(
            previous,
            condition_type::AGENTS_READY,
            "Unknown",
            reason::NO_AGENTS,
            "no agent names it, so there is none to be ready".to_owned(),
            generation,
            now,
        )
    } else if not_ready.is_empty() {
        condition(
            previous,
            condition_type::AGENTS_READY,
            "True",
            reason::ALL_READY,
            "every agent that names it is Ready or Suspended".to_owned(),
            generation,
            now,
        )
    } else {
        let shown = not_ready
            .iter()
            .take(NAMED_NOT_READY)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        let rest = not_ready.len().saturating_sub(NAMED_NOT_READY);
        let tail = if rest == 0 {
            String::new()
        } else {
            format!(" and {rest} more")
        };
        condition(
            previous,
            condition_type::AGENTS_READY,
            "False",
            reason::SOME_NOT_READY,
            format!("not Ready: {shown}{tail}"),
            generation,
            now,
        )
    };

    let mut conditions = vec![accepted, in_use, agents_ready];
    if let Some(unknown) = &resolution.unknown {
        let (status, why, message) = if unknown.is_empty() {
            (
                "True",
                reason::RESOLVED,
                "every include names a tool its provider lists (or there is no include)".to_owned(),
            )
        } else {
            (
                "False",
                reason::UNKNOWN_INCLUDE,
                format!(
                    "dropped, the provider does not list them: {}",
                    unknown
                        .iter()
                        .map(|(server, names)| format!("mcpServers.{server}: {}", names.join(", ")))
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
            )
        };
        conditions.push(condition(
            previous,
            condition_type::TOOLS_RESOLVED,
            status,
            why,
            message,
            generation,
            now,
        ));
    }
    let mut probe_status = None;
    if let Some(outcome) = probe {
        let (status, why, message) = match outcome.reason {
            ProbeReason::Probed => {
                let total = outcome.tools.len() + outcome.tools_more;
                let message = if outcome.incomplete {
                    format!("at least {total} tool{}", if total == 1 { "" } else { "s" })
                } else {
                    match total {
                        0 => "no tools".to_owned(),
                        1 => "1 tool".to_owned(),
                        n => format!("{n} tools"),
                    }
                };
                ("True", reason::PROBED, message)
            }
            ProbeReason::NeedsHeader => (
                "Unknown",
                reason::NEEDS_HEADER,
                "the server names a header, which the operator does not read (AD-024)".to_owned(),
            ),
            ProbeReason::Invalid => (
                "Unknown",
                reason::INVALID,
                "the object is invalid; nothing was probed".to_owned(),
            ),
            ProbeReason::Unreachable => (
                "False",
                reason::UNREACHABLE,
                "the server did not answer".to_owned(),
            ),
            ProbeReason::NotMcp => ("False", reason::NOT_MCP, "the answer is not MCP".to_owned()),
            ProbeReason::Timeout => (
                "False",
                reason::TIMEOUT,
                "the server did not answer within the deployment's deadline".to_owned(),
            ),
        };
        conditions.push(condition(
            previous,
            condition_type::REACHABLE,
            status,
            why,
            message,
            generation,
            now,
        ));
        if outcome.reason == ProbeReason::Probed {
            probe_status = Some(ProbeStatus {
                tools: outcome.tools.clone(),
                tools_more: i32::try_from(outcome.tools_more).unwrap_or(i32::MAX),
                incomplete: outcome.incomplete,
            });
        }
    }

    SharedStatus {
        observed_generation: generation,
        used_by: names,
        used_by_more: i32::try_from(more).unwrap_or(i32::MAX),
        conditions,
        probe: probe_status,
    }
}

fn join_issues<'a>(issues: impl IntoIterator<Item = &'a ConfigIssue>) -> String {
    issues
        .into_iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}

/// The pass: judge, find the users, write the status if it changed.
async fn pass<K: Shared>(object: &K, ctx: &SharedContext) -> Result<Action, Error> {
    let (Some(ns), name_of) = (object.namespace(), object.name_any()) else {
        return Err(Error::Malformed("a shared object has no namespace"));
    };
    // A cache that has not listed the cluster yet knows no user: a status written now would be wrong until the next
    // trigger. (Both caches are fed by the controller's own streams, which run while a pass waits.)
    if ctx.configs.wait_until_ready().await.is_err()
        || ctx.services.wait_until_ready().await.is_err()
    {
        return Err(Error::Malformed(
            "the caches of the configs and the services stopped before they listed the cluster",
        ));
    }
    let previous = object.current().cloned().unwrap_or_default();
    let verdict = object.judge();
    let resolution = object.resolve(ctx, verdict.is_ok()).await?;
    // A broken chain is `Accepted: False`: nothing is probed (`Accepted` is the judge of the object's own verdict only).
    let probe = object
        .probe(ctx, verdict.is_ok() && resolution.chain.is_empty())
        .await;
    // The probe's outcome as a series (ANR-1520): `Reachable` is a condition of the status, and a dashboard cannot
    // query a status. The label is `ProbeReason::as_str`, a closed set.
    if let Some(outcome) = probe.as_ref() {
        ctx.metrics.inc(
            name::TOOL_PROBE,
            &[
                ("controller", K::CONTROLLER),
                ("result", outcome.reason.as_str()),
            ],
        );
    }
    let status = shared_status(
        &verdict,
        object.meta().generation,
        &object.users(ctx),
        &previous.conditions,
        &(ctx.clock)(),
        probe.as_ref(),
        &resolution,
    );
    if object.current() != Some(&status) {
        let api: Api<K> = Api::namespaced(ctx.client.clone(), &ns);
        let body = json!({
            "apiVersion": K::api_version(&()),
            "kind": K::kind(&()),
            "metadata": { "name": name_of },
            "status": status,
        });
        step(
            Step::StatusPatch,
            api.patch_status(
                &name_of,
                &PatchParams::apply(FIELD_MANAGER).force(),
                &Patch::Apply(&body),
            ),
            crate::pass::kube_class_of,
        )
        .await
        .map_err(|e| match e {
            kube::Error::Api(status) if status.code == 404 => Error::StatusNotServed {
                kind: K::CONTROLLER,
                name: name_of.clone(),
            },
            other => Error::from(other),
        })?;
        ctx.metrics
            .inc(name::STATUS_PATCHES, &[("controller", K::CONTROLLER)]);
    }
    ctx.retries.succeeded(&format!("{ns}/{name_of}"));
    ctx.metrics.inc(
        name::RECONCILES,
        &[("controller", K::CONTROLLER), ("result", "ok")],
    );
    Ok(Action::requeue(RESYNC))
}

/// One pass over a shared object of any kind.
pub(crate) async fn reconcile_shared<K: Shared>(
    object: Arc<K>,
    ctx: Arc<SharedContext>,
) -> Result<Action, Error> {
    let key = format!(
        "{}/{}",
        object.namespace().unwrap_or_default(),
        object.name_any()
    );
    bounded(
        K::CONTROLLER,
        &key,
        ctx.pass_timeout,
        &ctx.metrics,
        &ctx.tracer,
        pass(&*object, &ctx),
    )
    .await
}

pub(crate) fn policy<K: Shared>(object: &K, err: &Error, ctx: &SharedContext) -> Action {
    let key = format!(
        "{}/{}",
        object.namespace().unwrap_or_default(),
        object.name_any()
    );
    failed(K::CONTROLLER, &key, &ctx.retries, &ctx.metrics, err)
}

/// The error policy of every shared kind.
pub(crate) fn shared_error_policy<K: Shared>(
    object: Arc<K>,
    err: &Error,
    ctx: Arc<SharedContext>,
) -> Action {
    policy(&*object, err, &ctx)
}

/// The objects of kind `K` a changed or deleted `config` concerns: those it names, and those that list as a user a
/// service that runs it (a config that stops naming an endpoint updates the endpoint it left).
pub(crate) fn touched_by_config<K: Shared>(
    config: &AgentConfig,
    services: &Store<AgentService>,
    shared: &Store<K>,
    named: impl Fn(&AgentConfig) -> Vec<ObjectRef<K>>,
) -> Vec<ObjectRef<K>> {
    let mut out = named(config);
    let (ns, name_of) = (config.namespace(), config.name_any());
    let running: Vec<String> = services
        .state()
        .iter()
        .filter(|s| s.namespace() == ns && s.spec.config_ref.name == name_of)
        .map(|s| s.name_any())
        .collect();
    out.extend(listing(shared, ns.as_deref(), &running));
    dedup(out)
}

/// The objects of kind `K` a changed or deleted `service` concerns: those its config names, and those that list it.
pub(crate) fn touched_by_service<K: Shared>(
    service: &AgentService,
    configs: &Store<AgentConfig>,
    shared: &Store<K>,
    named: impl Fn(&AgentConfig) -> Vec<ObjectRef<K>>,
) -> Vec<ObjectRef<K>> {
    let ns = service.namespace();
    let mut out = ns
        .as_deref()
        .and_then(|ns| {
            configs.get(&ObjectRef::<AgentConfig>::new(&service.spec.config_ref.name).within(ns))
        })
        .map(|c| named(&c))
        .unwrap_or_default();
    out.extend(K::named_by_service(service));
    out.extend(listing(shared, ns.as_deref(), &[service.name_any()]));
    dedup(out)
}

/// The objects of kind `K` a changed or deleted `universe` concerns: for each service that runs it (directly or through a
/// universe that extends it), those its config now names and those that still list it (a name the edit dropped).
pub(crate) fn touched_by_universe<K: Shared>(
    universe: &ToolUniverse,
    services: &Store<AgentService>,
    configs: &Store<AgentConfig>,
    universes: &Store<ToolUniverse>,
    shared: &Store<K>,
    named: impl Fn(&AgentConfig) -> Vec<ObjectRef<K>>,
) -> Vec<ObjectRef<K>> {
    let out = crate::watches::users_of_tool_universe(services, configs, Some(universes), universe)
        .iter()
        .flat_map(|service| touched_by_service(service, configs, shared, &named))
        .collect();
    dedup(out)
}

/// The objects of `namespace` whose `status.usedBy` lists any of `names`.
fn listing<K: Shared>(
    shared: &Store<K>,
    namespace: Option<&str>,
    names: &[String],
) -> Vec<ObjectRef<K>> {
    if names.is_empty() {
        return Vec::new();
    }
    shared
        .state()
        .iter()
        .filter(|o| o.namespace().as_deref() == namespace)
        .filter(|o| {
            o.current()
                .is_some_and(|s| s.used_by.iter().any(|u| names.contains(u)))
        })
        .map(|o| ObjectRef::from_obj(&**o))
        .collect()
}

fn dedup<K: Shared>(refs: Vec<ObjectRef<K>>) -> Vec<ObjectRef<K>> {
    let mut seen = std::collections::HashSet::new();
    refs.into_iter()
        .filter(|r| seen.insert(r.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use kube::runtime::reflector;
    use kube::runtime::watcher::Event;
    use serde_json::Value;

    use aap_api::{ModelEndpoint, ToolProvider};

    use super::*;
    use crate::watches::{
        endpoint_of_config, providers_of_config, providers_of_config_through_universes,
    };

    /// The four objects of the §60a example, as JSON, by kind.
    fn example(kind: &str) -> Value {
        serde_yaml::Deserializer::from_str(include_str!("../../../../examples/coder-me.yaml"))
            .map(|d| serde::Deserialize::deserialize(d).unwrap())
            .find(|v: &Value| v["kind"] == kind)
            .unwrap()
    }

    fn store<K>(objects: Vec<Value>) -> Store<K>
    where
        K: Resource<DynamicType = ()> + Clone + serde::de::DeserializeOwned + 'static,
    {
        let (store, mut writer) = reflector::store::<K>();
        writer.apply_watcher_event(&Event::Init);
        for o in objects {
            writer.apply_watcher_event(&Event::InitApply(serde_json::from_value(o).unwrap()));
        }
        writer.apply_watcher_event(&Event::InitDone);
        store
    }

    /// The endpoint, whose status already lists `coder-me` as its user.
    fn listing_endpoint() -> Value {
        let mut e = example("ModelEndpoint");
        e["status"] = json!({ "usedBy": ["coder-me"] });
        e
    }

    /// The config, with its model written inline: it no longer names the endpoint.
    fn inline_config() -> Value {
        let mut c = example("AgentConfig");
        c["spec"]["model"] = json!({
            "baseUrl": { "value": "https://models.example/v1" },
            "apiKeySecretRef": { "name": "agent-models", "key": "GATEWAY_API_KEY" },
            "model": "coding-model"
        });
        c
    }

    fn only(refs: Vec<ObjectRef<ModelEndpoint>>) -> Vec<String> {
        refs.into_iter().map(|r| r.name).collect()
    }

    /// A config that stops naming an endpoint reaches the endpoint it left through the status that lists its service,
    /// with no change of any service: the old `usedBy` is the only way back.
    #[test]
    fn touched_by_config_maps_a_config_edit_with_no_service_status_change() {
        let services = store::<AgentService>(vec![example("AgentService")]);
        let endpoints = store::<ModelEndpoint>(vec![listing_endpoint()]);
        let edited: AgentConfig = serde_json::from_value(inline_config()).unwrap();
        assert!(
            endpoint_of_config(&edited).is_empty(),
            "the edited config names no endpoint"
        );
        assert_eq!(
            only(touched_by_config(
                &edited,
                &services,
                &endpoints,
                endpoint_of_config
            )),
            ["gateway"]
        );

        // The unedited config names it, and the same object is not asked for twice.
        let named: AgentConfig = serde_json::from_value(example("AgentConfig")).unwrap();
        assert_eq!(
            only(touched_by_config(
                &named,
                &services,
                &endpoints,
                endpoint_of_config
            )),
            ["gateway"]
        );

        // Nothing lists the service (a fresh endpoint): an edit that names nothing reaches nobody.
        let fresh = store::<ModelEndpoint>(vec![example("ModelEndpoint")]);
        assert!(touched_by_config(&edited, &services, &fresh, endpoint_of_config).is_empty());

        // A config of another name is not the service's.
        let mut other = inline_config();
        other["metadata"]["name"] = json!("someone-elses");
        let other: AgentConfig = serde_json::from_value(other).unwrap();
        assert!(touched_by_config(&other, &services, &endpoints, endpoint_of_config).is_empty());
    }

    /// A service that is deleted, or moves to a config that names nothing, reaches the object that lists it, with its
    /// config gone from the cache.
    #[test]
    fn touched_by_service_reaches_the_object_that_lists_it() {
        let endpoints = store::<ModelEndpoint>(vec![listing_endpoint()]);
        let no_configs = store::<AgentConfig>(vec![]);
        let service: AgentService = serde_json::from_value(example("AgentService")).unwrap();
        assert_eq!(
            only(touched_by_service(
                &service,
                &no_configs,
                &endpoints,
                endpoint_of_config
            )),
            ["gateway"]
        );

        // With its config in the cache the endpoint it names is touched too, once.
        let configs = store::<AgentConfig>(vec![example("AgentConfig")]);
        assert_eq!(
            only(touched_by_service(
                &service,
                &configs,
                &endpoints,
                endpoint_of_config
            )),
            ["gateway"]
        );

        // A service the status does not list, whose config names nothing, reaches nothing; the providers answer alike.
        let mut stranger = example("AgentService");
        stranger["metadata"]["name"] = json!("stranger");
        stranger["spec"]["configRef"]["name"] = json!("nothing");
        let stranger: AgentService = serde_json::from_value(stranger).unwrap();
        assert!(
            touched_by_service(&stranger, &no_configs, &endpoints, endpoint_of_config).is_empty()
        );
        let providers = store::<ToolProvider>(vec![example("ToolProvider")]);
        assert!(
            touched_by_service(&stranger, &no_configs, &providers, providers_of_config).is_empty()
        );
    }

    /// A universe that changes reaches the providers its users' configs now name, and the ones that still list those users
    /// (a name the edit dropped), with no change of any service; one nobody runs reaches nobody.
    #[test]
    fn touched_by_universe_maps_a_universe_edit_to_the_providers_of_its_users() {
        let ns = "another-agentic-system";
        let universe = |name: &str, provider: &str| {
            json!({
                "apiVersion": "agents.vymalo.com/v1alpha1", "kind": "ToolUniverse",
                "metadata": {"name": name, "namespace": ns},
                "spec": {"mcpServers": {"s": {"providerRef": {"name": provider}}}},
            })
        };
        let mut config = example("AgentConfig");
        config["spec"]["tools"] = json!({});
        config["spec"]["toolUniverseRef"] = json!({ "name": "tools" });
        let configs = store::<AgentConfig>(vec![config]);
        let services = store::<AgentService>(vec![example("AgentService")]);
        // The edited universe now names `extra`; `websearch` still lists the service, and `unrelated` does not.
        let edited = universe("tools", "extra");
        let universes = store::<ToolUniverse>(vec![edited.clone(), universe("alone", "unrelated")]);
        let mut listing = example("ToolProvider");
        listing["status"] = json!({ "usedBy": ["coder-me"] });
        let mut extra = example("ToolProvider");
        extra["metadata"]["name"] = json!("extra");
        let mut unrelated = example("ToolProvider");
        unrelated["metadata"]["name"] = json!("unrelated");
        let providers = store::<ToolProvider>(vec![listing, extra, unrelated]);
        let named = providers_of_config_through_universes(universes.clone());
        let touched = |u: Value| {
            let u: ToolUniverse = serde_json::from_value(u).unwrap();
            let mut names: Vec<String> =
                touched_by_universe(&u, &services, &configs, &universes, &providers, &named)
                    .into_iter()
                    .map(|r| r.name)
                    .collect();
            names.sort();
            names
        };
        assert_eq!(touched(edited), ["extra", "websearch"]);
        assert!(touched(universe("alone", "unrelated")).is_empty());
    }
}
