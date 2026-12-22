//! Two counters in the Prometheus text format, in the style of the controller's (`aap-controller`, `metrics.rs`): no client
//! library, a counter is a number and the exposition format is lines of text.
//!
//! **Every label value is chosen by this crate from a closed set**, never taken from a request: the route is a template of
//! [`ROUTES`](crate::ROUTES) or `unmatched`, the method one of six words or `other`, the status a number, the reason one of
//! nine words. So the series are bounded, and no token, body, path, name or user id can reach them.

use aap_ports::{AuthError, ClientAuthError, InvalidCertificate, InvalidDpopToken, InvalidToken};
use axum::http::Method;
use std::collections::BTreeMap;
use tokio::sync::watch;

use crate::routes;

/// Names of the series.
pub mod metric {
    /// Requests, by `route` (a template of the table, or `unmatched`), `method` and `status`.
    pub const REQUESTS: &str = "aap_api_requests_total";
    /// Requests whose token was refused or could not be checked, by `reason`.
    pub const AUTH_FAILURES: &str = "aap_api_auth_failures_total";
}

/// The `route` label of a request that matched no route of the table.
pub const UNMATCHED: &str = "unmatched";

fn help(series: &str) -> &'static str {
    match series {
        metric::REQUESTS => "Requests of the Platform API, by route template, method and status.",
        metric::AUTH_FAILURES => "Requests refused at authentication, by reason.",
        _ => "",
    }
}

/// The counters of the API. Share it in an `Arc`.
#[derive(Debug, Default)]
pub struct ApiMetrics {
    /// A `watch` channel used as a cell: a count is taken from synchronous code and `get` and `render` are synchronous, so
    /// no async lock can hold it, and `send_modify` changes it in place from any thread with no receiver and no wait.
    series: watch::Sender<BTreeMap<(&'static str, String), u64>>,
}

fn labels(pairs: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (i, (k, v)) in pairs.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(k);
        out.push_str("=\"");
        for c in v.chars() {
            match c {
                '\\' => out.push_str("\\\\"),
                '"' => out.push_str("\\\""),
                '\n' => out.push_str("\\n"),
                c => out.push(c),
            }
        }
        out.push('"');
    }
    out
}

/// The closed word of a method.
fn method_label(method: &Method) -> &'static str {
    match *method {
        Method::GET => "GET",
        Method::PUT => "PUT",
        Method::DELETE => "DELETE",
        Method::POST => "POST",
        Method::HEAD => "HEAD",
        Method::OPTIONS => "OPTIONS",
        _ => "other",
    }
}

/// The closed word of an authentication failure.
pub(crate) fn reason_label(error: &AuthError) -> &'static str {
    match error {
        AuthError::Missing => "missing",
        AuthError::Unavailable(_) | AuthError::ReplayCacheFull => "unavailable",
        AuthError::Invalid(why) => token_label(*why),
        // DPoP adds no word to the label: a refused proof is `malformed`, a binding that does not hold is
        // `bound_token`, and a refused token keeps its own.
        AuthError::InvalidProof(_) => "malformed",
        AuthError::InvalidDpopToken(why) => match why {
            InvalidDpopToken::Token(why) => token_label(*why),
            InvalidDpopToken::NotBound | InvalidDpopToken::OtherKey => "bound_token",
        },
    }
}

fn token_label(why: InvalidToken) -> &'static str {
    match why {
        InvalidToken::Malformed => "malformed",
        InvalidToken::BadSignature => "bad_signature",
        InvalidToken::UnknownKey => "unknown_key",
        InvalidToken::Expired => "expired",
        InvalidToken::WrongIssuer => "wrong_issuer",
        InvalidToken::WrongAudience => "wrong_audience",
        InvalidToken::MissingClaim => "missing_claim",
        InvalidToken::BoundToken => "bound_token",
    }
}

/// The closed word of a certificate that was refused: its own words, `cert_` first, so that a series of the workload listener is
/// never mistaken for a token's.
pub(crate) fn certificate_reason_label(error: &ClientAuthError) -> &'static str {
    match error {
        ClientAuthError::Missing => "cert_missing",
        ClientAuthError::Unavailable(_) => "cert_unavailable",
        ClientAuthError::Invalid(why) => match why {
            InvalidCertificate::Malformed => "cert_malformed",
            InvalidCertificate::BadChain => "cert_bad_chain",
            InvalidCertificate::WrongUse => "cert_wrong_use",
            InvalidCertificate::Expired => "cert_expired",
            InvalidCertificate::UnknownIdentity => "cert_unknown_identity",
            InvalidCertificate::NoIdentity => "cert_no_identity",
            InvalidCertificate::Revoked => "cert_revoked",
        },
    }
}

impl ApiMetrics {
    /// An empty set.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn add(&self, series: &'static str, label_pairs: &[(&str, &str)]) {
        let key = (series, labels(label_pairs));
        self.series
            .send_modify(|map| *map.entry(key).or_insert(0) += 1);
    }

    /// Count one request. `template` is the matched path as the router saw it: it is looked up in the table, and anything the
    /// table does not have counts as [`UNMATCHED`].
    pub(crate) fn request(&self, template: Option<&str>, method: &Method, status: u16) {
        let route = template.and_then(routes::template).unwrap_or(UNMATCHED);
        self.add(
            metric::REQUESTS,
            &[
                ("route", route),
                ("method", method_label(method)),
                ("status", &status.to_string()),
            ],
        );
    }

    /// Count one authentication failure.
    pub(crate) fn auth_failure(&self, error: &AuthError) {
        self.add(metric::AUTH_FAILURES, &[("reason", reason_label(error))]);
    }

    /// Count one certificate that was refused (the workload listener).
    pub(crate) fn certificate_failure(&self, error: &ClientAuthError) {
        self.add(
            metric::AUTH_FAILURES,
            &[("reason", certificate_reason_label(error))],
        );
    }

    /// The value of a series, 0 when it was never touched.
    #[must_use]
    pub fn get(&self, series: &'static str, label_pairs: &[(&str, &str)]) -> u64 {
        self.series
            .borrow()
            .get(&(series, labels(label_pairs)))
            .copied()
            .unwrap_or(0)
    }

    /// The text of a scrape.
    #[must_use]
    pub fn render(&self) -> String {
        use std::fmt::Write as _;
        let map = self.series.borrow();
        let mut out = String::new();
        let mut last = "";
        for ((series, label_text), value) in map.iter() {
            if *series != last {
                let _ = write!(
                    out,
                    "# HELP {series} {}\n# TYPE {series} counter\n",
                    help(series)
                );
                last = series;
            }
            let _ = writeln!(out, "{series}{{{label_text}}} {value}");
        }
        out
    }
}
