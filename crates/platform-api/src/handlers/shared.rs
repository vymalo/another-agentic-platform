//! `/v1/models` and `/v1/tool-servers`: the objects many agents name (AD-029). One code path for the two kinds; a form says
//! how it differs.

use aap_api::{
    AccessPolicy, AgentEnvironment, AgentRoute, ModelEndpoint, SecurityProfile, ToolProvider,
    ToolUniverse,
};
use aap_forms::{
    AgentRouteForm, EnvironmentForm, FormError, FormTarget, Loaded, ModelEndpointForm, OfferedKeys,
    PolicyForm, Representation, SecurityProfileForm, SharedChange, ToolServerForm,
    ToolUniverseForm, dependents_after, validate_environment, validate_model, validate_policy,
    validate_route, validate_security_profile, validate_tool_server, validate_tool_universe,
};
use aap_ports::{AgentObjects, Authenticator, SharedDraft, SharedKind, Stored};
use axum::Extension;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;

use super::{Name, St, Surroundings, json, with_etag, with_location};
use crate::authz::Caller;
use crate::body::{self, MAX_BODY_BYTES};
use crate::etag::{self, Condition};
use crate::problem::Problem;
use crate::view::{self, SharedDetail};

/// What differs between a model endpoint and a tool server.
pub(crate) trait SharedForm: DeserializeOwned + Serialize + Send + Sync + 'static {
    /// The typed object the form validates into.
    type Object: Send;
    /// The kind, in the words of the port.
    const KIND: SharedKind;
    /// What it is called in a sentence.
    const WHAT: &'static str;
    /// The member of a list answer.
    const LIST: &'static str;
    /// The route's collection, for `Location`.
    const COLLECTION: &'static str;

    /// Whether a write puts an agent where others can reach it, so the caller must also be able to read agents.
    const EXPOSES_AN_AGENT: bool = false;

    fn name(&self) -> &str;
    fn names_a_secret(&self) -> bool;
    /// `universes` are the stored `ToolUniverse`s, read only for that kind.
    fn validate(
        &self,
        namespace: &str,
        offered: &OfferedKeys,
        universes: &[Stored],
    ) -> Result<Self::Object, Vec<FormError>>;
    fn draft(&self) -> SharedDraft;
    /// What the operator's rules for the agents that name the object are asked about. `None` for a kind no agent names (a
    /// route): the write is then judged on the object alone.
    fn change(object: &Self::Object) -> Option<SharedChange<'_>>;
    fn load(stored: &Stored) -> Loaded<Self>;
    fn target() -> FormTarget<'static>;
}

impl SharedForm for ModelEndpointForm {
    type Object = ModelEndpoint;
    const KIND: SharedKind = SharedKind::Model;
    const WHAT: &'static str = "model";
    const LIST: &'static str = "models";
    const COLLECTION: &'static str = "/v1/models";

    fn name(&self) -> &str {
        &self.name
    }
    fn names_a_secret(&self) -> bool {
        !self.secret_picks().is_empty()
    }
    fn validate(
        &self,
        namespace: &str,
        offered: &OfferedKeys,
        _universes: &[Stored],
    ) -> Result<Self::Object, Vec<FormError>> {
        validate_model(self, namespace, offered)
    }
    fn draft(&self) -> SharedDraft {
        ModelEndpointForm::draft(self)
    }
    fn change(object: &Self::Object) -> Option<SharedChange<'_>> {
        Some(SharedChange::Model(object))
    }
    fn load(stored: &Stored) -> Loaded<Self> {
        ModelEndpointForm::load(stored)
    }
    fn target() -> FormTarget<'static> {
        FormTarget::Model
    }
}

impl SharedForm for ToolServerForm {
    type Object = ToolProvider;
    const KIND: SharedKind = SharedKind::ToolServer;
    const WHAT: &'static str = "tool server";
    const LIST: &'static str = "toolServers";
    const COLLECTION: &'static str = "/v1/tool-servers";

    fn name(&self) -> &str {
        &self.name
    }
    fn names_a_secret(&self) -> bool {
        !self.secret_picks().is_empty()
    }
    fn validate(
        &self,
        namespace: &str,
        offered: &OfferedKeys,
        _universes: &[Stored],
    ) -> Result<Self::Object, Vec<FormError>> {
        validate_tool_server(self, namespace, offered)
    }
    fn draft(&self) -> SharedDraft {
        ToolServerForm::draft(self)
    }
    fn change(object: &Self::Object) -> Option<SharedChange<'_>> {
        Some(SharedChange::ToolServer(object))
    }
    fn load(stored: &Stored) -> Loaded<Self> {
        ToolServerForm::load(stored)
    }
    fn target() -> FormTarget<'static> {
        FormTarget::ToolServer
    }
}

