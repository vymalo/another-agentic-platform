//! `HttpRevisionActivity` against a stub agent on a local port (AD-059, R4b): the shared conformance suite, then one case
//! per row of the mapping. Only a `200` with the right `extension` and `openRuns: 0` is `Drained`; nothing else may be.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Mutex;

use aap_activity_http::{HttpActivity, HttpRevisionActivity, REVISION_ACTIVITY_EXTENSION, Token};
use aap_ports::testkit::RevisionActivityUnderTest;
use aap_ports::{Drain, RevisionActivity, RevisionActivityError, RuntimeId};
use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;

#[derive(Default)]
struct Stub {
    /// `scope/name` -> (status, body). A revision with no entry answers `200` with no `openRuns` (nobody can count).
    answers: BTreeMap<String, (u16, String)>,
    broken: BTreeSet<String>,
    bearers: Vec<Option<String>>,
    paths: Vec<String>,
}

type Shared = Arc<Mutex<Stub>>;

async fn serve(
    State(s): State<Shared>,
    Path((scope, name)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let mut s = s.lock().await;
    s.bearers.push(
        headers
            .get("authorization")
            .map(|v| v.to_str().unwrap().to_owned()),
    );
    let key = format!("{scope}/{name}");
    s.paths.push(key.clone());
    if s.broken.contains(&key) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    match s.answers.get(&key) {
        Some((302, to)) => (
            StatusCode::FOUND,
            [(header::LOCATION, HeaderValue::from_str(to).unwrap())],
        )
            .into_response(),
        Some((code, body)) => (StatusCode::from_u16(*code).unwrap(), body.clone()).into_response(),
        None => (StatusCode::OK, answer(None)).into_response(),
    }
}

/// What an agent that has the route answers: the epochs, and `openRuns` only when it can count.
fn answer(open_runs: Option<&str>) -> String {
    let open = open_runs.map_or_else(String::new, |n| format!(",\"openRuns\":{n}"));
    format!(
        "{{\"extension\":\"{REVISION_ACTIVITY_EXTENSION}\",\"replayEpoch\":3,\"minReplayEpoch\":2{open}}}"
    )
}

struct Harness {
    source: HttpRevisionActivity,
    stub: Shared,
}

async fn start(token: Option<&str>, timeout: Duration) -> Harness {
    let stub: Shared = Arc::default();
    let app = Router::new()
        .route("/{scope}/{name}/internal/activity/revision", get(serve))
        .with_state(stub.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let activity = HttpActivity::with_resolver(
        move |id| {
            format!(
                "http://{addr}/{}/{}/internal/activity",
                id.scope(),
                id.name()
            )
        },
        timeout,
        token.map(|t| Token::new(t).unwrap()),
    )
    .unwrap();
    Harness {
        source: HttpRevisionActivity::new(&activity),
        stub,
    }
}

impl Harness {
    async fn reply(&self, id: &RuntimeId, code: u16, body: &str) {
        self.stub.lock().await.answers.insert(
            format!("{}/{}", id.scope(), id.name()),
            (code, body.to_owned()),
        );
    }

    async fn drain(&self, id: &RuntimeId) -> Result<Drain, RevisionActivityError> {
        self.source.drain_of(id).await
    }
}

fn id() -> RuntimeId {
    RuntimeId::new("agents", "coder-r2")
}

fn is_unavailable(r: &Result<Drain, RevisionActivityError>) -> bool {
    matches!(r, Err(RevisionActivityError::Unavailable(_)))
}

fn is_invalid(r: &Result<Drain, RevisionActivityError>) -> bool {
    matches!(r, Err(RevisionActivityError::Invalid(_)))
}

impl RevisionActivity for Harness {
    fn drain_of<'a>(
        &'a self,
        revision: &'a RuntimeId,
    ) -> futures::future::BoxFuture<'a, Result<Drain, RevisionActivityError>> {
        self.source.drain_of(revision)
    }
}

impl RevisionActivityUnderTest for Harness {
    async fn set(&self, id: &RuntimeId, drain: Drain) {
        let body = match drain {
            Drain::Drained => answer(Some("0")),
            Drain::Open { runs } => answer(Some(&runs.to_string())),
            Drain::NoAnswer => answer(None),
        };
        self.stub
            .lock()
            .await
            .broken
            .remove(&format!("{}/{}", id.scope(), id.name()));
        self.reply(id, 200, &body).await;
    }

