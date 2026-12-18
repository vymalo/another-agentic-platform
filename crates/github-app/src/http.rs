//! `/github-app`: the HTTP surface of the flow.
//!
//! | Route | Who | Does |
//! |---|---|---|
//! | `POST /github-app/manifest` | a person (bearer) | starts a flow: `{scope, kombi?, org?}` to `{manifest, postUrl, state}` |
//! | `GET /github-app/callback?code&state` | GitHub's redirect of the person's browser; the signed `state` says whom | converts, stores, records; `303` to the install page, with the App in the body |
//! | `GET /github-app/install-url?scope&kombi?` | a person (bearer) | the install link of their App |
//! | `GET /github-app/resolve?kombi?` | a person (bearer) | the App a Kombi of theirs acts as |
//! | `GET /github-app/resolve-for?person&kombi?` | the operator (bearer with `github-app:resolve`) | the same, for a named person |
//!
//! Every answer is `no-store` and none holds a secret.

use std::sync::Arc;

use aap_ports::Authenticator;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::json;

use crate::flow::{FlowError, GithubAppFlow};
use crate::ports::{AppRegistry, AppScope, SecretWriter};

struct Shared<S, R, A> {
    flow: GithubAppFlow<S, R>,
    auth: A,
}

type St<S, R, A> = State<Arc<Shared<S, R, A>>>;

/// The router of `/github-app/...`, to merge beside the Platform API's.
pub fn router<S, R, A>(flow: GithubAppFlow<S, R>, auth: A) -> Router
where
    S: SecretWriter + 'static,
    R: AppRegistry + 'static,
    A: Authenticator + 'static,
{
    Router::new()
        .route("/github-app/manifest", post(manifest::<S, R, A>))
        .route("/github-app/callback", get(callback::<S, R, A>))
        .route("/github-app/install-url", get(install_url::<S, R, A>))
        .route("/github-app/resolve", get(resolve::<S, R, A>))
        .route("/github-app/resolve-for", get(resolve_for::<S, R, A>))
        .with_state(Arc::new(Shared { flow, auth }))
}

fn reply(status: StatusCode, body: &serde_json::Value) -> Response {
    let mut response = (status, body.to_string()).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn problem(status: StatusCode, message: &str) -> Response {
    reply(status, &json!({"error": message}))
}

fn flow_problem(e: &FlowError) -> Response {
    let status = match e {
        FlowError::Invalid(_)
        | FlowError::BadState
        | FlowError::ExpiredState
        | FlowError::BadCode => StatusCode::BAD_REQUEST,
        FlowError::Refused(_) => StatusCode::BAD_GATEWAY,
        FlowError::GithubUnavailable | FlowError::Secrets(_) | FlowError::Registry(_) => {
            StatusCode::SERVICE_UNAVAILABLE
        }
    };
    problem(status, &e.to_string())
}

/// The person of the bearer token.
async fn person<S, R, A: Authenticator>(
    shared: &Shared<S, R, A>,
    headers: &HeaderMap,
) -> Result<String, Box<Response>> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    match shared.auth.authenticate(token).await {
        // As the Platform API writes `spec.account` (trimmed, lower-cased): the operator looks a person up by that.
        Ok(principal) => Ok(principal.subject().trim().to_lowercase()),
        Err(_) => Err(Box::new(problem(
            StatusCode::UNAUTHORIZED,
            "a valid bearer token is required",
        ))),
    }
}

fn query(raw: Option<&str>) -> Vec<(String, String)> {
    url::form_urlencoded::parse(raw.unwrap_or_default().as_bytes())
        .into_owned()
        .collect()
}

fn param<'a>(pairs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    pairs
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StartBody {
    scope: String,
    kombi: Option<String>,
    org: Option<String>,
}

async fn manifest<S, R, A>(State(shared): St<S, R, A>, headers: HeaderMap, body: Bytes) -> Response
where
    S: SecretWriter + 'static,
    R: AppRegistry + 'static,
    A: Authenticator + 'static,
{
    let person = match person(&shared, &headers).await {
        Ok(p) => p,
        Err(r) => return *r,
    };
    let Ok(body) = serde_json::from_slice::<StartBody>(&body) else {
        return problem(StatusCode::BAD_REQUEST, "the body is {scope, kombi?, org?}");
    };
    let scope = match AppScope::parse(&body.scope, body.kombi.as_deref()) {
        Ok(scope) => scope,
        Err(why) => return problem(StatusCode::BAD_REQUEST, &why),
    };
    match shared.flow.start(&person, scope, body.org.as_deref()) {
        Ok(start) => reply(
            StatusCode::OK,
            &json!({
                "manifest": start.manifest,
                "postUrl": start.post_url.as_str(),
                "state": start.state,
            }),
        ),
        Err(e) => flow_problem(&e),
    }
}