impl SharedForm for EnvironmentForm {
    type Object = AgentEnvironment;
    const KIND: SharedKind = SharedKind::Environment;
    const WHAT: &'static str = "environment";
    const LIST: &'static str = "environments";
    const COLLECTION: &'static str = "/v1/environments";

    fn name(&self) -> &str {
        &self.name
    }
    /// No form of this kind holds a secret.
    fn names_a_secret(&self) -> bool {
        false
    }
    fn validate(
        &self,
        namespace: &str,
        _offered: &OfferedKeys,
        _universes: &[Stored],
    ) -> Result<Self::Object, Vec<FormError>> {
        validate_environment(self, namespace)
    }
    fn draft(&self) -> SharedDraft {
        EnvironmentForm::draft(self)
    }
    fn change(object: &Self::Object) -> Option<SharedChange<'_>> {
        Some(SharedChange::Environment(object))
    }
    fn load(stored: &Stored) -> Loaded<Self> {
        EnvironmentForm::load(stored)
    }
    fn target() -> FormTarget<'static> {
        FormTarget::Environment
    }
}

impl SharedForm for SecurityProfileForm {
    type Object = SecurityProfile;
    const KIND: SharedKind = SharedKind::SecurityProfile;
    const WHAT: &'static str = "security profile";
    const LIST: &'static str = "securityProfiles";
    const COLLECTION: &'static str = "/v1/security-profiles";

    fn name(&self) -> &str {
        &self.name
    }
    /// No form of this kind holds a secret.
    fn names_a_secret(&self) -> bool {
        false
    }
    fn validate(
        &self,
        namespace: &str,
        _offered: &OfferedKeys,
        _universes: &[Stored],
    ) -> Result<Self::Object, Vec<FormError>> {
        validate_security_profile(self, namespace)
    }
    fn draft(&self) -> SharedDraft {
        SecurityProfileForm::draft(self)
    }
    fn change(object: &Self::Object) -> Option<SharedChange<'_>> {
        Some(SharedChange::SecurityProfile(object))
    }
    fn load(stored: &Stored) -> Loaded<Self> {
        SecurityProfileForm::load(stored)
    }
    fn target() -> FormTarget<'static> {
        FormTarget::SecurityProfile
    }
}

impl SharedForm for ToolUniverseForm {
    type Object = ToolUniverse;
    const KIND: SharedKind = SharedKind::ToolUniverse;
    const WHAT: &'static str = "tool universe";
    const LIST: &'static str = "toolUniverses";
    const COLLECTION: &'static str = "/v1/tool-universes";

    fn name(&self) -> &str {
        &self.name
    }
    /// No form of this kind holds a secret.
    fn names_a_secret(&self) -> bool {
        false
    }
    fn validate(
        &self,
        namespace: &str,
        _offered: &OfferedKeys,
        universes: &[Stored],
    ) -> Result<Self::Object, Vec<FormError>> {
        validate_tool_universe(self, namespace, universes)
    }
    fn draft(&self) -> SharedDraft {
        ToolUniverseForm::draft(self)
    }
    fn change(object: &Self::Object) -> Option<SharedChange<'_>> {
        Some(SharedChange::ToolUniverse(object))
    }
    fn load(stored: &Stored) -> Loaded<Self> {
        ToolUniverseForm::load(stored)
    }
    fn target() -> FormTarget<'static> {
        FormTarget::ToolUniverse
    }
}

impl SharedForm for PolicyForm {
    type Object = AccessPolicy;
    const KIND: SharedKind = SharedKind::Policy;
    const WHAT: &'static str = "policy";
    const LIST: &'static str = "policies";
    const COLLECTION: &'static str = "/v1/policies";

    fn name(&self) -> &str {
        &self.name
    }
    /// No form of this kind holds a secret.
    fn names_a_secret(&self) -> bool {
        false
    }
    fn validate(
        &self,
        namespace: &str,
        _offered: &OfferedKeys,
        _universes: &[Stored],
    ) -> Result<Self::Object, Vec<FormError>> {
        validate_policy(self, namespace)
    }
    fn draft(&self) -> SharedDraft {
        PolicyForm::draft(self)
    }
    fn change(object: &Self::Object) -> Option<SharedChange<'_>> {
        Some(SharedChange::Policy(object))
    }
    fn load(stored: &Stored) -> Loaded<Self> {
        PolicyForm::load(stored)
    }
    fn target() -> FormTarget<'static> {
        FormTarget::Policy
    }
}