    async fn break_source(&self, id: &RuntimeId) {
        self.stub
            .lock()
            .await
            .broken
            .insert(format!("{}/{}", id.scope(), id.name()));
    }
}

async fn make() -> Option<Harness> {
    Some(start(Some("t0ken"), Duration::from_secs(5)).await)
}

mod conformance {
    aap_ports::revision_activity_conformance!(super::make);
}

// One case per row of the mapping.

#[tokio::test]
async fn a_200_with_the_extension_and_zero_open_runs_is_drained() {
    let h = start(Some("t0ken"), Duration::from_secs(5)).await;
    h.reply(&id(), 200, &answer(Some("0"))).await;
    assert_eq!(h.drain(&id()).await.unwrap(), Drain::Drained);
}

#[tokio::test]
async fn open_runs_above_zero_are_open() {
    let h = start(Some("t0ken"), Duration::from_secs(5)).await;
    h.reply(&id(), 200, &answer(Some("7"))).await;
    assert_eq!(h.drain(&id()).await.unwrap(), Drain::Open { runs: 7 });
}

#[tokio::test]
async fn a_200_with_no_open_runs_is_no_answer() {
    let h = start(Some("t0ken"), Duration::from_secs(5)).await;
    h.reply(&id(), 200, &answer(None)).await;
    assert_eq!(h.drain(&id()).await.unwrap(), Drain::NoAnswer);
}

#[tokio::test]
async fn a_401_a_403_and_a_503_are_errors_never_drained() {
    let h = start(Some("t0ken"), Duration::from_secs(5)).await;
    for code in [401, 403, 503] {
        // The body says drained: the status alone must keep the revision.
        h.reply(&id(), code, &answer(Some("0"))).await;
        let got = h.drain(&id()).await;
        assert!(is_unavailable(&got), "{code}: {got:?}");
    }
}

#[tokio::test]
async fn another_status_and_a_redirect_are_errors_never_drained() {
    let h = start(Some("t0ken"), Duration::from_secs(5)).await;
    for code in [202, 204, 404, 500] {
        h.reply(&id(), code, &answer(Some("0"))).await;
        let got = h.drain(&id()).await;
        assert!(is_unavailable(&got), "{code}: {got:?}");
    }
    // A redirect is not followed, so the token goes nowhere else and the answer is not read.
    h.reply(&id(), 302, "/elsewhere").await;
    assert!(is_unavailable(&h.drain(&id()).await));
}

#[tokio::test]
async fn a_timeout_and_a_closed_port_are_errors_never_drained() {
    let closed = HttpActivity::with_resolver(
        |_| "http://127.0.0.1:9/internal/activity".into(),
        Duration::from_secs(1),
        Some(Token::new("secret-value").unwrap()),
    )
    .unwrap();
    let got = HttpRevisionActivity::new(&closed).drain_of(&id()).await;
    assert!(is_unavailable(&got), "{got:?}");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    // Accepts and never answers.
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((s, _)) = listener.accept().await {
            held.push(s);
        }
    });
    let slow = HttpActivity::with_resolver(
        move |_| format!("http://{addr}/internal/activity"),
        Duration::from_millis(300),
        Some(Token::new("secret-value").unwrap()),
    )
    .unwrap();
    let err = HttpRevisionActivity::new(&slow)
        .drain_of(&id())
        .await
        .unwrap_err();
    assert!(
        matches!(err, RevisionActivityError::Unavailable(_)),
        "{err:?}"
    );
    // Neither the URL nor the token is in what a log line would print.
    let said = format!("{err} {err:?}");
    assert!(
        !said.contains("secret-value") && !said.contains(&addr.to_string()),
        "{said}"
    );
}

