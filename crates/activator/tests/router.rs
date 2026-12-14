//! The activator's router over the `Memory` ports. The first four tests are the decisive ones of slice P3b (§21a):
//! a request while asleep is forwarded once after the wake, concurrent requests share one wake, a wake that never
//! completes is `503` with `Retry-After`, and the card is answered with no wake.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::time::Duration;

use aap_activator::{Activator, Outcome, Settings, StreamEnd};
use aap_ports::memory::{
    MemoryCards, MemoryUpstream, MemoryWaker, Scripted, Sequence, Step, WakeScript,
};
use aap_ports::{Card, RefusedReason, RuntimeId};
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use tower::ServiceExt;

const HOST: &str = "coder.team-a:8080";

fn agent() -> RuntimeId {
    RuntimeId::new("team-a", "coder")
}

struct Rig {
    waker: MemoryWaker,
    upstream: MemoryUpstream,
    cards: MemoryCards,
    activator: Activator<MemoryWaker, MemoryUpstream, MemoryCards>,
    app: Router,
    seq: Sequence,
}

fn rig(settings: Settings) -> Rig {
    let seq = Sequence::new();
    let waker = MemoryWaker::with_sequence(seq.clone());
    let upstream = MemoryUpstream::with_sequence(seq.clone());
    let cards = MemoryCards::new();
    let activator = Activator::new(waker.clone(), upstream.clone(), cards.clone(), settings);
    let app = activator.router();
    Rig {
        waker,
        upstream,
        cards,
        activator,
        app,
        seq,
    }
}

fn settings() -> Settings {
    Settings {
        wake_timeout: Duration::from_millis(150),
        retry_after_secs: 7,
        ..Settings::default()
    }
}

fn post(path: &str, body: &'static str) -> Request<Body> {
    Request::post(path)
        .header("host", HOST)
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap()
}

