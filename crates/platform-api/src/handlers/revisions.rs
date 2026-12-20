//! `/v1/agents/{name}/revisions`: the snapshots the operator wrote of an agent's revisions (AD-088). **Read only**: the operator
//! writes a revision, and a person never does, so there is no `PUT` and no `DELETE`.

use aap_ports::{AgentObjects, Authenticator, ObjectsError};
use axum::http::StatusCode;
use axum::response::Response;
use serde_json::json;

use super::{Name, Revision, St, json};
use crate::problem::Problem;
use crate::view;

/// `GET /v1/agents/{name}/revisions`: a row per revision, newest first. A `404` for an agent that is not there, the same
/// problem as `GET /v1/agents/{name}`; none at all (an empty list) for an agent that has no revision.
pub(crate) async fn list<O, A>(state: St<O, A>, Name(name): Name) -> Result<Response, Problem>
where
    O: AgentObjects + 'static,
    A: Authenticator + 'static,
{
    let revisions = state
        .0
        .objects
        .list_revisions(&name)
        .await
        .map_err(|e| match e {
            ObjectsError::NotFound { .. } => Problem::not_found("agent", &name),
            other => Problem::from_objects(&other, None),
        })?;
    let rows: Vec<_> = revisions.iter().map(view::revision_summary).collect();
    Ok(json(StatusCode::OK, &json!({ "revisions": rows })))
}

/// `GET /v1/agents/{name}/revisions/{revision}`: one revision, its spec and its status. A `404` for a name that is no revision
/// of this agent, whoever's revision it is.
pub(crate) async fn get<O, A>(
    state: St<O, A>,
    Name(name): Name,
    Revision(revision): Revision,
) -> Result<Response, Problem>
where
    O: AgentObjects + 'static,
    A: Authenticator + 'static,
{
    let found = state
        .0
        .objects
        .get_revision(&name, &revision)
        .await
        .map_err(|e| Problem::from_objects(&e, None))?;
    let stored = found.ok_or_else(|| Problem::not_found("revision", &revision))?;
    Ok(json(StatusCode::OK, &view::revision_detail(&stored)))
}
