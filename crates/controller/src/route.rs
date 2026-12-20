//! The status controller of `AgentRoute` (AD-090): judge a route, ask its provider to make it real, and write what
//! happened as the conditions `Accepted` and `Programmed`.
//!
//! One pass per route. It reads the agent from the services' cache and writes nothing but the route's status and what the
//! **provider** makes (an `Ingress` and, beside the agent's own policy, a `NetworkPolicy`): the agent's workload, its
//! policy and its digest are not touched, so adding a route rolls no pod.
//!
//! A route is `Accepted=False` when:
//!
//! * its `providerRef` names no provider of the operator's file (`UnknownProvider`);
//! * its agent is not in the namespace (`AgentNotFound`);
//! * its agent serves no A2A, or has no bearer token (`AgentNotServing`): a route must not suggest the agent can be reached;
//! * the provider refuses it: a hostname another route of the namespace holds (`HostnameClaimed`), or a public route the
//!   provider does not allow (`PublicNotAllowed`).
//!
//! Only a provider of the file runs: with no `routes.providers` the operator does not watch routes at all.
//!
//! # What triggers a pass
//!
//! The route, a change of the agent it names (a generation change of the `AgentService`), and a timer ([`ROUTE_RESYNC`]),
//! because a signal is never the truth: the agent's own policy may appear or go without the route changing, and a hostname
//! another route held may be freed.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use aap_api::{
    AgentRoute, AgentRouteStatus, AgentService, route_condition, route_reason, route_state_reason,
};
use aap_ports::{RouteError, RouteId, RouteProvider, RouteRefusal, RouteSpec, RouteState};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::Condition;
use kube::api::{Patch, PatchParams};
use kube::runtime::controller::Action;
use kube::runtime::reflector::{ObjectRef, Store};
use kube::{Api, Resource, ResourceExt};
use serde_json::json;

use crate::context::{Clock, FIELD_MANAGER, Retries, failed, system_clock};
use crate::error::Error;
use crate::metrics::{Metrics, name};
use crate::pass::bounded;
use crate::shared::condition;
use aap_trace::{Step, step};

/// The controller's name in the metrics.
const CONTROLLER: &str = "agentroute";

/// How often a route is looked at with nothing having signalled.
pub const ROUTE_RESYNC: Duration = Duration::from_secs(300);

/// The providers of the operator's file, by the name a route's `providerRef` gives.
#[derive(Clone, Default)]
pub struct RouteProviders(BTreeMap<String, Arc<dyn RouteProvider>>);

impl RouteProviders {
    /// No provider.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add the provider `name` (a key of `routes.providers`).
    #[must_use]
    pub fn with(mut self, name: impl Into<String>, provider: Arc<dyn RouteProvider>) -> Self {
        self.0.insert(name.into(), provider);
        self
    }

    /// Whether no provider is named: the operator then runs no route controller.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The names, sorted.
    pub fn names(&self) -> Vec<&str> {
        self.0.keys().map(String::as_str).collect()
    }

    fn get(&self, name: &str) -> Option<&Arc<dyn RouteProvider>> {
        self.0.get(name)
    }
}

/// What the route controller needs: the API, the providers and the cache of the services.
pub struct RouteContext {
    pub(crate) client: kube::Client,
    pub(crate) metrics: Arc<Metrics>,
    pub(crate) clock: Clock,
    pub(crate) retries: Retries,
    pub(crate) pass_timeout: Duration,
    pub(crate) tracer: aap_trace::Tracer,
    pub(crate) providers: RouteProviders,
    pub(crate) services: Store<AgentService>,
}