async fn callback<S, R, A>(State(shared): St<S, R, A>, RawQuery(raw): RawQuery) -> Response
where
    S: SecretWriter + 'static,
    R: AppRegistry + 'static,
    A: Authenticator + 'static,
{
    let pairs = query(raw.as_deref());
    let (Some(code), Some(state)) = (param(&pairs, "code"), param(&pairs, "state")) else {
        return problem(StatusCode::BAD_REQUEST, "code and state are required");
    };
    match shared.flow.complete(code, state).await {
        Ok(done) => {
            let mut response = reply(
                StatusCode::SEE_OTHER,
                &json!({
                    "appId": done.record.app_id,
                    "slug": done.record.slug,
                    "scope": done.record.scope,
                    "installUrl": done.install_url.as_str(),
                }),
            );
            if let Ok(location) = HeaderValue::from_str(done.install_url.as_str()) {
                response.headers_mut().insert(header::LOCATION, location);
            }
            response
        }
        Err(e) => flow_problem(&e),
    }
}

async fn install_url<S, R, A>(
    State(shared): St<S, R, A>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Response
where
    S: SecretWriter + 'static,
    R: AppRegistry + 'static,
    A: Authenticator + 'static,
{
    let person = match person(&shared, &headers).await {
        Ok(p) => p,
        Err(r) => return *r,
    };
    let pairs = query(raw.as_deref());
    let scope = match AppScope::parse(
        param(&pairs, "scope").unwrap_or("person"),
        param(&pairs, "kombi"),
    ) {
        Ok(scope) => scope,
        Err(why) => return problem(StatusCode::BAD_REQUEST, &why),
    };
    match shared.flow.install_url(&person, &scope).await {
        Ok(Some((record, url))) => reply(
            StatusCode::OK,
            &json!({"appId": record.app_id, "slug": record.slug, "installUrl": url.as_str()}),
        ),
        Ok(None) => problem(StatusCode::NOT_FOUND, "no App for this scope"),
        Err(e) => flow_problem(&e),
    }
}

async fn resolve<S, R, A>(
    State(shared): St<S, R, A>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Response
where
    S: SecretWriter + 'static,
    R: AppRegistry + 'static,
    A: Authenticator + 'static,
{
    let person = match person(&shared, &headers).await {
        Ok(p) => p,
        Err(r) => return *r,
    };
    let pairs = query(raw.as_deref());
    let kombi = param(&pairs, "kombi");
    if let Some(name) = kombi
        && AppScope::parse("kombi", Some(name)).is_err()
    {
        return problem(StatusCode::BAD_REQUEST, "not a Kombi name");
    }
    resolved(&shared, &person, kombi).await
}

/// The permission the operator's token holds to ask for any person's App.
pub const RESOLVE_PERMISSION: &str = "github-app:resolve";

async fn resolve_for<S, R, A>(
    State(shared): St<S, R, A>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Response
where
    S: SecretWriter + 'static,
    R: AppRegistry + 'static,
    A: Authenticator + 'static,
{
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    let Ok(principal) = shared.auth.authenticate(token).await else {
        return problem(StatusCode::UNAUTHORIZED, "a valid bearer token is required");
    };
    if !principal.holds(RESOLVE_PERMISSION) {
        return problem(StatusCode::FORBIDDEN, "this token may not resolve Apps");
    }
    let pairs = query(raw.as_deref());
    let Some(person) = param(&pairs, "person").filter(|p| !p.is_empty() && p.len() <= 256) else {
        return problem(StatusCode::BAD_REQUEST, "person is required");
    };
    let kombi = param(&pairs, "kombi");
    if let Some(name) = kombi
        && AppScope::parse("kombi", Some(name)).is_err()
    {
        return problem(StatusCode::BAD_REQUEST, "not a Kombi name");
    }
    resolved(&shared, person, kombi).await
}

async fn resolved<S, R, A>(shared: &Shared<S, R, A>, person: &str, kombi: Option<&str>) -> Response
where
    S: SecretWriter + 'static,
    R: AppRegistry + 'static,
    A: Authenticator + 'static,
{
    match shared.flow.resolve(person, kombi).await {
        Ok(Some(record)) => {
            let (name, key) = record.private_key_secret_ref();
            reply(
                StatusCode::OK,
                &json!({
                    "github": {
                        "app": {
                            "id": record.app_id,
                            "owners": [record.owner_login],
                            "privateKeySecretRef": {"name": name, "key": key},
                        }
                    },
                    "slug": record.slug,
                    "scope": record.scope,
                }),
            )
        }
        Ok(None) => problem(StatusCode::NOT_FOUND, "no App for this person"),
        Err(e) => flow_problem(&e),
    }
}