#[tokio::test(start_paused = true)]
async fn a_request_while_asleep_is_forwarded_once_after_the_wake() {
    let r = rig(settings());
    r.waker
        .script(&agent(), WakeScript::ReadyAfter(Duration::from_millis(50)));
    let res = r
        .app
        .clone()
        .oneshot(post("/a2a/v1/message:send", "{}"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(to_bytes(res.into_body(), 1024).await.unwrap(), "ok");
    assert_eq!(r.upstream.calls(), 1, "forwarded exactly once");
    assert_eq!(r.waker.calls(), 1);
    let completed = r.waker.completed();
    assert_eq!(completed.len(), 1);
    assert!(
        r.upstream.seen()[0].seq > completed[0],
        "the forward ({}) came after the wake completed ({})",
        r.upstream.seen()[0].seq,
        completed[0]
    );
}

#[tokio::test(start_paused = true)]
async fn a_second_concurrent_request_shares_the_one_wake() {
    let r = rig(settings());
    r.waker
        .script(&agent(), WakeScript::ReadyAfter(Duration::from_millis(80)));
    let (a, b) = tokio::join!(
        r.app
            .clone()
            .oneshot(post("/a2a/v1/message:send", "{\"n\":1}")),
        r.app
            .clone()
            .oneshot(post("/a2a/v1/message:send", "{\"n\":2}")),
    );
    assert_eq!(a.unwrap().status(), StatusCode::OK);
    assert_eq!(b.unwrap().status(), StatusCode::OK);
    assert_eq!(r.waker.calls(), 1, "one wake for two requests");
    assert_eq!(r.upstream.calls(), 2, "each request is forwarded once");
    let done = r.waker.completed()[0];
    assert!(r.upstream.seen().iter().all(|f| f.seq > done));
    let text = r.activator.metrics().render();
    assert!(
        text.contains("aap_activator_wakes_total{kind=\"shared\"} 1"),
        "{text}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_wake_that_never_completes_is_503_with_retry_after() {
    let r = rig(settings());
    r.waker.script(&agent(), WakeScript::Never);
    let res = r
        .app
        .clone()
        .oneshot(post("/a2a/v1/message:send", "{}"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(res.headers()["retry-after"], "7");
    assert_eq!(
        r.upstream.calls(),
        0,
        "nothing is forwarded to a half-started agent"
    );
    assert_eq!(r.activator.metrics().requests(Outcome::WakeTimeout), 1);
}

#[tokio::test(start_paused = true)]
async fn the_card_is_answered_with_no_wake() {
    let r = rig(settings());
    r.waker.script(&agent(), WakeScript::Never);
    r.cards.put(
        &agent(),
        Card {
            content_type: "application/a2a+json".into(),
            bytes: br#"{"name":"coder"}"#.to_vec(),
        },
    );
    let req = Request::get("/.well-known/agent-card.json")
        .header("host", HOST)
        .body(Body::empty())
        .unwrap();
    let res = r.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()["content-type"], "application/a2a+json");
    assert_eq!(
        to_bytes(res.into_body(), 1024).await.unwrap(),
        r#"{"name":"coder"}"#
    );
    assert_eq!(r.waker.calls(), 0, "the card needs no wake");
    assert_eq!(r.upstream.calls(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_body_over_the_cap_is_413_and_wakes_nothing() {
    let r = rig(Settings {
        max_body_bytes: 8,
        ..settings()
    });
    let res = r
        .app
        .clone()
        .oneshot(post("/x", "0123456789"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(
        r.waker.calls(),
        0,
        "an oversized request does not wake the agent"
    );
    assert_eq!(r.upstream.calls(), 0);
}

#[tokio::test(start_paused = true)]
async fn body_and_headers_reach_the_upstream_unchanged_and_hop_by_hop_headers_do_not() {
    let r = rig(settings());
    let req = Request::post("/a2a/v1/message:send?x=1")
        .header("host", HOST)
        .header("authorization", "Bearer t")
        .header("x-custom", "v")
        .header("connection", "x-private")
        .header("x-private", "1")
        .header("keep-alive", "timeout=5")
        .header("te", "trailers")
        .body(Body::from("payload"))
        .unwrap();
    r.app.clone().oneshot(req).await.unwrap();
    let seen = r.upstream.seen();
    let f = &seen[0];
    assert_eq!(f.agent, agent());
    assert_eq!(f.request.method, "POST");
    assert_eq!(f.request.path_and_query, "/a2a/v1/message:send?x=1");
    assert_eq!(f.request.body, b"payload");
    let has = |k: &str| f.request.headers.iter().any(|(n, _)| n == k);
    for kept in ["authorization", "x-custom", "host"] {
        assert!(has(kept), "{kept} is forwarded: {:?}", f.request.headers);
    }
    for dropped in ["connection", "x-private", "keep-alive", "te"] {
        assert!(
            !has(dropped),
            "{dropped} is dropped: {:?}",
            f.request.headers
        );
    }
}

#[tokio::test(start_paused = true)]
async fn the_agents_answer_comes_back_with_its_status_and_headers() {
    let r = rig(settings());
    r.upstream.answer(Scripted::whole(
        202,
        vec![
            ("x-task".into(), "t1".into()),
            ("connection".into(), "close".into()),
        ],
        b"accepted",
    ));
    let res = r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
    assert_eq!(res.status(), StatusCode::ACCEPTED);
    assert_eq!(res.headers()["x-task"], "t1");
    assert!(res.headers().get("connection").is_none());
    assert_eq!(to_bytes(res.into_body(), 1024).await.unwrap(), "accepted");
}

#[tokio::test(start_paused = true)]
async fn a_wake_that_ends_timed_out_is_503_with_retry_after() {
    let r = rig(settings());
    r.waker.script(&agent(), WakeScript::TimedOut);
    let res = r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(res.headers()["retry-after"], "7");
}

#[tokio::test(start_paused = true)]
async fn an_unreachable_operator_is_503() {
    let r = rig(settings());
    r.waker.script(&agent(), WakeScript::Fail);
    let res = r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(res.headers()["retry-after"], "7");
    assert_eq!(r.upstream.calls(), 0);
}

#[tokio::test(start_paused = true)]
async fn an_unreachable_agent_after_the_wake_is_502() {
    let r = rig(settings());
    r.upstream.break_upstream();
    let res = r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
    assert_eq!(res.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(r.upstream.calls(), 1, "a failed forward is not retried");
}

#[tokio::test(start_paused = true)]
async fn a_request_after_the_wake_ended_asks_again_and_other_agents_wake_apart() {
    let r = rig(settings());
    r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
    r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
    assert_eq!(r.waker.calls(), 2, "no flight outlives its answer");

    let other = Request::post("/x")
        .header("host", "agent2.team-a")
        .body(Body::empty())
        .unwrap();
    r.app.clone().oneshot(other).await.unwrap();
    assert_eq!(r.waker.calls_for(&RuntimeId::new("team-a", "agent2")), 1);
}

#[tokio::test(start_paused = true)]
async fn a_request_that_names_no_agent_is_400() {
    let r = rig(settings());
    let req = Request::post("/x").body(Body::empty()).unwrap();
    assert_eq!(
        r.app.clone().oneshot(req).await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
    let req = Request::post("/x")
        .header("host", "localhost")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        r.app.clone().oneshot(req).await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(r.waker.calls(), 0);
}

fn card_request(host: &str) -> Request<Body> {
    Request::get("/.well-known/agent-card.json")
        .header("host", host)
        .body(Body::empty())
        .unwrap()
}

const CARD: &[u8] = br#"{"name":"coder"}"#;

fn json() -> Vec<(String, String)> {
    vec![("content-type".into(), "application/json".into())]
}

/// AD-058 (3), amended by AD-087: a card that was never seen is not a `404`, it takes the wake path (wake, forward, keep the
/// answer), and a card that was seen is answered with no wake.
#[tokio::test(start_paused = true)]
async fn a_card_never_seen_takes_the_wake_path_and_the_answer_is_kept() {
    let r = rig(settings());
    r.waker
        .script(&agent(), WakeScript::ReadyAfter(Duration::from_millis(40)));
    r.upstream.answer(Scripted::whole(200, json(), CARD));

    let res = r.app.clone().oneshot(card_request(HOST)).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()["content-type"], "application/json");
    assert_eq!(to_bytes(res.into_body(), 1024).await.unwrap(), CARD);
    assert_eq!(r.waker.calls(), 1, "the agent was woken for its card");
    let seen = r.upstream.seen();
    assert_eq!(seen.len(), 1, "and asked once");
    assert_eq!(seen[0].request.method, "GET");
    assert_eq!(
        seen[0].request.path_and_query,
        "/.well-known/agent-card.json"
    );
    assert!(seen[0].seq > r.waker.completed()[0], "after the wake");

    // The card is kept: the next request is answered with no wake and no forward.
    let res = r.app.clone().oneshot(card_request(HOST)).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(to_bytes(res.into_body(), 1024).await.unwrap(), CARD);
    assert_eq!(r.waker.calls(), 1, "a card that was seen needs no wake");
    assert_eq!(r.upstream.calls(), 1);
    assert_eq!(r.activator.metrics().requests(Outcome::Forwarded), 1);
    assert_eq!(r.activator.metrics().requests(Outcome::Card), 1);
}

#[tokio::test(start_paused = true)]
async fn a_card_never_seen_for_an_agent_that_cannot_be_woken_is_the_wakes_refusal() {
    let r = rig(settings());
    for (why, status) in [
        (RefusedReason::Unknown, StatusCode::NOT_FOUND),
        (RefusedReason::Suspended, StatusCode::CONFLICT),
    ] {
        r.waker.script(&agent(), WakeScript::Refuse(why));
        let res = r.app.clone().oneshot(card_request(HOST)).await.unwrap();
        assert_eq!(res.status(), status, "{why:?}");
    }
    r.waker.script(&agent(), WakeScript::TimedOut);
    let res = r.app.clone().oneshot(card_request(HOST)).await.unwrap();
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(res.headers()["retry-after"], "7");
    assert_eq!(
        r.upstream.calls(),
        0,
        "nothing is forwarded to an agent that did not wake"
    );
}

#[tokio::test(start_paused = true)]
async fn only_a_card_the_agent_answered_with_200_is_kept() {
    let r = rig(settings());
    r.upstream
        .answer(Scripted::whole(500, json(), b"{\"error\":1}"));
    let res = r.app.clone().oneshot(card_request(HOST)).await.unwrap();
    assert_eq!(
        res.status(),
        StatusCode::INTERNAL_SERVER_ERROR,
        "the agent's answer, as it is"
    );
    assert_eq!(
        to_bytes(res.into_body(), 1024).await.unwrap(),
        "{\"error\":1}"
    );
    // Nothing was kept, so the next request wakes and asks again.
    r.upstream.answer(Scripted::whole(200, json(), CARD));
    let res = r.app.clone().oneshot(card_request(HOST)).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(r.waker.calls(), 2);
    assert_eq!(r.upstream.calls(), 2);
    // A `HEAD` is forwarded as a `HEAD` and keeps nothing.
    let other = "other.team-a:8080";
    let head = Request::head("/.well-known/agent-card.json")
        .header("host", other)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        r.app.clone().oneshot(head).await.unwrap().status(),
        StatusCode::OK
    );
    assert_eq!(r.upstream.seen().last().unwrap().request.method, "HEAD");
    let res = r.app.clone().oneshot(card_request(other)).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        r.upstream.calls(),
        4,
        "the HEAD kept no card: the GET went to the agent"
    );
}

#[tokio::test(start_paused = true)]
async fn a_card_over_its_cap_is_502_and_is_not_kept() {
    let r = rig(Settings {
        max_card_bytes: 8,
        ..settings()
    });
    r.upstream.answer(Scripted::whole(200, json(), CARD));
    let res = r.app.clone().oneshot(card_request(HOST)).await.unwrap();
    assert_eq!(res.status(), StatusCode::BAD_GATEWAY);
    let res = r.app.clone().oneshot(card_request(HOST)).await.unwrap();
    assert_eq!(res.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(r.waker.calls(), 2, "nothing was kept");
}

#[tokio::test(start_paused = true)]
async fn a_host_in_another_namespace_is_400_when_the_activator_serves_one() {
    let r = rig(Settings {
        namespace: Some("team-a".into()),
        ..settings()
    });
    let res = r
        .app
        .clone()
        .oneshot(card_request("coder.team-b:8080"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let req = Request::post("/x")
        .header("host", "coder.team-b")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        r.app.clone().oneshot(req).await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(r.waker.calls(), 0, "no wake, so no call to the API");
    assert_eq!(
        r.app
            .clone()
            .oneshot(post("/x", "{}"))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
}

#[tokio::test(start_paused = true)]
async fn a_post_to_the_card_path_is_not_a_card() {
    let r = rig(settings());
    let res = r
        .app
        .clone()
        .oneshot(post("/.well-known/agent-card.json", "{}"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(r.waker.calls(), 1, "only GET and HEAD are cards");
}

#[tokio::test(start_paused = true)]
async fn an_unreadable_card_source_is_503_with_retry_after() {
    let r = rig(settings());
    r.cards.break_source();
    let req = Request::get("/.well-known/agent-card.json")
        .header("host", HOST)
        .body(Body::empty())
        .unwrap();
    let res = r.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(res.headers()["retry-after"], "7");
}

#[tokio::test(start_paused = true)]
async fn a_refused_wake_is_404_for_an_unknown_agent_and_409_for_a_suspended_one_with_no_retry_after()
 {
    let r = rig(settings());
    for (why, status) in [
        (RefusedReason::Unknown, StatusCode::NOT_FOUND),
        (RefusedReason::Suspended, StatusCode::CONFLICT),
    ] {
        r.waker.script(&agent(), WakeScript::Refuse(why));
        let res = r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
        assert_eq!(res.status(), status, "{why:?}");
        assert!(
            res.headers().get("retry-after").is_none(),
            "{why:?} is not worth retrying"
        );
    }
    assert_eq!(r.upstream.calls(), 0);
}

#[tokio::test(start_paused = true)]
async fn the_default_wake_deadline_is_the_crds_maximum() {
    // `scaling.wakeTimeout` is at most 5m (crates/api/src/service.rs): the router's cap must not cut an agent short.
    assert_eq!(Settings::default().wake_timeout, Duration::from_secs(300));
}

#[tokio::test(start_paused = true)]
async fn the_forward_comes_after_the_wake_completes_and_the_wake_after_the_request_arrived() {
    let r = rig(settings());
    r.waker
        .script(&agent(), WakeScript::ReadyAfter(Duration::from_millis(100)));
    let arrived = r.seq.next();
    let res = r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let done = r.waker.completed()[0];
    let forwarded = r.upstream.seen()[0].seq;
    assert!(
        arrived < done && done < forwarded,
        "arrived {arrived} < wake done {done} < forward {forwarded}"
    );
}

// ---- host identity (provisional, ANR-Q135)

fn host_req(host: &str) -> Request<Body> {
    Request::post("/x")
        .header("host", host)
        .body(Body::empty())
        .unwrap()
}

#[tokio::test(start_paused = true)]
async fn without_a_suffix_only_name_dot_namespace_is_an_agent() {
    let r = rig(settings());
    assert_eq!(
        r.app
            .clone()
            .oneshot(host_req("coder.team-a"))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    for bad in [
        "coder.team-a.svc.cluster.local",
        "coder.team-a.evil.example",
        "-coder.team-a",
        "coder.team-a-",
    ] {
        assert_eq!(
            r.app.clone().oneshot(host_req(bad)).await.unwrap().status(),
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }
    assert_eq!(r.waker.calls(), 1);
}

#[tokio::test(start_paused = true)]
async fn with_a_suffix_the_host_must_end_exactly_with_it() {
    let r = rig(Settings {
        host_suffix: Some("svc.cluster.local".into()),
        ..settings()
    });
    let ok = r
        .app
        .clone()
        .oneshot(host_req("coder.team-a.svc.cluster.local:8080"))
        .await
        .unwrap();
    assert_eq!(ok.status(), StatusCode::OK);
    for bad in [
        "coder.team-a.evil.example",
        "coder.team-a",
        "coder.team-a.svc.cluster.local.evil.example",
    ] {
        assert_eq!(
            r.app.clone().oneshot(host_req(bad)).await.unwrap().status(),
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }
    assert_eq!(r.waker.calls(), 1, "a refused host wakes nothing");
}

// ---- the in-flight limit

#[tokio::test(start_paused = true)]
async fn past_max_in_flight_a_request_is_503_with_retry_after_and_starts_no_wake() {
    let r = rig(Settings {
        max_in_flight: 1,
        wake_timeout: Duration::from_secs(5),
        ..settings()
    });
    r.waker
        .script(&agent(), WakeScript::ReadyAfter(Duration::from_millis(200)));
    let other = Request::post("/x")
        .header("host", "other.team-a")
        .body(Body::empty())
        .unwrap();
    let first = r.app.clone().oneshot(post("/x", "{}"));
    let second = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        r.app.clone().oneshot(other).await
    };
    let (a, b) = tokio::join!(first, second);
    assert_eq!(a.unwrap().status(), StatusCode::OK);
    let b = b.unwrap();
    assert_eq!(b.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(b.headers()["retry-after"], "7");
    assert_eq!(
        r.waker.calls_for(&RuntimeId::new("team-a", "other")),
        0,
        "a shed request starts no wake"
    );
    assert_eq!(r.activator.metrics().requests(Outcome::Shed), 1);
    // The permit came back.
    assert_eq!(
        r.app
            .clone()
            .oneshot(post("/x", "{}"))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
}

// ---- timeouts

#[tokio::test(start_paused = true)]
async fn an_upstream_that_never_answers_is_504_at_the_forward_timeout() {
    let r = rig(Settings {
        forward_timeout: Duration::from_millis(100),
        ..settings()
    });
    r.upstream.hang();
    // An outer bound, so that a missing forward timeout fails this test at once and does not hang it.
    let res = tokio::time::timeout(
        Duration::from_secs(2),
        r.app.clone().oneshot(post("/x", "{}")),
    )
    .await
    .expect("no 504 within 2s")
    .unwrap();
    assert_eq!(res.status(), StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(r.upstream.calls(), 1, "not retried");
    assert_eq!(r.activator.metrics().requests(Outcome::UpstreamTimeout), 1);
}

/// One request over a real socket, so that the body can be slow or chunked. Returns the status line. It waits for the server's
/// answer and does not sleep: the only clock is the generous bound (10 s, against the tens of milliseconds the settings of the
/// tests use) that keeps a bug from hanging the test.
async fn raw(app: Router, request: &[u8]) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(request).await.unwrap();
    let mut buf = vec![0u8; 512];
    let n = tokio::time::timeout(Duration::from_secs(10), s.read(&mut buf))
        .await
        .unwrap()
        .unwrap();
    String::from_utf8_lossy(&buf[..n])
        .lines()
        .next()
        .unwrap_or_default()
        .to_owned()
}

#[tokio::test]
async fn a_body_that_stalls_is_408_at_the_body_read_timeout() {
    let r = rig(Settings {
        body_read_timeout: Duration::from_millis(200),
        ..settings()
    });
    // Ten bytes are promised, three are sent.
    let status = raw(
        r.app.clone(),
        b"POST /x HTTP/1.1\r\nHost: coder.team-a\r\nContent-Length: 10\r\n\r\nabc",
    )
    .await;
    assert!(status.contains("408"), "{status}");
    assert_eq!(r.waker.calls(), 0, "a stalled body wakes nothing");
}

// ---- the cap, both paths

#[tokio::test(start_paused = true)]
async fn a_declared_content_length_over_the_cap_is_413_before_anything_is_read() {
    let r = rig(Settings {
        max_body_bytes: 8,
        ..settings()
    });
    let req = Request::post("/x")
        .header("host", HOST)
        .header("content-length", "9")
        .body(Body::empty())
        .unwrap();
    let res = r.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(r.waker.calls(), 0);
    let bad = Request::post("/x")
        .header("host", HOST)
        .header("content-length", "x")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        r.app.clone().oneshot(bad).await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
}

/// Pins the fallback's text matching (`read_body`): a chunked body has no `Content-Length`, so only axum's limit error says it
/// is too large. If axum changes its text this fails.
#[tokio::test]
async fn a_body_over_the_cap_with_no_content_length_is_413() {
    let r = rig(Settings {
        max_body_bytes: 8,
        ..settings()
    });
    let status = raw(
        r.app.clone(),
        b"POST /x HTTP/1.1\r\nHost: coder.team-a\r\nTransfer-Encoding: chunked\r\n\r\n14\r\n01234567890123456789\r\n0\r\n\r\n"
    )
    .await;
    assert!(status.contains("413"), "{status}");
    assert_eq!(r.waker.calls(), 0);
}

// ---- metrics and status

#[tokio::test(start_paused = true)]
async fn a_card_source_error_has_its_own_outcome_and_an_invalid_upstream_status_is_502() {
    let r = rig(settings());
    r.cards.break_source();
    let req = Request::get("/.well-known/agent-card.json")
        .header("host", HOST)
        .body(Body::empty())
        .unwrap();
    r.app.clone().oneshot(req).await.unwrap();
    r.cards.mend();
    assert_eq!(r.activator.metrics().requests(Outcome::CardUnavailable), 1);

    r.upstream.answer(Scripted::whole(42, vec![], &[]));
    let res = r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
    assert_eq!(res.status(), StatusCode::BAD_GATEWAY);
}

// ---- headers are matched without regard to case, in both directions

#[tokio::test(start_paused = true)]
async fn hop_by_hop_headers_are_dropped_from_the_answer_whatever_their_case() {
    let r = rig(settings());
    let h = |k: &str, v: &str| (k.to_owned(), v.to_owned());
    r.upstream.answer(Scripted::whole(
        200,
        vec![
            h("Connection", " X-Secret , keep-alive"),
            h("X-Secret", "s"),
            h("Transfer-Encoding", "chunked"),
            h("Keep-Alive", "timeout=5"),
            h("Upgrade", "h2c"),
            h("X-Kept", "y"),
        ],
        b"ok",
    ));
    let res = r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
    for gone in [
        "connection",
        "x-secret",
        "transfer-encoding",
        "keep-alive",
        "upgrade",
    ] {
        assert!(
            res.headers().get(gone).is_none(),
            "{gone} reached the client: {:?}",
            res.headers()
        );
    }
    assert_eq!(res.headers()["x-kept"], "y");
}

#[tokio::test(start_paused = true)]
async fn the_tokens_a_request_connection_header_names_are_trimmed_and_dropped() {
    let r = rig(settings());
    let req = Request::post("/x")
        .header("host", HOST)
        .header("Connection", "  X-Private ,Keep-Alive")
        .header("X-Private", "1")
        .header("x-kept", "y")
        .body(Body::empty())
        .unwrap();
    r.app.clone().oneshot(req).await.unwrap();
    let seen = r.upstream.seen();
    let names: Vec<&str> = seen[0]
        .request
        .headers
        .iter()
        .map(|(k, _)| k.as_str())
        .collect();
    assert!(
        !names.contains(&"x-private") && !names.contains(&"connection"),
        "{names:?}"
    );
    assert!(names.contains(&"x-kept"));
}

// ---- Content-Length as RFC 9110 §8.6 has it

fn with_lengths(values: &[&str]) -> Request<Body> {
    let mut b = Request::post("/x").header("host", HOST);
    for v in values {
        b = b.header("content-length", *v);
    }
    b.body(Body::empty()).unwrap()
}

#[tokio::test(start_paused = true)]
async fn content_length_is_read_strictly() {
    let r = rig(Settings {
        max_body_bytes: 8,
        ..settings()
    });
    let status = |values: &'static [&'static str]| {
        let app = r.app.clone();
        async move { app.oneshot(with_lengths(values)).await.unwrap().status() }
    };
    assert_eq!(
        status(&["8", "99"]).await,
        StatusCode::BAD_REQUEST,
        "two different fields"
    );
    assert_eq!(
        status(&["8, 99"]).await,
        StatusCode::BAD_REQUEST,
        "a list that differs"
    );
    assert_eq!(status(&["+9"]).await, StatusCode::BAD_REQUEST);
    assert_eq!(status(&["-1"]).await, StatusCode::BAD_REQUEST);
    assert_eq!(status(&["1 2"]).await, StatusCode::BAD_REQUEST);
    assert_eq!(status(&[""]).await, StatusCode::BAD_REQUEST);
    assert_eq!(
        status(&["0009"]).await,
        StatusCode::PAYLOAD_TOO_LARGE,
        "leading zeros are read as 9"
    );
    assert_eq!(
        status(&["99999999999999999999999"]).await,
        StatusCode::PAYLOAD_TOO_LARGE,
        "beyond u64"
    );
    assert_eq!(
        status(&["9", "9"]).await,
        StatusCode::PAYLOAD_TOO_LARGE,
        "identical fields"
    );
    assert_eq!(r.waker.calls(), 0, "none of them wakes anything");
}

// ---- Host case and the root dot

#[tokio::test(start_paused = true)]
async fn host_case_and_one_trailing_dot_are_normalised() {
    let r = rig(settings());
    for ok in ["CODER.team-a", "coder.team-a.", "Coder.Team-A:8080"] {
        assert_eq!(
            r.app.clone().oneshot(host_req(ok)).await.unwrap().status(),
            StatusCode::OK,
            "{ok}"
        );
    }
    assert_eq!(
        r.waker.calls_for(&agent()),
        3,
        "all three are the one agent"
    );
    assert_eq!(
        r.app
            .clone()
            .oneshot(host_req("coder.team-a.."))
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );

    let sfx = rig(Settings {
        host_suffix: Some(".SVC.Cluster.Local".into()),
        ..settings()
    });
    for ok in [
        "Coder.team-a.svc.cluster.local",
        "coder.team-a.SVC.CLUSTER.LOCAL.",
        "coder.team-a.svc.cluster.local",
    ] {
        assert_eq!(
            sfx.app
                .clone()
                .oneshot(host_req(ok))
                .await
                .unwrap()
                .status(),
            StatusCode::OK,
            "{ok}"
        );
    }
    assert_eq!(
        sfx.app
            .clone()
            .oneshot(host_req("coder.team-a.evil.example"))
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
}

// ---- a body exactly at the cap passes, on both paths

#[tokio::test(start_paused = true)]
async fn a_body_exactly_at_the_cap_passes_with_a_content_length() {
    let r = rig(Settings {
        max_body_bytes: 8,
        ..settings()
    });
    let req = Request::post("/x")
        .header("host", HOST)
        .header("content-length", "8")
        .body(Body::from("01234567"))
        .unwrap();
    assert_eq!(
        r.app.clone().oneshot(req).await.unwrap().status(),
        StatusCode::OK
    );
    assert_eq!(r.upstream.seen()[0].request.body, b"01234567");
    let over = Request::post("/x")
        .header("host", HOST)
        .body(Body::from("012345678"))
        .unwrap();
    assert_eq!(
        r.app.clone().oneshot(over).await.unwrap().status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
}

#[tokio::test]
async fn a_chunked_body_exactly_at_the_cap_passes() {
    let r = rig(Settings {
        max_body_bytes: 8,
        ..settings()
    });
    let status = raw(
        r.app.clone(),
        b"POST /x HTTP/1.1\r\nHost: coder.team-a\r\nTransfer-Encoding: chunked\r\n\r\n8\r\n01234567\r\n0\r\n\r\n",
    )
    .await;
    assert!(status.contains("200"), "{status}");
    assert_eq!(r.upstream.seen()[0].request.body, b"01234567");
}

#[tokio::test(start_paused = true)]
async fn an_upstream_content_length_is_dropped_whatever_its_case() {
    let r = rig(settings());
    for spelling in ["Content-Length", "CONTENT-LENGTH", "content-length"] {
        r.upstream.answer(Scripted::whole(
            200,
            vec![(spelling.to_owned(), "999".to_owned())],
            b"ok",
        ));
        let res = r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
        let lengths: Vec<_> = res.headers().get_all("content-length").iter().collect();
        // The body is streamed, so no length is promised, and the agent's own (here a wrong one) is not passed on.
        assert!(lengths.is_empty(), "{spelling}: {lengths:?}");
        assert_eq!(to_bytes(res.into_body(), 16).await.unwrap(), "ok");
    }
}

// ---- the answer is streamed

fn chunk(s: &str) -> Step {
    Step::Chunk(s.as_bytes().to_vec())
}

/// The decisive streaming test: the client has the first chunk while the second does not exist yet.
#[tokio::test(start_paused = true)]
async fn the_first_chunk_reaches_the_client_before_the_second_is_produced() {
    use futures::StreamExt;
    let r = rig(settings());
    r.upstream.answer(Scripted {
        status: 200,
        headers: vec![("content-type".into(), "text/event-stream".into())],
        steps: vec![
            chunk("one"),
            Step::Wait(Duration::from_secs(10)),
            chunk("two"),
        ],
    });
    let res = r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()["content-type"], "text/event-stream");
    assert!(
        res.headers().get("content-length").is_none(),
        "a streamed answer promises no length"
    );
    assert!(
        r.upstream.produced().is_empty(),
        "nothing is read ahead of the client"
    );
    let mut body = res.into_body().into_data_stream();
    let first = body.next().await.unwrap().unwrap();
    assert_eq!(first, "one");
    assert_eq!(
        r.upstream.produced().len(),
        1,
        "the second chunk does not exist when the client holds the first"
    );
    let second = body.next().await.unwrap().unwrap();
    assert_eq!(second, "two");
    let produced = r.upstream.produced();
    assert!(produced[0] < produced[1]);
    assert!(
        body.next().await.is_none(),
        "the stream ends when the agent's does"
    );
}

#[tokio::test(start_paused = true)]
async fn a_stalled_stream_ends_at_the_idle_timeout_and_is_counted() {
    use futures::StreamExt;
    let r = rig(Settings {
        stream_idle_timeout: Duration::from_millis(50),
        ..settings()
    });
    r.upstream.answer(Scripted {
        status: 200,
        headers: vec![],
        steps: vec![chunk("a"), Step::Never],
    });
    let res = r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
    let mut body = res.into_body().into_data_stream();
    assert_eq!(body.next().await.unwrap().unwrap(), "a");
    assert!(body.next().await.unwrap().is_err(), "the connection ends");
    assert!(body.next().await.is_none());
    assert_eq!(r.activator.metrics().stream_ends(StreamEnd::Idle), 1);
    assert_eq!(
        r.activator.metrics().requests(Outcome::Forwarded),
        1,
        "the head was a forward"
    );
}

#[tokio::test(start_paused = true)]
async fn an_error_in_the_stream_ends_it_and_is_counted() {
    use futures::StreamExt;
    let r = rig(settings());
    r.upstream.answer(Scripted {
        status: 200,
        headers: vec![],
        steps: vec![chunk("a"), Step::Fail, chunk("never")],
    });
    let res = r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
    let mut body = res.into_body().into_data_stream();
    assert_eq!(body.next().await.unwrap().unwrap(), "a");
    assert!(body.next().await.unwrap().is_err());
    assert!(body.next().await.is_none(), "nothing after the error");
    assert_eq!(r.activator.metrics().stream_ends(StreamEnd::Failed), 1);
}

#[tokio::test(start_paused = true)]
async fn the_permit_is_held_while_streaming_and_released_when_the_client_drops_the_answer() {
    use futures::StreamExt;
    let r = rig(Settings {
        max_in_flight: 1,
        ..settings()
    });
    r.upstream.answer(Scripted {
        status: 200,
        headers: vec![],
        steps: vec![chunk("a"), Step::Never],
    });
    let res = r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
    let mut body = res.into_body().into_data_stream();
    assert_eq!(body.next().await.unwrap().unwrap(), "a");
    let shed = r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
    assert_eq!(
        shed.status(),
        StatusCode::SERVICE_UNAVAILABLE,
        "the stream still holds the permit"
    );
    assert_eq!(shed.headers()["retry-after"], "7");
    drop(body);
    let later = r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
    assert_eq!(
        later.status(),
        StatusCode::OK,
        "the permit came back when the client went away"
    );
}

#[tokio::test(start_paused = true)]
async fn the_permit_is_released_when_the_stream_ends() {
    let r = rig(Settings {
        max_in_flight: 1,
        ..settings()
    });
    r.upstream.answer(Scripted::chunks(&[b"a", b"b"]));
    let res = r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
    assert_eq!(to_bytes(res.into_body(), 16).await.unwrap(), "ab");
    assert_eq!(
        r.app
            .clone()
            .oneshot(post("/x", "{}"))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
}

/// The first test above cannot tell a lazy body from a pump that reads ahead into a channel, because its `Wait(10s)` stalls the
/// pump too. Back-to-back chunks can: a pump would have produced all three before the client asked for the second.
#[tokio::test(start_paused = true)]
async fn nothing_is_read_ahead_of_the_client_even_when_the_chunks_are_ready() {
    use futures::StreamExt;
    let r = rig(settings());
    r.upstream.answer(Scripted::chunks(&[b"a", b"b", b"c"]));
    let res = r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
    let mut body = res.into_body().into_data_stream();
    assert_eq!(body.next().await.unwrap().unwrap(), "a");
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        r.upstream.produced().len(),
        1,
        "a reader ahead of the client would have produced b and c"
    );
    assert_eq!(body.next().await.unwrap().unwrap(), "b");
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
    assert_eq!(r.upstream.produced().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn each_stream_is_counted_once_by_how_it_ended_and_a_client_that_leaves_is_abandoned() {
    use futures::StreamExt;
    let r = rig(settings());
    let m = r.activator.metrics();
    // complete
    r.upstream.answer(Scripted::chunks(&[b"a"]));
    let res = r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
    assert_eq!(to_bytes(res.into_body(), 16).await.unwrap(), "a");
    assert_eq!(m.stream_ends(StreamEnd::Complete), 1);
    // abandoned after chunk 1
    r.upstream.answer(Scripted {
        status: 200,
        headers: vec![],
        steps: vec![chunk("a"), Step::Never],
    });
    let res = r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
    let mut body = res.into_body().into_data_stream();
    assert_eq!(body.next().await.unwrap().unwrap(), "a");
    assert_eq!(m.stream_ends(StreamEnd::Abandoned), 0, "still being read");
    drop(body);
    assert_eq!(m.stream_ends(StreamEnd::Abandoned), 1);
    // a request is `forwarded` once each, whatever its stream did
    assert_eq!(m.requests(Outcome::Forwarded), 2);
    let text = m.render();
    assert!(
        text.contains("aap_activator_stream_ends_total{end=\"complete\"} 1"),
        "{text}"
    );
    assert!(
        text.contains("aap_activator_stream_ends_total{end=\"abandoned\"} 1"),
        "{text}"
    );
    assert!(
        !text.contains("stream_idle"),
        "no stream outcome in the request series: {text}"
    );
}

fn ticking(n: usize) -> Scripted {
    // A chunk now and then one every 4 s: never idle for `stream_idle_timeout`, never complete in the time the tests allow.
    let mut steps = vec![chunk("t")];
    for _ in 0..n {
        steps.push(Step::Wait(Duration::from_secs(4)));
        steps.push(chunk("t"));
    }
    Scripted {
        status: 200,
        headers: vec![],
        steps,
    }
}

#[tokio::test(start_paused = true)]
async fn a_stream_that_never_goes_idle_ends_at_max_stream_duration_and_frees_its_permit() {
    use futures::StreamExt;
    let r = rig(Settings {
        max_in_flight: 1,
        max_stream_duration: Some(Duration::from_secs(10)),
        ..settings()
    });
    r.upstream.answer(ticking(100));
    let started = tokio::time::Instant::now();
    let res = r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
    let mut body = res.into_body().into_data_stream();
    let mut chunks = 0;
    while let Some(item) = body.next().await {
        if item.is_err() {
            break;
        }
        chunks += 1;
    }
    let took = started.elapsed();
    assert_eq!(
        chunks, 3,
        "chunks at 0, 4 and 8 s; the next would be at 12 s"
    );
    assert!(
        took >= Duration::from_secs(10) && took < Duration::from_secs(12),
        "{took:?}"
    );
    assert_eq!(r.activator.metrics().stream_ends(StreamEnd::MaxDuration), 1);
    assert_eq!(r.activator.metrics().stream_ends(StreamEnd::Idle), 0);
    // The permit is free: with `max_in_flight` 1 a second request is served, not shed.
    assert_eq!(
        r.app
            .clone()
            .oneshot(post("/x", "{}"))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
}

#[tokio::test(start_paused = true)]
async fn without_max_stream_duration_the_same_stream_runs_past_ten_seconds() {
    use futures::StreamExt;
    let r = rig(settings());
    assert_eq!(Settings::default().max_stream_duration, None);
    r.upstream.answer(ticking(6));
    let started = tokio::time::Instant::now();
    let res = r.app.clone().oneshot(post("/x", "{}")).await.unwrap();
    let all: Vec<_> = res.into_body().into_data_stream().collect().await;
    assert_eq!(all.len(), 7);
    assert!(all.iter().all(Result::is_ok));
    assert!(started.elapsed() >= Duration::from_secs(24));
    assert_eq!(r.activator.metrics().stream_ends(StreamEnd::Complete), 1);
    assert_eq!(r.activator.metrics().stream_ends(StreamEnd::MaxDuration), 0);
}

// R5a (AD-059): the routing step. A service with release channels goes to the revision its request names.

mod releases {
    use std::collections::BTreeMap;

    use aap_activator::{Activator, Outcome, Settings};
    use aap_ports::memory::{MemoryCards, MemoryReleases, MemoryUpstream, MemoryWaker};
    use aap_ports::{RELEASE_CHANNELS_URI, ReleaseMap, Route};
    use axum::Router;
    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    use super::{HOST, agent};

    struct Rig {
        waker: MemoryWaker,
        upstream: MemoryUpstream,
        releases: MemoryReleases,
        metrics: std::sync::Arc<aap_activator::ActivatorMetrics>,
        app: Router,
    }

    fn rig() -> Rig {
        let (waker, upstream, releases) = (
            MemoryWaker::new(),
            MemoryUpstream::new(),
            MemoryReleases::new(),
        );
        let map = ReleaseMap::new(
            "production",
            BTreeMap::from([
                ("production".to_owned(), "coder-r1".to_owned()),
                ("staging".to_owned(), "coder-r2".to_owned()),
            ]),
            vec!["coder-r2".to_owned(), "coder-r1".to_owned()],
        )
        .unwrap();
        releases.put(&agent(), map);
        let activator = Activator::with_releases(
            waker.clone(),
            upstream.clone(),
            MemoryCards::new(),
            releases.clone(),
            Settings::default(),
        );
        let (metrics, app) = (activator.metrics(), activator.router());
        Rig {
            waker,
            upstream,
            releases,
            metrics,
            app,
        }
    }

    fn call(activated: bool, body: String) -> Request<Body> {
        let mut r = Request::post("/a2a/v1/message:send").header("host", HOST);
        if activated {
            r = r.header("a2a-extensions", format!("x, {RELEASE_CHANNELS_URI}"));
        }
        r.body(Body::from(body)).unwrap()
    }

    fn naming(release: &str) -> String {
        serde_json::json!({
            "message": { "metadata": { RELEASE_CHANNELS_URI: { "release": release } } }
        })
        .to_string()
    }

    async fn routed(r: &Rig, req: Request<Body>) -> (StatusCode, Option<Route>) {
        let res = r.app.clone().oneshot(req).await.unwrap();
        let route = r.upstream.seen().last().map(|f| f.route.clone());
        (res.status(), route)
    }

    fn revision(name: &str) -> Option<Route> {
        Some(Route::Revision(name.to_owned()))
    }

    #[tokio::test]
    async fn a_channel_goes_to_the_revision_it_names() {
        let r = rig();
        let got = routed(&r, call(true, naming("staging"))).await;
        assert_eq!(got, (StatusCode::OK, revision("coder-r2")));
    }

    #[tokio::test]
    async fn an_exact_revision_goes_to_that_revision() {
        let r = rig();
        let got = routed(&r, call(true, naming("coder-r1"))).await;
        assert_eq!(got, (StatusCode::OK, revision("coder-r1")));
    }

    #[tokio::test]
    async fn a_request_that_names_nothing_goes_to_the_default_channel() {
        let r = rig();
        assert_eq!(
            routed(&r, call(true, "{}".to_owned())).await,
            (StatusCode::OK, revision("coder-r1"))
        );
        assert_eq!(
            routed(&r, call(true, "not json".to_owned())).await,
            (StatusCode::OK, revision("coder-r1"))
        );
    }

    #[tokio::test]
    async fn a_release_is_ignored_when_the_extension_is_not_activated() {
        let r = rig();
        let got = routed(&r, call(false, naming("staging"))).await;
        assert_eq!(got, (StatusCode::OK, revision("coder-r1")));
    }

    #[tokio::test]
    async fn the_release_may_sit_in_json_rpc_params() {
        let r = rig();
        let body = serde_json::json!({
            "jsonrpc": "2.0",
            "params": { "message": { "metadata": { RELEASE_CHANNELS_URI: { "release": "staging" } } } }
        })
        .to_string();
        let got = routed(&r, call(true, body)).await;
        assert_eq!(got, (StatusCode::OK, revision("coder-r2")));
    }

    #[tokio::test]
    async fn an_unknown_release_is_refused_naming_it_and_wakes_nothing() {
        let r = rig();
        let res = r
            .app
            .clone()
            .oneshot(call(true, naming("canary\"x")))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let body: serde_json::Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["error"], "unknown_release");
        assert_eq!(body["release"], "canary\"x");
        assert_eq!(r.upstream.calls(), 0, "never replaced by the default");
        assert_eq!(r.waker.calls(), 0);
        assert_eq!(r.metrics.requests(Outcome::UnknownRelease), 1);
        assert_eq!(r.metrics.requests(Outcome::BadRequest), 0);
    }

    #[tokio::test]
    async fn a_release_that_is_not_a_string_is_refused() {
        let r = rig();
        let body = serde_json::json!({
            "message": { "metadata": { RELEASE_CHANNELS_URI: { "release": 7 } } }
        })
        .to_string();
        let (status, _) = routed(&r, call(true, body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(r.upstream.calls(), 0);
        assert_eq!(r.metrics.requests(Outcome::BadRelease), 1);
        assert_eq!(r.metrics.requests(Outcome::BadRequest), 0);
    }

    #[tokio::test]
    async fn channels_that_cannot_be_read_are_503_and_never_the_default() {
        let r = rig();
        r.releases.break_source();
        let res = r
            .app
            .clone()
            .oneshot(call(true, naming("staging")))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(res.headers().contains_key("retry-after"));
        assert_eq!(r.upstream.calls(), 0);
        assert_eq!(r.metrics.requests(Outcome::ReleasesUnavailable), 1);
        assert_eq!(r.metrics.requests(Outcome::WakeFailed), 0);
        let text = r.metrics.render();
        assert!(
            text.contains("aap_activator_requests_total{outcome=\"releases_unavailable\"} 1"),
            "{text}"
        );
    }

    #[tokio::test]
    async fn a_service_without_channels_keeps_the_default_route() {
        let r = rig();
        let req = Request::post("/a2a/v1/message:send")
            .header("host", "other.team-a")
            .header("a2a-extensions", RELEASE_CHANNELS_URI)
            .body(Body::from(naming("staging")))
            .unwrap();
        assert_eq!(
            routed(&r, req).await,
            (StatusCode::OK, Some(Route::Default))
        );
    }

    /// A waker that says which route each wake was for, and takes a moment, so concurrent requests overlap.
    #[derive(Clone, Default)]
    struct RouteWaker {
        calls: std::sync::Arc<tokio::sync::Mutex<Vec<Route>>>,
    }

    impl aap_ports::Waker for RouteWaker {
        async fn wake(
            &self,
            _agent: &aap_ports::RuntimeId,
        ) -> Result<aap_ports::WakeOutcome, aap_ports::WakeError> {
            panic!("the activator wakes by route");
        }

        async fn wake_route(
            &self,
            _agent: &aap_ports::RuntimeId,
            route: &Route,
        ) -> Result<aap_ports::WakeOutcome, aap_ports::WakeError> {
            self.calls.lock().await.push(route.clone());
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            Ok(aap_ports::WakeOutcome::Ready)
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_wake_is_one_per_revision_not_one_per_service() {
        let base = rig();
        let waker = RouteWaker::default();
        let activator = Activator::with_releases(
            waker.clone(),
            base.upstream.clone(),
            MemoryCards::new(),
            base.releases.clone(),
            Settings::default(),
        );
        let app = activator.router();
        let (a, b, c) = tokio::join!(
            app.clone().oneshot(call(true, naming("production"))),
            app.clone().oneshot(call(true, "{}".to_owned())),
            app.clone().oneshot(call(true, naming("staging"))),
        );
        for res in [a, b, c] {
            assert_eq!(res.unwrap().status(), StatusCode::OK);
        }
        let mut calls = waker.calls.lock().await.clone();
        calls.sort_by_key(|r| format!("{r:?}"));
        assert_eq!(
            calls,
            [
                Route::Revision("coder-r1".to_owned()),
                Route::Revision("coder-r2".to_owned())
            ],
            "the default channel and `production` share the wake of r1, `staging` wakes r2 on its own"
        );
    }

    fn json_ct() -> Vec<(String, String)> {
        vec![("content-type".into(), "application/json".into())]
    }

    async fn body_of(res: axum::response::Response) -> Vec<u8> {
        to_bytes(res.into_body(), 1 << 20).await.unwrap().to_vec()
    }

    fn echoed(doc: &serde_json::Value) -> &serde_json::Value {
        &doc["result"]["metadata"][RELEASE_CHANNELS_URI]
    }

    #[tokio::test]
    async fn the_answer_says_what_was_asked_and_which_revision_served() {
        let r = rig();
        r.upstream.answer(aap_ports::memory::Scripted::whole(
            200,
            json_ct(),
            br#"{"jsonrpc":"2.0","id":1,"result":{"id":"t","status":{"state":"submitted"}}}"#,
        ));
        let res = r
            .app
            .clone()
            .oneshot(call(true, naming("staging")))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let doc: serde_json::Value = serde_json::from_slice(&body_of(res).await).unwrap();
        assert_eq!(
            echoed(&doc),
            &serde_json::json!({"requested": "staging", "revision": "coder-r2"})
        );
        assert_eq!(doc["result"]["id"], "t", "the agent's own fields stay");
    }

    #[tokio::test]
    async fn no_release_named_echoes_the_default_revision_without_requested() {
        let r = rig();
        r.upstream.answer(aap_ports::memory::Scripted::whole(
            200,
            json_ct(),
            br#"{"result":{"id":"t"}}"#,
        ));
        let res = r
            .app
            .clone()
            .oneshot(call(true, "{}".to_owned()))
            .await
            .unwrap();
        let doc: serde_json::Value = serde_json::from_slice(&body_of(res).await).unwrap();
        assert_eq!(echoed(&doc), &serde_json::json!({"revision": "coder-r1"}));
    }

    #[tokio::test]
    async fn nothing_is_added_when_the_extension_is_not_activated_or_the_request_starts_no_task() {
        let r = rig();
        let plain = br#"{"result":{"id":"t"}}"#;
        r.upstream
            .answer(aap_ports::memory::Scripted::whole(200, json_ct(), plain));
        let res = r
            .app
            .clone()
            .oneshot(call(false, naming("staging")))
            .await
            .unwrap();
        assert_eq!(body_of(res).await, plain);
        let get = Request::post("/a2a/v1/tasks/t:cancel")
            .header("host", HOST)
            .header("a2a-extensions", RELEASE_CHANNELS_URI)
            .body(Body::from("{}"))
            .unwrap();
        let res = r.app.clone().oneshot(get).await.unwrap();
        assert_eq!(body_of(res).await, plain);
    }

    #[tokio::test]
    async fn an_error_answer_and_a_service_without_channels_are_not_echoed() {
        let r = rig();
        let err = br#"{"error":{"code":-32001}}"#;
        r.upstream
            .answer(aap_ports::memory::Scripted::whole(200, json_ct(), err));
        let res = r
            .app
            .clone()
            .oneshot(call(true, naming("staging")))
            .await
            .unwrap();
        assert_eq!(body_of(res).await, err);
        let ok = br#"{"result":{"id":"t"}}"#;
        r.upstream
            .answer(aap_ports::memory::Scripted::whole(200, json_ct(), ok));
        let req = Request::post("/a2a/v1/message:send")
            .header("host", "other.team-a")
            .header("a2a-extensions", RELEASE_CHANNELS_URI)
            .body(Body::from(naming("staging")))
            .unwrap();
        let res = r.app.clone().oneshot(req).await.unwrap();
        assert_eq!(body_of(res).await, ok);
    }

    #[tokio::test]
    async fn a_stream_is_echoed_event_by_event() {
        let r = rig();
        r.upstream.answer(aap_ports::memory::Scripted {
            status: 200,
            headers: vec![("content-type".into(), "text/event-stream".into())],
            steps: vec![
                aap_ports::memory::Step::Chunk(
                    b"data: {\"result\":{\"id\":\"t\"}}\n\ndata: {\"result\":{\"sta".to_vec(),
                ),
                aap_ports::memory::Step::Chunk(b"tusUpdate\":{\"x\":1}}}\n\n".to_vec()),
            ],
        });
        let res = r
            .app
            .clone()
            .oneshot(call(true, naming("staging")))
            .await
            .unwrap();
        let text = String::from_utf8(body_of(res).await).unwrap();
        let events: Vec<serde_json::Value> = text
            .split("\n\n")
            .filter(|e| !e.is_empty())
            .map(|e| serde_json::from_str(e.strip_prefix("data: ").unwrap()).unwrap())
            .collect();
        assert_eq!(events.len(), 2, "{text}");
        for e in &events {
            assert_eq!(
                e.pointer("/result/metadata")
                    .or_else(|| e.pointer("/result/statusUpdate/metadata"))
                    .unwrap()[RELEASE_CHANNELS_URI],
                serde_json::json!({"requested": "staging", "revision": "coder-r2"}),
                "{e}"
            );
        }
    }

    #[tokio::test]
    async fn a_json_answer_over_the_cap_is_502() {
        let base = rig();
        let activator = Activator::with_releases(
            base.waker.clone(),
            base.upstream.clone(),
            MemoryCards::new(),
            base.releases.clone(),
            Settings {
                max_echo_bytes: 16,
                ..Settings::default()
            },
        );
        base.upstream.answer(aap_ports::memory::Scripted::whole(
            200,
            json_ct(),
            br#"{"result":{"id":"a-task-longer-than-sixteen-bytes"}}"#,
        ));
        let res = activator
            .router()
            .oneshot(call(true, naming("staging")))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_GATEWAY);
    }

    #[tokio::test]
    async fn the_callers_credentials_reach_the_chosen_revision_unchanged() {
        // Rule 4: the activator decides nothing about who may call; the revision's own workload checks the token as it does for
        // the service.
        let r = rig();
        let req = Request::post("/a2a/v1/message:send")
            .header("host", HOST)
            .header("authorization", "Bearer abc")
            .header("a2a-extensions", RELEASE_CHANNELS_URI)
            .body(Body::from(naming("coder-r1")))
            .unwrap();
        r.app.clone().oneshot(req).await.unwrap();
        let seen = r.upstream.seen();
        let f = seen.last().unwrap();
        assert_eq!(f.route, Route::Revision("coder-r1".to_owned()));
        assert!(
            f.request
                .headers
                .iter()
                .any(|(k, v)| k == "authorization" && v == "Bearer abc")
        );
    }

    fn card_rig() -> (Rig, MemoryCards) {
        let base = rig();
        let cards = MemoryCards::new();
        cards.put(
            &agent(),
            aap_ports::Card {
                content_type: "application/json".into(),
                bytes: br#"{"name":"coder"}"#.to_vec(),
            },
        );
        let activator = Activator::with_releases(
            base.waker.clone(),
            base.upstream.clone(),
            cards.clone(),
            base.releases.clone(),
            Settings::default(),
        );
        (
            Rig {
                metrics: activator.metrics(),
                app: activator.router(),
                ..base
            },
            cards,
        )
    }

    fn get_card(host: &str) -> Request<Body> {
        Request::get("/.well-known/agent-card.json")
            .header("host", host)
            .body(Body::empty())
            .unwrap()
    }

    #[tokio::test]
    async fn the_card_carries_the_release_params_and_wakes_nothing() {
        let (r, _) = card_rig();
        let res = r.app.clone().oneshot(get_card(HOST)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let doc: serde_json::Value = serde_json::from_slice(&body_of(res).await).unwrap();
        let ext = &doc["capabilities"]["extensions"][0];
        assert_eq!(ext["uri"], RELEASE_CHANNELS_URI);
        assert_eq!(
            ext["params"],
            serde_json::json!({
                "service": "coder",
                "defaultChannel": "production",
                "channels": {"production": "coder-r1", "staging": "coder-r2"},
                "revisions": [{"name": "coder-r2"}, {"name": "coder-r1"}],
            })
        );
        assert_eq!(r.waker.calls(), 0);
        assert_eq!(r.upstream.calls(), 0);
        assert_eq!(r.metrics.requests(Outcome::Card), 1);
    }

    #[tokio::test]
    async fn the_card_follows_a_moved_channel_and_a_service_without_channels_keeps_its_card() {
        let (r, cards) = card_rig();
        cards.put(
            &aap_ports::RuntimeId::new("team-a", "other"),
            aap_ports::Card {
                content_type: "application/json".into(),
                bytes: br#"{"name":"other"}"#.to_vec(),
            },
        );
        let res = r
            .app
            .clone()
            .oneshot(get_card("other.team-a"))
            .await
            .unwrap();
        assert_eq!(body_of(res).await, br#"{"name":"other"}"#);
        r.releases.put(
            &agent(),
            ReleaseMap::new(
                "production",
                BTreeMap::from([("production".to_owned(), "coder-r2".to_owned())]),
                vec!["coder-r2".to_owned()],
            )
            .unwrap(),
        );
        let res = r.app.clone().oneshot(get_card(HOST)).await.unwrap();
        let doc: serde_json::Value = serde_json::from_slice(&body_of(res).await).unwrap();
        assert_eq!(
            doc["capabilities"]["extensions"][0]["params"]["channels"],
            serde_json::json!({"production": "coder-r2"})
        );
    }

    #[tokio::test]
    async fn a_card_is_503_when_the_channels_cannot_be_read() {
        let (r, _) = card_rig();
        r.releases.break_source();
        let res = r.app.clone().oneshot(get_card(HOST)).await.unwrap();
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(res.headers().contains_key("retry-after"));
        assert_eq!(r.metrics.requests(Outcome::ReleasesUnavailable), 1);
        assert_eq!(r.metrics.requests(Outcome::Card), 0);
    }
}
