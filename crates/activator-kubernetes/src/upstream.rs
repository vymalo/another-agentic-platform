//! [`KubernetesUpstream`]: forwards one request to an agent's `<name>-direct` Service and streams the answer back.

use std::fmt;
use std::time::Duration;

use aap_ports::{Route, RuntimeId, Upstream, UpstreamError, UpstreamRequest, UpstreamResponse};
use reqwest::header::{CONTENT_LENGTH, HeaderName, HeaderValue};

use crate::direct::Direct;

/// How long a connection may take to open. The wait for the answer is the activator's (`forward_timeout`), and a stream's is its
/// idle timeout: nothing here bounds the body, because a long A2A task may stream for hours.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// An [`Upstream`] over HTTP. **Once per request**: it never retries one that may have reached the agent (A2A methods are not
/// idempotent), and it keeps no connection between requests, so that no request meets a connection to a pod that is gone (an
/// agent that slept and woke is another pod).
#[derive(Clone)]
pub struct KubernetesUpstream {
    client: reqwest::Client,
    direct: Direct,
}

impl fmt::Debug for KubernetesUpstream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KubernetesUpstream").finish_non_exhaustive()
    }
}

impl KubernetesUpstream {
    /// An upstream that forwards to the address `direct` gives each agent.
    ///
    /// # Errors
    ///
    /// The HTTP client cannot be built.
    pub fn new(direct: Direct) -> Result<Self, reqwest::Error> {
        // reqwest 0.13 has no provider of its own: it needs the process default (the binaries install it first; a test or a library user may not have).
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let client = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .pool_max_idle_per_host(0)
            .build()?;
        Ok(Self { client, direct })
    }
}

/// Why a request failed on the wire, and nothing more: the error of the HTTP library holds the address it tried, and this one
/// names no agent, address, path or header.
#[derive(Debug)]
struct Wire(&'static str);

impl fmt::Display for Wire {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Wire {}

fn unavailable(e: &reqwest::Error) -> UpstreamError {
    let why = if e.is_timeout() {
        "the agent did not answer in time"
    } else if e.is_connect() {
        "the agent refused or could not be reached"
    } else if e.is_body() || e.is_decode() {
        "the agent's answer could not be read"
    } else {
        "the request could not be sent"
    };
    UpstreamError::Unavailable(Box::new(Wire(why)))
}

impl Upstream for KubernetesUpstream {
    async fn forward(
        &self,
        agent: &RuntimeId,
        route: &Route,
        request: UpstreamRequest,
    ) -> Result<UpstreamResponse, UpstreamError> {
        // A revision is a workload of its own with its own `-direct` Service, named `<service>-r<n>` in the service's namespace
        // (AD-059, R3a). `Route::Default` is a service without a release: its one workload.
        let revision;
        let target = match route {
            Route::Revision(name) => {
                revision = RuntimeId::new(agent.scope(), name);
                &revision
            }
            _ => agent,
        };
        let method = reqwest::Method::from_bytes(request.method.as_bytes()).map_err(|_| {
            UpstreamError::Unavailable(Box::new(Wire("the method is not an HTTP method")))
        })?;
        let mut call = self
            .client
            .request(method, self.direct.url(target, &request.path_and_query));
        for (name, value) in &request.headers {
            // The length is the body's, which `reqwest` sets itself; every other header goes as it came, `Host` included.
            if name.eq_ignore_ascii_case(CONTENT_LENGTH.as_str()) {
                continue;
            }
            if let (Ok(name), Ok(value)) = (
                HeaderName::from_bytes(name.as_bytes()),
                HeaderValue::from_str(value),
            ) {
                call = call.header(name, value);
            }
        }
        let response = call
            .body(request.body)
            .send()
            .await
            .map_err(|e| unavailable(&e))?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .filter_map(|(k, v)| Some((k.as_str().to_owned(), v.to_str().ok()?.to_owned())))
            .collect();
        // The body is read chunk by chunk, as the agent produces it; an error ends it (the head has gone).
        let body = futures::stream::unfold(Some(response), |state| async move {
            let mut response = state?;
            match response.chunk().await {
                Ok(Some(chunk)) => Some((Ok(chunk.to_vec()), Some(response))),
                Ok(None) => None,
                Err(e) => Some((Err(unavailable(&e)), None)),
            }
        });
        Ok(UpstreamResponse {
            status,
            headers,
            body: Box::pin(body),
        })
    }
}