impl SharedForm for AgentRouteForm {
    type Object = AgentRoute;
    const KIND: SharedKind = SharedKind::Route;
    const WHAT: &'static str = "route";
    const LIST: &'static str = "routes";
    const COLLECTION: &'static str = "/v1/routes";
    /// A route exposes an agent: the caller must be able to read it (AD-090).
    const EXPOSES_AN_AGENT: bool = true;

    fn name(&self) -> &str {
        &self.name
    }
    /// No form of this kind holds a secret: `tlsSecret` is a name.
    fn names_a_secret(&self) -> bool {
        false
    }
    fn validate(
        &self,
        namespace: &str,
        _offered: &OfferedKeys,
        _universes: &[Stored],
    ) -> Result<Self::Object, Vec<FormError>> {
        validate_route(self, namespace)
    }
    fn draft(&self) -> SharedDraft {
        AgentRouteForm::draft(self)
    }
    fn change(_object: &Self::Object) -> Option<SharedChange<'_>> {
        None
    }
    fn load(stored: &Stored) -> Loaded<Self> {
        AgentRouteForm::load(stored)
    }
    fn target() -> FormTarget<'static> {
        FormTarget::Route
    }
}

/// The answer for one object. A person who may not read agents is told how many use it and no name: not in `usedBy`,
/// not in the operator's status, not in a condition's message (the same rule as the errors that name agents).
fn detail<F: SharedForm>(
    stored: &Stored,
    used_by: Vec<String>,
    names_allowed: bool,
) -> SharedDetail<F> {
    let Loaded {
        managed_by,
        representation,
    } = F::load(stored);
    SharedDetail {
        name: stored.name.clone(),
        title: view::title_of(stored),
        managed_by,
        deleting: stored.deleting,
        used_by_count: used_by.len(),
        used_by: if names_allowed { used_by } else { Vec::new() },
        status: view::shared_status_of(stored).map(|status| {
            if names_allowed {
                status
            } else {
                view::without_agent_names(status)
            }
        }),
        representation,
    }
}

/// An answer of the port to a read: it names no agent.
fn from_port(error: &aap_ports::ObjectsError) -> Problem {
    Problem::from_objects(error, None)
}

/// `GET /v1/models` and `GET /v1/tool-servers`: every object, with the agents that use it.
pub(crate) async fn list<F, O, A>(state: St<O, A>) -> Result<Response, Problem>
where
    F: SharedForm,
    O: AgentObjects + 'static,
    A: Authenticator + 'static,
{
    let state = state.0;
    let (objects, agents) = futures::try_join!(
        state.objects.list_shared(F::KIND),
        state.objects.list_agents()
    )
    .map_err(|e| from_port(&e))?;
    let mut users = view::users(&agents, F::KIND, &objects);
    let items: Vec<SharedDetail<F>> = objects
        .iter()
        .map(|o| detail::<F>(o, users.remove(&o.name).unwrap_or_default(), true))
        .collect();
    Ok(json(StatusCode::OK, &json!({ F::LIST: items })))
}

/// `GET /v1/models/{name}` and `GET /v1/tool-servers/{name}`.
pub(crate) async fn get<F, O, A>(state: St<O, A>, Name(name): Name) -> Result<Response, Problem>
where
    F: SharedForm,
    O: AgentObjects + 'static,
    A: Authenticator + 'static,
{
    let state = state.0;
    let (object, agents) = futures::try_join!(
        state.objects.get_shared(F::KIND, &name),
        state.objects.list_agents()
    )
    .map_err(|e| from_port(&e))?;
    let object = object.ok_or_else(|| Problem::not_found(F::WHAT, &name))?;
    let used_by = view::users_of(&agents, F::KIND, &name);
    Ok(with_etag(
        json(StatusCode::OK, &detail::<F>(&object, used_by, true)),
        &object.etag(),
    ))
}

