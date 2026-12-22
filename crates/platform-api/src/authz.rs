//! Who is calling, and whether the route admits them.
//!
//! One layer over the whole router ([`guard`], applied last: `router.rs`), driven by the table of routes. It reads the
//! template that matched and the method, and decides **before anything else of the router runs**:
//!
//! | The request | Answer |
//! |---|---|
//! | matched no route | `404` (a fallback added to the router never runs) |
//! | matched a template the table does not have | `500`, logged: nobody gave that route a permission, so it has no caller |
//! | matched a template of the table with a method the table does not have | `405` with `Allow`, asking for no token |
//! | a route of the table | the token and the one permission it needs; then its handler |
//!
//! So a route added any other way than the table (`.route_service`, `.merge`, `.nest`, `.fallback`) is never served, and
//! authorization is never decided by the handler that was written for it.
//!
//! * No token, another scheme, an empty token: `401`, `WWW-Authenticate: Bearer`. A token that does not verify: `401` with
//!   `error="invalid_token"` (RFC 6750 §3). Keys that cannot be fetched: `503`, never `401`.
//! * A token without the permission: `403`, naming that permission and no other.
//! * With DPoP configured, `Authorization: DPoP <token>` and one `DPoP` proof are read too (RFC 9449), a `401` names
//!   both schemes, and a token bound to a key is refused as a bearer. Without it, the scheme is no credential.
//! * The token and the proof are never logged, echoed or kept: they are passed to the authenticator and dropped.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use aap_api::permission;
use aap_ports::{AgentObjects, AuthError, Authenticator, DpopRequest, Principal};
use axum::extract::{MatchedPath, Request, State};
use axum::http::HeaderMap;
use axum::http::header::AUTHORIZATION;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::problem::{Problem, chain};
use crate::routes::{self, Needs};
use crate::state::ApiState;

/// The person a request came from, put on the request by [`guard`]. Cheap to clone.
#[derive(Clone, Debug)]
pub(crate) struct Caller(pub(crate) Arc<Principal>);

impl Caller {
    /// Whether the person may read agents, and so be told which agents a refusal is about.
    pub(crate) fn sees_agents(&self) -> bool {
        self.0.holds(permission::AGENTS_READ)
    }

    /// Whether the caller is the orchestrator: the only one that may name an agent's account (AD-073).
    pub(crate) fn holds_agents_own(&self) -> bool {
        self.0.holds(permission::AGENTS_OWN)
    }

    /// The `403` for a write that exposes an agent, when the person may not read agents: they must be able to see what they expose.
    pub(crate) fn require_agents_read(&self) -> Result<(), Problem> {
        if self.sees_agents() {
            Ok(())
        } else {
            Err(Problem::forbidden(permission::AGENTS_READ))
        }
    }

    /// The `403` for a write that names a secret key, when the person may not pick one.
    pub(crate) fn require_secrets_pick(&self) -> Result<(), Problem> {
        if self.0.holds(permission::SECRETS_PICK) {
            Ok(())
        } else {
            Err(Problem::forbidden(permission::SECRETS_PICK))
        }
    }
}

/// The credential after the scheme, or `None` when there is none.
///
/// The scheme is case-insensitive (RFC 7235 §2.1) and is followed by spaces; anything else (another scheme, no credential, a
/// header that is not text) is no credential. Two `Authorization` headers are an error of the request.
fn bearer(headers: &HeaderMap) -> Result<Option<&str>, Problem> {
    let mut values = headers.get_all(AUTHORIZATION).iter();
    let Some(first) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(Problem::ambiguous_credentials());
    }
    let Ok(text) = first.to_str() else {
        return Ok(None);
    };
    let Some((scheme, rest)) = text.split_once(' ') else {
        return Ok(None);
    };
    if !scheme.eq_ignore_ascii_case("bearer") {
        return Ok(None);
    }
    let token = rest.trim_start_matches(' ');
    Ok((!token.is_empty()).then_some(token))
}

/// The token of the one `Authorization: DPoP <token>` header: empty when the scheme stands alone. `None` for another
/// scheme and for a header that is not text. Two headers were refused by [`bearer`] before this is read.
fn dpop_token(headers: &HeaderMap) -> Option<&str> {
    let text = headers.get(AUTHORIZATION)?.to_str().ok()?;
    let (scheme, rest) = text.split_once(' ').unwrap_or((text, ""));
    scheme
        .eq_ignore_ascii_case("dpop")
        .then(|| rest.trim_matches(' '))
}