#[tokio::test]
async fn a_wrong_or_missing_extension_is_an_error_never_drained() {
    let h = start(Some("t0ken"), Duration::from_secs(5)).await;
    for body in [
        r#"{"extension":"https://agents.vymalo.com/a2a/extensions/revision-activity/v2","openRuns":0}"#.to_owned(),
        r#"{"extension":"https://agents.vymalo.com/a2a/extensions/activity/v1","openRuns":0}"#.to_owned(),
        r#"{"extension":7,"openRuns":0}"#.to_owned(),
        // The old route's answer: no `extension`, so it must not be read for this question.
        r#"{"busy":0,"openRuns":0}"#.to_owned(),
        r#"{"openRuns":0}"#.to_owned(),
        // The URI with a suffix or a different case is another URI.
        format!(r#"{{"extension":"{REVISION_ACTIVITY_EXTENSION}/","openRuns":0}}"#),
        format!(r#"{{"extension":"{}","openRuns":0}}"#, REVISION_ACTIVITY_EXTENSION.to_uppercase()),
    ] {
        h.reply(&id(), 200, &body).await;
        let got = h.drain(&id()).await;
        assert!(is_invalid(&got), "{body}: {got:?}");
    }
}

#[tokio::test]
async fn an_unparseable_body_or_an_open_runs_that_is_not_a_whole_number_is_an_error() {
    let h = start(Some("t0ken"), Duration::from_secs(5)).await;
    for body in [
        String::new(),
        "not json".to_owned(),
        "[]".to_owned(),
        "null".to_owned(),
        format!(r#"{{"extension":"{REVISION_ACTIVITY_EXTENSION}","openRuns":null}}"#),
        format!(r#"{{"extension":"{REVISION_ACTIVITY_EXTENSION}","openRuns":"0"}}"#),
        format!(r#"{{"extension":"{REVISION_ACTIVITY_EXTENSION}","openRuns":0.0}}"#),
        format!(r#"{{"extension":"{REVISION_ACTIVITY_EXTENSION}","openRuns":-1}}"#),
        format!(r#"{{"extension":"{REVISION_ACTIVITY_EXTENSION}","openRuns":false}}"#),
        // Longer than the client reads.
        format!(
            r#"{{"extension":"{REVISION_ACTIVITY_EXTENSION}","openRuns":0,"pad":"{}"}}"#,
            "x".repeat(aap_activity_http::MAX_BODY)
        ),
    ] {
        h.reply(&id(), 200, &body).await;
        let got = h.drain(&id()).await;
        assert!(is_invalid(&got), "{body:.80}: {got:?}");
    }
}

// What the wire adds.

#[tokio::test]
async fn the_bearer_is_the_activity_token_and_each_revision_is_asked_at_its_own_service() {
    let h = start(Some("secret-value"), Duration::from_secs(5)).await;
    let (one, two) = (
        RuntimeId::new("agents", "coder-r1"),
        RuntimeId::new("agents", "coder-r2"),
    );
    h.reply(&one, 200, &answer(Some("0"))).await;
    h.reply(&two, 200, &answer(Some("3"))).await;
    assert_eq!(h.drain(&one).await.unwrap(), Drain::Drained);
    assert_eq!(h.drain(&two).await.unwrap(), Drain::Open { runs: 3 });
    let stub = h.stub.lock().await;
    assert_eq!(stub.paths, ["agents/coder-r1", "agents/coder-r2"]);
    assert_eq!(
        stub.bearers,
        vec![Some("Bearer secret-value".to_owned()); 2]
    );
}

#[tokio::test]
async fn a_rotated_token_is_sent_at_the_next_question() {
    let h = start(Some("first"), Duration::from_secs(5)).await;
    let now = Arc::new(tokio::sync::watch::Sender::new("first".to_owned()));
    let asked = Arc::clone(&now);
    let activity = HttpActivity::with_resolver(
        {
            let base = h.source.url_of(&id());
            let base = base.trim_end_matches("/revision").to_owned();
            move |_| base.clone()
        },
        Duration::from_secs(5),
        None,
    )
    .unwrap()
    .with_token_source(move || Some(Token::new(&asked.borrow()).unwrap()));
    let source = HttpRevisionActivity::new(&activity);
    h.reply(&id(), 200, &answer(Some("0"))).await;
    source.drain_of(&id()).await.unwrap();
    now.send_replace("second".to_owned());
    source.drain_of(&id()).await.unwrap();
    assert_eq!(
        h.stub.lock().await.bearers,
        vec![
            Some("Bearer first".to_owned()),
            Some("Bearer second".to_owned())
        ]
    );
}

#[test]
fn the_debug_form_prints_no_token() {
    let activity = HttpActivity::in_cluster(
        8081,
        Duration::from_secs(3),
        Some(Token::new("hunter2").unwrap()),
    )
    .unwrap();
    let source = HttpRevisionActivity::new(&activity);
    assert!(!format!("{source:?}").contains("hunter2"));
    assert_eq!(
        source.url_of(&RuntimeId::new("agents", "coder-r2")),
        "http://coder-r2.agents.svc:8081/internal/activity/revision"
    );
}