/// `PUT`: create (`If-None-Match: *`) or replace (`If-Match`).
pub(crate) async fn put<F, O, A>(
    state: St<O, A>,
    Extension(caller): Extension<Caller>,
    Name(name): Name,
    request: Request,
) -> Result<Response, Problem>
where
    F: SharedForm,
    O: AgentObjects + 'static,
    A: Authenticator + 'static,
{
    let state = state.0;
    let (parts, request_body) = request.into_parts();
    let headers = parts.headers;

    body::require_json(&headers)?;
    let condition = etag::for_put(&headers)?;
    let form: F = body::json(&headers, request_body, MAX_BODY_BYTES).await?;
    if form.names_a_secret() {
        caller.require_secrets_pick()?;
    }
    // Like a secret key, an agent named in a write is named by the body: a route puts it where others can reach it, so the caller
    // must be able to read it. The table of routes holds the one permission the route needs; this is the second, as for a secret.
    if F::EXPOSES_AN_AGENT {
        caller.require_agents_read()?;
    }
    if form.name() != name {
        return Err(Problem::validation(&[FormError {
            field: "name".to_owned(),
            message: "is the name in the path: a name is fixed after the create".to_owned(),
        }]));
    }

    if let Condition::Matches(tag) = &condition {
        let current = state
            .objects
            .get_shared(F::KIND, &name)
            .await
            .map_err(|e| from_port(&e))?
            .ok_or_else(|| Problem::not_found(F::WHAT, &name))?;
        if let Some(refusal) = view::refusal_of_shared(&current) {
            return Err(from_port(&refusal));
        }
        if &current.etag() != tag {
            return Err(from_port(&aap_ports::ObjectsError::PreconditionFailed));
        }
        // An object with a member no form says would lose it in a save from a form: it is edited as YAML.
        if let Representation::YamlOnly(reasons) = F::load(&current).representation {
            return Err(Problem::yaml_only(&reasons));
        }
    }

    let around = Surroundings::read(&state).await?;
    // The universes a tool universe builds on, and those that build on it: read for that kind only.
    let universes = if F::KIND == SharedKind::ToolUniverse {
        state
            .objects
            .list_shared(SharedKind::ToolUniverse)
            .await
            .map_err(|e| from_port(&e))?
    } else {
        Vec::new()
    };
    let object = form
        .validate(state.namespace(), &around.offered, &universes)
        .map_err(|errors| Problem::validation(&errors))?;

    // The shared write is the one that can break other people's agents: ask the operator's rules about each agent that
    // names the object, before and after (`dependents_after`, which leaves out an agent that does not name it), and refuse
    // a change they cannot survive. GitOps's agents count. A create changes nothing that exists: if the name is taken the
    // port answers `already-exists`, and no agent is asked.
    let created = matches!(condition, Condition::DoesNotExist);
    let agents = state
        .objects
        .list_agents()
        .await
        .map_err(|e| from_port(&e))?;
    if let (false, Some(change)) = (created, F::change(&object)) {
        // The reusable kinds an agent can name are read here and not in every write: only this check asks for them.
        let (environments, profiles, tool_universes, policies) = futures::try_join!(
            state.objects.list_shared(SharedKind::Environment),
            state.objects.list_shared(SharedKind::SecurityProfile),
            state.objects.list_shared(SharedKind::ToolUniverse),
            state.objects.list_shared(SharedKind::Policy),
        )
        .map_err(|e| from_port(&e))?;
        let referents =
            around
                .referents()
                .with_reusable(&environments, &profiles, &tool_universes, &policies);
        let mut broken = Vec::new();
        let mut errors = Vec::new();
        for agent in &agents {
            let found = dependents_after(change, std::slice::from_ref(agent), &referents);
            if !found.is_empty() {
                broken.push(agent.name().to_owned());
                errors.extend(found);
            }
        }
        broken.sort();
        broken.dedup();
        if !broken.is_empty() {
            return Err(
                Problem::breaks_agents(broken, &errors).showing_agents(caller.sees_agents())
            );
        }
    }

    let stored = state
        .objects
        .put_shared(F::KIND, &form.draft(), &condition.precondition())
        .await
        .map_err(|e| {
            Problem::from_objects(&e, Some(F::target())).showing_agents(caller.sees_agents())
        })?;

    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    let used_by = view::users_of(&agents, F::KIND, &name);
    let detail = detail::<F>(&stored, used_by, caller.sees_agents());
    let response = with_etag(json(status, &detail), &stored.etag());
    Ok(if created {
        with_location(response, &format!("{}/{}", F::COLLECTION, stored.name))
    } else {
        response
    })
}

/// `DELETE`: refused (`409`, with the agents) while an agent names the object.
pub(crate) async fn delete<F, O, A>(
    state: St<O, A>,
    Extension(caller): Extension<Caller>,
    Name(name): Name,
    request: Request,
) -> Result<Response, Problem>
where
    F: SharedForm,
    O: AgentObjects + 'static,
    A: Authenticator + 'static,
{
    let tag = etag::for_delete(request.headers())?;
    state
        .0
        .objects
        .delete_shared(F::KIND, &name, &tag)
        .await
        .map_err(|e| from_port(&e).showing_agents(caller.sees_agents()))?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
