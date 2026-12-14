//! The HTTP [`ActivitySource`] (AD-058 P2c): asks an agent service's `GET /internal/activity` what work it holds.
//!
//! The question goes to the service's cluster address, `http://<name>.<namespace>.svc:<port>/internal/activity`, with the
//! bearer the agents are configured with. **Nothing here can call an agent idle by accident**: a connection that fails, a
//! timeout, a refusal, a status other than 200, a body that is too large or is not `{busy, nextDueAt}` are all errors, and
//! the caller counts an error as busy.

mod revision;
mod time;

pub use revision::{HttpRevisionActivity, REVISION_ACTIVITY_EXTENSION};

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use aap_ports::{
    Activity, ActivityError, ActivityProbe, ActivitySource, RuntimeId, UnavailableCause,
};

/// The most bytes of an answer that are read: the real one is a few dozen.
pub const MAX_BODY: usize = 4096;

/// The bearer token of the agents. It has no `Display` and its `Debug` prints nothing of it.
#[derive(Clone)]
pub struct Token(String);

impl Token {
    /// A token. Empty or with a control character is refused: it could not be a header value.
    ///
    /// # Errors
    ///
    /// [`SettingsError::Token`] when the text is empty after trimming, or holds a control character.
    pub fn new(text: &str) -> Result<Self, SettingsError> {
        let text = text.trim();
        if text.is_empty() || text.chars().any(char::is_control) {
            return Err(SettingsError::Token);
        }
        Ok(Self(text.to_owned()))
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(..)")
    }
}

/// Why a source could not be built.
#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    /// The token is empty or holds a control character.
    #[error("the activity token is empty or holds a control character")]
    Token,
    /// The timeout is zero.
    #[error("the activity timeout must be at least one second")]
    Timeout,
    /// The HTTP client could not be built.
    #[error("the activity HTTP client could not be built")]
    Client(#[source] reqwest::Error),
}

type Resolver = dyn Fn(&RuntimeId) -> String + Send + Sync;

/// Where the bearer comes from, asked at each poll: a deployment that rotates its Secret needs no restart (ANR-1192).
/// `None` is no bearer, which an agent refuses.
pub type TokenSource = dyn Fn() -> Option<Token> + Send + Sync;

/// An [`ActivitySource`] over HTTP. Cheap to clone.
#[derive(Clone)]
pub struct HttpActivity {
    client: reqwest::Client,
    resolve: Arc<Resolver>,
    token: Option<Arc<TokenSource>>,
    /// Poll `<name>-direct`, the Service that always selects the pods (the name itself may route to the activator).
    direct: bool,
}

impl fmt::Debug for HttpActivity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpActivity")
            .field("token", &self.token.is_some())
            .finish_non_exhaustive()
    }
}

impl HttpActivity {
    /// A source that asks `http://<name>.<namespace>.svc:<port>/internal/activity` of each service, waiting at most
    /// `timeout`. `token` is sent as `Authorization: Bearer`; agents refuse a request without it.
    ///
    /// # Errors
    ///
    /// [`SettingsError`] for a zero timeout or a client that cannot be built.
    pub fn in_cluster(
        port: u16,
        timeout: Duration,
        token: Option<Token>,
    ) -> Result<Self, SettingsError> {
        Self::with_resolver(
            move |id| {
                format!(
                    "http://{}.{}.svc:{port}/internal/activity",
                    id.name(),
                    id.scope()
                )
            },
            timeout,
            token,
        )
    }

    /// A source that asks the URL `resolve` names for each service. For tests, and for a deployment whose agents are not
    /// at the cluster's service addresses.
    ///
    /// # Errors
    ///
    /// [`SettingsError`] for a zero timeout or a client that cannot be built.
    pub fn with_resolver(
        resolve: impl Fn(&RuntimeId) -> String + Send + Sync + 'static,
        timeout: Duration,
        token: Option<Token>,
    ) -> Result<Self, SettingsError> {
        if timeout.is_zero() {
            return Err(SettingsError::Timeout);
        }
        // reqwest 0.12 has no provider of its own: it needs the process default (the binaries install it first; a test or a library user may not have).
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .map_err(SettingsError::Client)?;
        let token = token.map(|token| {
            let token = Arc::new(token);
            Arc::new(move || Some(Token(token.0.clone()))) as Arc<TokenSource>
        });
        Ok(Self {
            client,
            resolve: Arc::new(resolve),
            token,
            direct: false,
        })
    }

    /// Ask `<name>-direct` for the idle poll (AD-059): with an activator configured, `<name>` routes to the activator for good,
    /// and the activator has no activity listener. The drain's question (`HttpRevisionActivity`) is unchanged: it asks the
    /// revision's own Service, which always selects its pods.
    #[must_use]
    pub fn direct_polls(mut self) -> Self {
        self.direct = true;
        self
    }

    /// The service a poll asks: its `-direct` Service when [`direct_polls`](Self::direct_polls) is set.
    fn polled(&self, id: &RuntimeId) -> RuntimeId {
        if self.direct {
            RuntimeId::new(id.scope(), format!("{}-direct", id.name()))
        } else {
            id.clone()
        }
    }

    /// The bearer from `source`, asked at each poll (ANR-1192): a rotated Secret needs no restart. It replaces whatever
    /// token the constructor was given.
    #[must_use]
    pub fn with_token_source(
        mut self,
        source: impl Fn() -> Option<Token> + Send + Sync + 'static,
    ) -> Self {
        self.token = Some(Arc::new(source));
        self
    }
}

impl ActivitySource for HttpActivity {
    async fn poll(&self, id: &RuntimeId) -> Result<Activity, ActivityError> {
        self.ask((self.resolve)(&self.polled(id)), None).await
    }