impl RouteContext {
    /// A context with the real clock and the default limit on a pass.
    pub fn new(
        client: kube::Client,
        metrics: Arc<Metrics>,
        providers: RouteProviders,
        services: Store<AgentService>,
    ) -> Self {
        Self {
            client,
            metrics,
            clock: system_clock(),
            retries: Retries::default(),
            pass_timeout: crate::options::PASS_TIMEOUT,
            tracer: aap_trace::Tracer::off(),
            providers,
            services,
        }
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

/// What the pass decided about the route.
enum Verdict {
    /// The provider made the route real, or (the `none` provider) judged it and exposes nothing.
    Accepted { exposed: bool },
    /// Refused: the reason, the message, and whether the provider still serves an earlier spec of the route.
    Refused {
        reason: &'static str,
        message: String,
        still_served: bool,
    },
}

/// The names of the routes of `namespace` that name the agent `agent`, sorted: `AgentService.status.routes`.
pub(crate) fn routes_naming(
    routes: &Store<AgentRoute>,
    namespace: &str,
    agent: &str,
) -> Vec<String> {
    let mut names: Vec<String> = routes
        .state()
        .iter()
        .filter(|r| r.namespace().as_deref() == Some(namespace) && r.spec.agent_ref.name == agent)
        .map(|r| r.name_any())
        .collect();
    names.sort();
    names.truncate(aap_api::MAX_STATUS_ROUTES);
    names
}

/// The routes to look at again when `service` changes: those that name it.
pub(crate) fn routes_of_service(
    routes: &Store<AgentRoute>,
    service: &AgentService,
) -> Vec<ObjectRef<AgentRoute>> {
    let (ns, name) = (service.namespace(), service.name_any());
    routes
        .state()
        .iter()
        .filter(|r| r.namespace() == ns && r.spec.agent_ref.name == name)
        .map(|r| ObjectRef::from_obj(&**r))
        .collect()
}

/// The services to look at again when `route` changes or goes: the one it names, and those that list it in
/// `status.routes` (a route that moved to another agent is still listed by the one it left).
pub(crate) fn services_of_route(
    services: &Store<AgentService>,
    route: &AgentRoute,
) -> Vec<ObjectRef<AgentService>> {
    let ns = route.namespace();
    let Some(ns_name) = ns.as_deref() else {
        return Vec::new();
    };
    let name = route.name_any();
    let mut out = vec![ObjectRef::<AgentService>::new(&route.spec.agent_ref.name).within(ns_name)];
    out.extend(
        services
            .state()
            .iter()
            .filter(|s| {
                s.namespace() == ns
                    && s.status
                        .as_ref()
                        .is_some_and(|st| st.routes.contains(&name))
            })
            .map(|s| ObjectRef::from_obj(&**s)),
    );
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.dedup_by(|a, b| a.name == b.name);
    out
}

/// What a route asks of a provider, from the route and its agent.
fn spec_of(route: &AgentRoute, namespace: &str) -> RouteSpec {
    RouteSpec {
        id: RouteId::new(namespace, route.name_any()),
        agent: route.spec.agent_ref.name.clone(),
        hostnames: route.spec.hostnames.clone(),
        public: route.spec.visibility.public,
        tls_secret: route.spec.tls_secret_ref.as_ref().map(|r| r.name.clone()),
    }
}

/// An agent that serves A2A with a bearer: the only kind a route may expose.
fn serves(service: &AgentService) -> bool {
    let a2a = &service.spec.interfaces.a2a;
    a2a.enabled && a2a.bearer_tokens_secret_ref.is_some()
}

async fn judge(route: &AgentRoute, namespace: &str, ctx: &RouteContext) -> Result<Verdict, Error> {
    let refuse = |reason, message: String| Verdict::Refused {
        reason,
        message,
        still_served: false,
    };
    let provider_name = &route.spec.provider_ref.name;
    let Some(provider) = ctx.providers.get(provider_name) else {
        return Ok(refuse(
            route_reason::UNKNOWN_PROVIDER,
            format!(
                "the operator's file has no route provider named {provider_name} (routes.providers); it has: {}",
                ctx.providers.names().join(", ")
            ),
        ));
    };
    let agent = &route.spec.agent_ref.name;
    let Some(service) = ctx
        .services
        .get(&ObjectRef::<AgentService>::new(agent).within(namespace))
    else {
        return Ok(refuse(
            route_reason::AGENT_NOT_FOUND,
            format!("no AgentService named {agent} in this namespace"),
        ));
    };
    if !serves(&service) {
        return Ok(refuse(
            route_reason::AGENT_NOT_SERVING,
            format!(
                "the agent {agent} does not serve A2A with a bearer token (interfaces.a2a.enabled and bearerTokensSecretRef)"
            ),
        ));
    }
    let spec = spec_of(route, namespace);
    let state = provider.ensure(&spec).await;
    match state {
        Ok(RouteState::Programmed) => Ok(Verdict::Accepted { exposed: true }),
        Ok(RouteState::NotExposed) => Ok(Verdict::Accepted { exposed: false }),
        Ok(RouteState::Refused(refusal)) => {
            let still_served = matches!(
                provider.state(&spec.id).await,
                Ok(Some(RouteState::Programmed))
            );
            let reason = match &refusal {
                RouteRefusal::HostnameClaimed { .. } => route_reason::HOSTNAME_CLAIMED,
                RouteRefusal::PublicNotAllowed => route_reason::PUBLIC_NOT_ALLOWED,
                // `RouteRefusal` is non-exhaustive: a refusal this controller does not know is still a refusal.
                _ => route_reason::INVALID,
            };
            Ok(Verdict::Refused {
                reason,
                message: refusal.to_string(),
                still_served,
            })
        }
        // `RouteState` is non-exhaustive: a state this controller does not know is not programmed.
        Ok(_) => Ok(Verdict::Accepted { exposed: false }),
        Err(RouteError::Invalid(why)) => Ok(refuse(route_reason::INVALID, why)),
        Err(e) => Err(Error::Route(e)),
    }
}

/// The conditions a verdict gives.
fn conditions(
    verdict: &Verdict,
    generation: Option<i64>,
    previous: &[Condition],
    now: &k8s_openapi::apimachinery::pkg::apis::meta::v1::Time,
) -> Vec<Condition> {
    let mk = |type_, status, reason, message: String| {
        condition(previous, type_, status, reason, message, generation, now)
    };
    match verdict {
        Verdict::Accepted { exposed: true } => vec![
            mk(
                route_condition::ACCEPTED,
                "True",
                route_state_reason::ACCEPTED,
                "the route passed every check".to_owned(),
            ),
            mk(
                route_condition::PROGRAMMED,
                "True",
                route_state_reason::PROGRAMMED,
                "the provider made the hostnames reach the agent".to_owned(),
            ),
        ],
        Verdict::Accepted { exposed: false } => vec![
            mk(
                route_condition::ACCEPTED,
                "True",
                route_state_reason::ACCEPTED,
                "the route passed every check".to_owned(),
            ),
            mk(
                route_condition::PROGRAMMED,
                "False",
                route_state_reason::NOT_EXPOSED,
                "the provider is `none`: it exposes nothing".to_owned(),
            ),
        ],
        Verdict::Refused {
            reason,
            message,
            still_served,
        } => vec![
            mk(route_condition::ACCEPTED, "False", reason, message.clone()),
            if *still_served {
                mk(
                    route_condition::PROGRAMMED,
                    "True",
                    route_state_reason::PROGRAMMED,
                    "this spec was refused and changed nothing: the provider still serves the last one it accepted"
                        .to_owned(),
                )
            } else {
                mk(
                    route_condition::PROGRAMMED,
                    "False",
                    route_state_reason::NOT_ACCEPTED,
                    "the route was not accepted: nothing was made for this spec".to_owned(),
                )
            },
        ],
    }
}

async fn pass(route: &AgentRoute, ctx: &RouteContext) -> Result<Action, Error> {
    let (Some(ns), name_of) = (route.namespace(), route.name_any()) else {
        return Err(Error::Malformed("an AgentRoute has no namespace"));
    };
    if ctx.services.wait_until_ready().await.is_err() {
        return Err(Error::Malformed(
            "the cache of the services stopped before it listed the cluster",
        ));
    }
    let previous = route.status.clone().unwrap_or_default();
    let verdict = judge(route, &ns, ctx).await?;
    let status = AgentRouteStatus {
        observed_generation: route.meta().generation,
        conditions: conditions(
            &verdict,
            route.meta().generation,
            &previous.conditions,
            &(ctx.clock)(),
        ),
    };
    if route.status.as_ref() != Some(&status) {
        let api: Api<AgentRoute> = Api::namespaced(ctx.client.clone(), &ns);
        let body = json!({
            "apiVersion": AgentRoute::api_version(&()),
            "kind": AgentRoute::kind(&()),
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
                kind: CONTROLLER,
                name: name_of.clone(),
            },
            other => Error::from(other),
        })?;
        ctx.metrics
            .inc(name::STATUS_PATCHES, &[("controller", CONTROLLER)]);
    }
    ctx.retries.succeeded(&format!("{ns}/{name_of}"));
    ctx.metrics.inc(
        name::RECONCILES,
        &[("controller", CONTROLLER), ("result", "ok")],
    );
    Ok(Action::requeue(ROUTE_RESYNC))
}

/// One pass over an `AgentRoute`.
///
/// # Errors
///
/// The provider could not be reached, or the status could not be written.
pub async fn reconcile_route(
    route: Arc<AgentRoute>,
    ctx: Arc<RouteContext>,
) -> Result<Action, Error> {
    let key = format!(
        "{}/{}",
        route.namespace().unwrap_or_default(),
        route.name_any()
    );
    bounded(
        CONTROLLER,
        &key,
        ctx.pass_timeout,
        &ctx.metrics,
        &ctx.tracer,
        pass(&route, &ctx),
    )
    .await
}

/// The error policy of [`reconcile_route`].
pub fn route_error_policy(route: Arc<AgentRoute>, err: &Error, ctx: Arc<RouteContext>) -> Action {
    let key = format!(
        "{}/{}",
        route.namespace().unwrap_or_default(),
        route.name_any()
    );
    failed(CONTROLLER, &key, &ctx.retries, &ctx.metrics, err)
}