/// Every `DPoP` header of the request, in order; one that is not text is empty, and so refused.
fn dpop_proofs(headers: &HeaderMap) -> Vec<&str> {
    headers
        .get_all("dpop")
        .iter()
        .map(|v| v.to_str().unwrap_or(""))
        .collect()
}

/// The layer. `state` holds the authenticator.
pub(crate) async fn guard<O, A>(
    State(state): State<Arc<ApiState<O, A>>>,
    mut request: Request,
    next: Next,
) -> Response
where
    O: AgentObjects + 'static,
    A: Authenticator + 'static,
{
    let Some(template) = request
        .extensions()
        .get::<MatchedPath>()
        .map(|m| m.as_str().to_owned())
    else {
        return Problem::no_such_route().into_response();
    };
    let Some(route) = routes::lookup(request.method(), &template) else {
        return match routes::allow(&template) {
            Some(allow) => Problem::method_not_allowed(&allow).into_response(),
            None => {
                // A route somebody registered without an entry in the table: it has no permission, so it has no caller.
                tracing::error!(
                    method = %request.method(),
                    route = %template,
                    "a route has no entry in the table of routes: refused"
                );
                Problem::internal().into_response()
            }
        };
    };

    let token = match bearer(request.headers()) {
        Ok(token) => token,
        Err(problem) => return problem.into_response(),
    };
    // Without DPoP configured the `DPoP` scheme is not read: it is no credential, as before.
    let dpop = state.auth.accepts_dpop();
    let outcome = match dpop_token(request.headers()).filter(|_| dpop) {
        Some(token) => {
            let proofs = dpop_proofs(request.headers());
            let credentials = DpopRequest {
                token,
                proofs: &proofs,
                method: request.method().as_str(),
                // The routes are not nested, so this is the path the API received.
                path: request.uri().path(),
            };
            state.auth.authenticate_dpop(credentials).await
        }
        None => state.auth.authenticate(token).await,
    };
    let principal = match outcome {
        Ok(principal) => {
            if let Some(a) = aap_trace::Attr::auth_result("ok") {
                aap_trace::current_set(a);
            }
            if state.keys_down.swap(false, Ordering::Relaxed) {
                tracing::info!("the issuer's keys are available again");
            }
            principal
        }
        Err(error) => {
            state.metrics.auth_failure(&error);
            if let Some(a) = aap_trace::Attr::auth_result(crate::metrics::reason_label(&error)) {
                aap_trace::current_set(a);
            }
            // Said when it starts, not once per request while it lasts: every request of every person is a line otherwise.
            if let AuthError::Unavailable(source) = &error
                && !state.keys_down.swap(true, Ordering::Relaxed)
            {
                tracing::warn!(error = %chain(source.as_ref()), "the issuer's keys are unavailable: tokens cannot be checked until they are");
            }
            return Problem::from_auth(&error, dpop).into_response();
        }
    };
    tracing::Span::current().record("subject", principal.subject());

    if let Needs::Permission(permission) = route.needs
        && !principal.holds(permission)
    {
        return Problem::forbidden(permission).into_response();
    }
    request.extensions_mut().insert(Caller(Arc::new(principal)));
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(values: &[&str]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for v in values {
            h.append(AUTHORIZATION, HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[test]
    fn the_scheme_is_case_insensitive_and_anything_else_is_no_credential() {
        for (value, token) in [
            ("Bearer abc.def", Some("abc.def")),
            ("bearer abc", Some("abc")),
            ("BEARER   abc", Some("abc")),
            ("Basic abc", None),
            ("Bearer", None),
            ("Bearer ", None),
            ("Bearer    ", None),
            ("abc", None),
            ("Bearerabc", None),
        ] {
            assert_eq!(bearer(&headers(&[value])).unwrap(), token, "{value:?}");
        }
        assert_eq!(bearer(&headers(&[])).unwrap(), None);
    }

    #[test]
    fn two_credentials_are_an_error_of_the_request() {
        let e = bearer(&headers(&["Bearer a", "Bearer b"])).unwrap_err();
        assert_eq!(e.status().as_u16(), 400);
    }
}
