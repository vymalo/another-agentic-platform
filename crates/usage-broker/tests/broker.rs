//! `BrokerAccounts` against a stub broker on a local port: what it sends (one raw path segment, the bearer) and what each
//! answer means.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Mutex;

use aap_usage::{AccountSource, AccountUnavailable, PodRef};
use aap_usage_broker::{BrokerAccounts, MAX_BODY, Token};
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use url::Url;

#[derive(Default)]
struct Stub {
    status: u16,
    body: String,
    delay: Duration,
    /// The raw path and the authorization header of each request.
    seen: Vec<(String, Option<String>)>,
}

type Shared = Arc<Mutex<Stub>>;

async fn answer(State(s): State<Shared>, uri: Uri, headers: HeaderMap) -> (StatusCode, String) {
    let (status, body, delay) = {
        let mut s = s.lock().await;
        s.seen.push((
            uri.path().to_owned(),
            headers
                .get("authorization")
                .map(|v| v.to_str().unwrap().to_owned()),
        ));
        (s.status, s.body.clone(), s.delay)
    };
    tokio::time::sleep(delay).await;
    (StatusCode::from_u16(status).unwrap(), body)
}

async fn start(timeout: Duration) -> (BrokerAccounts, Shared) {
    let stub: Shared = Arc::new(Mutex::new(Stub {
        status: 200,
        body: r#"{"accountId":"acct-1"}"#.into(),
        ..Stub::default()
    }));
    let app = Router::new().fallback(answer).with_state(stub.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let base = Url::parse(&format!("http://{addr}/")).unwrap();
    let source = BrokerAccounts::new(&base, Token::new("meter-token").unwrap(), timeout).unwrap();
    (source, stub)
}

fn run(id: &str) -> PodRef {
    PodRef::Run {
        service: "coder".into(),
        run: id.into(),
    }
}

async fn set(stub: &Shared, status: u16, body: &str) {
    let mut s = stub.lock().await;
    s.status = status;
    s.body = body.to_owned();
}

#[tokio::test]
async fn it_asks_one_encoded_segment_with_the_bearer() {
    let (source, stub) = start(Duration::from_secs(5)).await;
    assert_eq!(
        source.account(&run("job/1:a.b")).await,
        Ok(Some("acct-1".to_owned()))
    );
    let s = stub.lock().await;
    assert_eq!(
        s.seen,
        vec![(
            "/internal/runs/job%2F1%3Aa%2Eb/account".to_owned(),
            Some("Bearer meter-token".to_owned())
        )]
    );
}

/// ANR-1192: the bearer is asked at each request, so a rotated Secret needs no restart.
#[tokio::test]
async fn a_token_source_is_asked_at_each_request() {
    let (source, stub) = start(Duration::from_secs(5)).await;
    let now = Arc::new(tokio::sync::watch::Sender::new("first-token".to_owned()));
    let asked = Arc::clone(&now);
    let source = source.with_token_source(move || Token::new(&asked.borrow()).ok());
    assert_eq!(
        source.account(&run("r1")).await,
        Ok(Some("acct-1".to_owned()))
    );
    now.send_replace("second-token".to_owned());
    assert_eq!(
        source.account(&run("r2")).await,
        Ok(Some("acct-1".to_owned()))
    );
    let s = stub.lock().await;
    let bearers: Vec<Option<String>> = s.seen.iter().map(|(_, b)| b.clone()).collect();
    assert_eq!(
        bearers,
        vec![
            Some("Bearer first-token".to_owned()),
            Some("Bearer second-token".to_owned())
        ]
    );
}

#[tokio::test]
async fn a_run_id_that_cannot_be_a_segment_is_not_asked() {
    let (source, stub) = start(Duration::from_secs(5)).await;
    for id in ["..", ".", "", "a@b", "a b"] {
        assert_eq!(source.account(&run(id)).await, Ok(None), "{id:?}");
    }
    assert!(stub.lock().await.seen.is_empty());
}

#[tokio::test]
async fn an_agent_pod_is_not_this_sources() {
    let (source, stub) = start(Duration::from_secs(5)).await;
    let agent = PodRef::Agent {
        namespace: "ns".into(),
        service: "coder".into(),
    };
    assert_eq!(source.account(&agent).await, Ok(None));
    assert!(stub.lock().await.seen.is_empty());
}

#[tokio::test]
async fn only_the_two_codes_that_say_no_account_are_no_account() {
    let (source, stub) = start(Duration::from_secs(5)).await;
    for (status, code) in [(404, "run_not_bound"), (422, "account_not_opaque")] {
        set(&stub, status, &format!(r#"{{"code":"{code}"}}"#)).await;
        assert_eq!(source.account(&run("r")).await, Ok(None), "{status}");
    }
}

#[tokio::test]
async fn any_other_404_422_or_400_is_held_so_a_wrong_identity_is_seen() {
    let (source, stub) = start(Duration::from_secs(5)).await;
    let cases = [
        (404, r#"{"code":"account_not_opaque"}"#),
        (404, r#"{"code":"forbidden"}"#),
        (404, r#"{"error":"run_not_bound"}"#),
        (404, "not json"),
        (404, ""),
        (422, r#"{"code":"run_not_bound"}"#),
        (422, r#"{"code":"other"}"#),
        (400, r#"{"code":"run_not_bound"}"#),
        (400, r#"{"code":"account_not_opaque"}"#),
    ];
    for (status, body) in cases {
        set(&stub, status, body).await;
        assert_eq!(
            source.account(&run("r")).await,
            Err(AccountUnavailable),
            "{status} {body}"
        );
    }
}

#[tokio::test]
async fn an_answer_time_or_a_person_can_fix_is_unavailable() {
    let (source, stub) = start(Duration::from_secs(5)).await;
    for status in [301, 302, 401, 403, 408, 429, 500, 502, 503] {
        set(&stub, status, r#"{"accountId":"acct-1"}"#).await;
        assert_eq!(
            source.account(&run("r")).await,
            Err(AccountUnavailable),
            "{status}"
        );
    }
}

#[tokio::test]
async fn a_body_that_is_not_the_contract_is_unavailable_never_an_account() {
    let (source, stub) = start(Duration::from_secs(5)).await;
    let long = format!(r#"{{"accountId":"a","pad":"{}"}}"#, "x".repeat(MAX_BODY));
    for body in [
        "",
        "not json",
        "{}",
        r#"{"accountId":5}"#,
        r#"{"accountId":""}"#,
        // An e-mail is not an opaque id: it is never taken, whatever the broker says.
        r#"{"accountId":"person@example.com"}"#,
        r#"{"accountId":"has space"}"#,
        long.as_str(),
    ] {
        set(&stub, 200, body).await;
        assert_eq!(
            source.account(&run("r")).await,
            Err(AccountUnavailable),
            "{}",
            &body[..body.len().min(40)]
        );
    }
}

#[tokio::test]
async fn a_slow_or_absent_broker_is_unavailable() {
    let (source, stub) = start(Duration::from_millis(200)).await;
    stub.lock().await.delay = Duration::from_secs(2);
    assert_eq!(source.account(&run("r")).await, Err(AccountUnavailable));

    let gone = BrokerAccounts::new(
        &Url::parse("http://127.0.0.1:1/").unwrap(),
        Token::new("t").unwrap(),
        Duration::from_secs(1),
    )
    .unwrap();
    assert_eq!(gone.account(&run("r")).await, Err(AccountUnavailable));
}

/// The `AccountSource` conformance suite (ANR-1190): the broker passes every rule, with the stub in the state each rule
/// needs — an account, no account, and a broker that cannot answer.
#[tokio::test]
async fn the_account_source_conformance_suite_passes() {
    use aap_usage::testkit::accounts::{Case, check_accounts, check_no_account, check_unavailable};

    let (source, stub) = start(Duration::from_secs(5)).await;
    check_accounts(&source, &[Case::account(run("r1"), "acct-1")])
        .await
        .unwrap();
    // A run the broker does not know, and an agent pod, which the broker never asks about.
    set(&stub, 404, r#"{"code":"run_not_bound"}"#).await;
    check_no_account(
        &source,
        &[
            Case::none(run("r2")),
            Case::none(PodRef::Agent {
                namespace: "ns".into(),
                service: "coder".into(),
            }),
        ],
    )
    .await
    .unwrap();
    // The broker is down: an error, never `None` (the meter holds the minute).
    set(&stub, 500, "").await;
    check_unavailable(&source, &[Case::unavailable(run("r1"))])
        .await
        .unwrap();
}
