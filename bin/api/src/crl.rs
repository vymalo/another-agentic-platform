//! The fetch loop of the workload revocation list (ANR-1373, AD-068's amendment).
//!
//! The deployment names a URL (OpenBao's PKI CRL endpoint) and a refresh period. This task reads the list at start and then every
//! `refresh`, and hands it to the [`CrlStore`] the listener checks certificates against. **A fetch that fails changes nothing**:
//! the store keeps the last list it adopted, and the store's age bound is what decides when that list stops being usable. So a
//! slow or unreachable endpoint is not an outage until the bound, and a list that is not one this trust can use (another CA's,
//! a bad signature, past its `nextUpdate`) never replaces the one in use.
//!
//! Nothing is logged of a certificate, a serial or a subject: a fetch says whether it was adopted and, on a failure, the closed
//! word of the reason. The URL is not logged either (it may carry a query), and a `reqwest` error is stripped of it.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use aap_auth_workload::crl::CrlStore;
use tokio::sync::watch;

/// The largest CRL this API accepts: a list of a PKI's revoked leaves is kilobytes; anything near this is not one.
const MAX_CRL_BYTES: u64 = 16 * 1024 * 1024;

/// How long one fetch may take.
const FETCH_TIMEOUT: Duration = Duration::from_secs(10);

/// What the loop reads, and where it puts it.
#[derive(Debug, Clone)]
pub struct CrlSource {
    /// The CRL endpoint.
    pub url: String,
    /// How often it is read.
    pub refresh: Duration,
    /// The store the listener reads.
    pub store: Arc<CrlStore>,
}

/// Read the list now and then every `refresh`, until `stop` resolves.
pub async fn run(source: CrlSource, mut stop: watch::Receiver<bool>) {
    let client = match reqwest::Client::builder().timeout(FETCH_TIMEOUT).build() {
        Ok(client) => client,
        Err(error) => {
            let error = error.without_url();
            tracing::warn!(error = %error, "the workload revocation list: no HTTP client");
            return;
        }
    };
    loop {
        match read(&client, &source).await {
            Ok(()) => tracing::info!(
                max_age_secs = source.store.max_age().as_secs(),
                "the workload revocation list was read"
            ),
            Err(why) => tracing::warn!(
                reason = %why,
                "the workload revocation list could not be read: the one in use stays, and its age decides"
            ),
        }
        tokio::select! {
            () = tokio::time::sleep(source.refresh) => {}
            _ = stop.wait_for(|stopped| *stopped) => return,
        }
    }
}

/// One fetch and one adoption. `Err` is a closed reason, never the list's content or a certificate.
async fn read(client: &reqwest::Client, source: &CrlSource) -> Result<(), String> {
    let response = client
        .get(source.url.as_str())
        .send()
        .await
        .map_err(|error| format!("the request failed: {}", error.without_url()))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("the endpoint answered {status}"));
    }
    if let Some(length) = response.content_length()
        && length > MAX_CRL_BYTES
    {
        return Err(format!(
            "the list is {length} bytes, past the {MAX_CRL_BYTES} bound"
        ));
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|error| format!("the body could not be read: {}", error.without_url()))?;
    if bytes.len() as u64 > MAX_CRL_BYTES {
        return Err(format!(
            "the list is {} bytes, past the {MAX_CRL_BYTES} bound",
            bytes.len()
        ));
    }
    source
        .store
        .adopt(&bytes[..], SystemTime::now())
        .map_err(|why| why.to_string())
}
