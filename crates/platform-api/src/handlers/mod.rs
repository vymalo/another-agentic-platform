//! The handlers: one module per kind of object, and what they share.

pub(crate) mod agents;
pub(crate) mod misc;
pub(crate) mod revisions;
pub(crate) mod shared;

use std::sync::Arc;

use aap_ports::{AgentObjects, ETag};
use axum::extract::{FromRequestParts, Path};
use axum::http::header::{CONTENT_TYPE, LOCATION};
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Serialize;

use crate::etag;
use crate::problem::Problem;
use crate::state::ApiState;

/// The state, as the handlers get it.
pub(crate) type St<O, A> = axum::extract::State<Arc<ApiState<O, A>>>;

/// `status` and `value` as `application/json`.
pub(crate) fn json<T: Serialize>(status: StatusCode, value: &T) -> Response {
    match serde_json::to_vec(value) {
        Ok(body) => {
            let mut response = (status, body).into_response();
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            response
        }
        Err(error) => {
            tracing::error!(%error, "an answer could not be written as JSON");
            Problem::internal().into_response()
        }
    }
}

/// `response` with the `ETag` of `tag`.
pub(crate) fn with_etag(mut response: Response, tag: &ETag) -> Response {
    let (name, value) = etag::header(tag);
    response.headers_mut().insert(name, value);
    response
}

/// `response` with a `Location`, when the address is one.
pub(crate) fn with_location(mut response: Response, location: &str) -> Response {
    if let Ok(value) = HeaderValue::from_str(location) {
        response.headers_mut().insert(LOCATION, value);
    }
    response
}

/// The `{name}` of the path. A path that cannot be decoded is a problem, not axum's plain-text rejection.
pub(crate) struct Name(pub(crate) String);

impl<S: Send + Sync> FromRequestParts<S> for Name {
    type Rejection = Problem;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        use std::collections::HashMap;
        Path::<HashMap<String, String>>::from_request_parts(parts, state)
            .await
            .ok()
            .and_then(|Path(mut p)| p.remove("name"))
            .map(Self)
            .ok_or_else(|| Problem::invalid_request("the name in the path cannot be decoded"))
    }
}

/// The `{revision}` of a path under an agent's revisions.
pub(crate) struct Revision(pub(crate) String);

impl<S: Send + Sync> FromRequestParts<S> for Revision {
    type Rejection = Problem;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        use std::collections::HashMap;
        Path::<HashMap<String, String>>::from_request_parts(parts, state)
            .await
            .ok()
            .and_then(|Path(mut p)| p.remove("revision"))
            .map(Self)
            .ok_or_else(|| Problem::invalid_request("the revision in the path cannot be decoded"))
    }
}

/// The `{owner}` of an owner-scoped path.
pub(crate) struct Owner(pub(crate) String);

impl<S: Send + Sync> FromRequestParts<S> for Owner {
    type Rejection = Problem;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        use std::collections::HashMap;
        Path::<HashMap<String, String>>::from_request_parts(parts, state)
            .await
            .ok()
            .and_then(|Path(mut p)| p.remove("owner"))
            .map(Self)
            .ok_or_else(|| Problem::invalid_request("the owner in the path cannot be decoded"))
    }
}

/// What a write is validated against: the shared objects that exist, and the Secret keys that are offered.
pub(crate) struct Surroundings {
    pub(crate) models: Vec<aap_ports::Stored>,
    pub(crate) tool_servers: Vec<aap_ports::Stored>,
    pub(crate) offered: aap_forms::OfferedKeys,
    /// The size classes of run pods the operator has (the API's configuration), which a coder form may pick.
    pub(crate) run_pod_size_classes: Vec<String>,
    /// The ceiling of the access tier (the API's configuration, K1).
    pub(crate) max_access_tier: aap_api::AccessTierCap,
}

impl Surroundings {
    pub(crate) async fn read<O, A>(state: &ApiState<O, A>) -> Result<Self, Problem>
    where
        O: aap_ports::AgentObjects,
        A: aap_ports::Authenticator,
    {
        use aap_ports::SharedKind;
        let (models, tool_servers, offered) = futures::try_join!(
            state.objects.list_shared(SharedKind::Model),
            state.objects.list_shared(SharedKind::ToolServer),
            state.objects.offered_secrets(),
        )
        .map_err(|e| Problem::from_objects(&e, None))?;
        Ok(Self {
            models,
            tool_servers,
            offered: aap_forms::OfferedKeys::from_offered(&state.defaults.offer_label, &offered),
            run_pod_size_classes: state.defaults.run_pod_size_classes.clone(),
            max_access_tier: state.defaults.max_access_tier,
        })
    }

    /// The operator's rules need these to resolve an agent. The operator's default image is its own flag, which the API
    /// does not know: a stand-in (`aap-forms` says so).
    pub(crate) fn referents(&self) -> aap_forms::Referents {
        aap_forms::externals(
            &self.models,
            &self.tool_servers,
            None,
            &self.run_pod_size_classes,
        )
        .with_max_access_tier(self.max_access_tier)
    }

    /// [`referents`](Self::referents) and the reusable objects `form` names: each kind is listed only when the form
    /// names one of it, so an agent that names none is read and judged as before.
    pub(crate) async fn referents_of<O, A>(
        &self,
        state: &ApiState<O, A>,
        form: &aap_forms::AgentForm,
    ) -> Result<aap_forms::Referents, aap_ports::ObjectsError>
    where
        O: aap_ports::AgentObjects,
        A: aap_ports::Authenticator,
    {
        use aap_ports::SharedKind;
        let named = async |name: &Option<String>, kind| match name {
            Some(_) => state.objects.list_shared(kind).await,
            None => Ok(Vec::new()),
        };
        let (environments, profiles, universes, policies) = futures::try_join!(
            named(&form.environment, SharedKind::Environment),
            named(&form.security_profile, SharedKind::SecurityProfile),
            named(&form.tool_universe, SharedKind::ToolUniverse),
            named(&form.policy, SharedKind::Policy),
        )?;
        Ok(self
            .referents()
            .with_reusable(&environments, &profiles, &universes, &policies))
    }
}