    async fn poll_at(
        &self,
        id: &RuntimeId,
        probe: ActivityProbe,
    ) -> Result<Activity, ActivityError> {
        let url = probe_url(&self.polled(id), &probe);
        self.ask(url, Some(probe.timeout)).await
    }
}

/// The URL a declared probe asks: the agent's own Service address, the probe's port and path (AD-075).
#[must_use]
pub fn probe_url(id: &RuntimeId, probe: &ActivityProbe) -> String {
    format!(
        "http://{}.{}.svc:{}{}",
        id.name(),
        id.scope(),
        probe.port,
        probe.path
    )
}

impl HttpActivity {
    /// Ask `url` for the activity, with `timeout` overriding the client's when given.
    async fn ask(&self, url: String, timeout: Option<Duration>) -> Result<Activity, ActivityError> {
        parse(&self.fetch(url, timeout).await?)
    }

    /// `GET url` with the bearer, and the body of a `200` of at most [`MAX_BODY`] bytes. Every other outcome is an error:
    /// the one place the client, the token, the timeout and the status rules are, shared with the revision adapter.
    async fn fetch(
        &self,
        url: String,
        timeout: Option<Duration>,
    ) -> Result<Vec<u8>, ActivityError> {
        let mut request = self.client.get(url);
        if let Some(timeout) = timeout {
            request = request.timeout(timeout);
        }
        if let Some(token) = self.token.as_ref().and_then(|source| source()) {
            request = request.bearer_auth(&token.0);
        }
        // `reqwest::Error` can hold the URL: it names a service, never a credential, but the message is not made from it.
        let mut response = request.send().await.map_err(transport)?;
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(ActivityError::Refused {
                status: status.as_u16(),
            });
        }
        // The contract allows only `200` (ANR-1509, closing the gap the README named): another success status is not
        // an answer this operator understands.
        if status != reqwest::StatusCode::OK {
            let cause = if status.is_server_error() {
                UnavailableCause::ServerError
            } else {
                UnavailableCause::Other
            };
            return Err(ActivityError::Unavailable {
                cause,
                source: format!("the agent answered {status}").into(),
            });
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(transport)? {
            if body.len() + chunk.len() > MAX_BODY {
                return Err(ActivityError::Invalid(format!(
                    "the answer is longer than {MAX_BODY} bytes"
                )));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }

    /// The URL the service's own activity is asked at (`resolve`), for the sibling routes built on it.
    fn url_of(&self, id: &RuntimeId) -> String {
        (self.resolve)(id)
    }
}

/// A request that failed on the wire, before the answer or in the middle of its body. The URL is taken out of it.
fn transport(e: reqwest::Error) -> ActivityError {
    let cause = if e.is_timeout() {
        UnavailableCause::Timeout
    } else if e.is_connect() {
        UnavailableCause::Connect
    } else {
        UnavailableCause::Other
    };
    ActivityError::Unavailable {
        cause,
        source: Box::new(e.without_url()),
    }
}

/// `{"busy": 2, "nextDueAt": "2026-11-26T01:00:00Z"}`: `busy` a whole number, `nextDueAt` absent or an RFC 3339 time.
fn parse(body: &[u8]) -> Result<Activity, ActivityError> {
    let value: serde_json::Value = serde_json::from_slice(body)
        .map_err(|_| ActivityError::Invalid("the answer is not JSON".into()))?;
    let busy = value
        .get("busy")
        .and_then(serde_json::Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| ActivityError::Invalid("`busy` is missing or not a whole number".into()))?;
    let next_due_at = match value.get("nextDueAt") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(text)) => {
            Some(time::parse_rfc3339(text).ok_or_else(|| {
                ActivityError::Invalid("`nextDueAt` is not an RFC 3339 time".into())
            })?)
        }
        Some(_) => return Err(ActivityError::Invalid("`nextDueAt` is not a string".into())),
    };
    Ok(Activity { busy, next_due_at })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ANR-1509: a declared probe is asked at the agent's Service address, its own port and path.
    #[test]
    fn a_probe_is_asked_at_the_services_address_its_port_and_its_path() {
        let id = RuntimeId::new("agents", "coder");
        let probe = ActivityProbe {
            port: 8081,
            path: "/internal/activity".to_owned(),
            timeout: Duration::from_secs(3),
        };
        assert_eq!(
            probe_url(&id, &probe),
            "http://coder.agents.svc:8081/internal/activity"
        );
    }

    /// With an activator the name routes to it for good: the idle poll asks `<name>-direct`, the drain asks the revision's own
    /// Service.
    #[test]
    #[allow(clippy::unwrap_used)]
    fn the_idle_poll_asks_the_direct_service_and_the_drain_does_not() {
        let id = RuntimeId::new("agents", "coder-r2");
        let plain = HttpActivity::in_cluster(8081, Duration::from_secs(3), None).unwrap();
        let direct = plain.clone().direct_polls();
        assert_eq!(
            (plain.resolve)(&plain.polled(&id)),
            "http://coder-r2.agents.svc:8081/internal/activity"
        );
        assert_eq!(
            (direct.resolve)(&direct.polled(&id)),
            "http://coder-r2-direct.agents.svc:8081/internal/activity"
        );
        let probe = ActivityProbe {
            port: 8081,
            path: "/p".to_owned(),
            timeout: Duration::from_secs(3),
        };
        assert_eq!(
            probe_url(&direct.polled(&id), &probe),
            "http://coder-r2-direct.agents.svc:8081/p"
        );
        assert_eq!(
            HttpRevisionActivity::new(&direct).url_of(&id),
            "http://coder-r2.agents.svc:8081/internal/activity/revision"
        );
    }
}
