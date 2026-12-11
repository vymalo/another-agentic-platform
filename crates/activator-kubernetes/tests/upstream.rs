//! The upstream against a stub agent on a local port: the conformance suite of `aap-ports`, then what the wire adds (headers as
//! they came, a body that streams, a failure after the head).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::time::Duration;

use aap_activator_kubernetes::{Direct, KubernetesUpstream};
use aap_ports::testkit::UpstreamUnderTest;
use aap_ports::{Route, RuntimeId, Upstream, UpstreamError, UpstreamRequest, UpstreamResponse};
use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::response::Response;
use futures::StreamExt;
use tokio::sync::{Mutex, Notify};

/// What the stub answers.
#[derive(Clone, Default)]
struct Script {
    status: u16,
    headers: Vec<(String, String)>,
    chunks: Vec<Vec<u8>>,
    fail_after: bool,
    /// After the first chunk, wait for this before the rest.
    gate: Option<Arc<Notify>>,
}

#[derive(Default)]
struct Stub {
    script: Script,
    seen: Vec<UpstreamRequest>,
    hosts: Vec<String>,
}

type Shared = Arc<Mutex<Stub>>;

/// The headers the transport adds to every request (`reqwest` and `hyper`), and the stub does not count as the activator's.
const TRANSPORT: [&str; 3] = ["host", "accept", "content-length"];

async fn serve(State(stub): State<Shared>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let body = axum::body::to_bytes(body, 1 << 20).await.unwrap().to_vec();
    let script = {
        let mut stub = stub.lock().await;
        stub.hosts.push(
            parts
                .headers
                .get("host")
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned(),
        );
        stub.seen.push(UpstreamRequest {
            method: parts.method.as_str().to_owned(),
            path_and_query: parts.uri.path_and_query().unwrap().as_str().to_owned(),
            headers: parts
                .headers
                .iter()
                .filter(|(k, _)| !TRANSPORT.contains(&k.as_str()))
                .map(|(k, v)| (k.as_str().to_owned(), v.to_str().unwrap().to_owned()))
                .collect(),
            body,
        });
        stub.script.clone()
    };
    let status = if script.status == 0 {
        200
    } else {
        script.status
    };
    let stream = futures::stream::unfold(
        (
            script.chunks.into_iter().enumerate(),
            script.gate,
            script.fail_after,
        ),
        |(mut chunks, gate, fail)| async move {
            match chunks.next() {
                Some((i, chunk)) => {
                    if i == 1
                        && let Some(gate) = &gate
                    {
                        gate.notified().await;
                    }
                    // A pause, so each chunk is on the wire before the next (and before a failure).
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    Some((Ok::<_, std::io::Error>(chunk), (chunks, gate, fail)))
                }
                None if fail => {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    Some((
                        Err(std::io::Error::other("the stub's body fails")),
                        (chunks, gate, false),
                    ))
                }
                None => None,
            }
        },
    );
    let mut response = Response::new(Body::from_stream(stream));
    *response.status_mut() = axum::http::StatusCode::from_u16(status).unwrap();
    for (k, v) in script.headers {
        response.headers_mut().append(
            axum::http::HeaderName::try_from(k).unwrap(),
            axum::http::HeaderValue::try_from(v).unwrap(),
        );
    }
    response
}

struct Harness {
    upstream: KubernetesUpstream,
    stub: Shared,
    /// The agent each request was for, in the order they were resolved.
    resolved: Arc<Mutex<Vec<RuntimeId>>>,
    broken: Arc<tokio::sync::watch::Sender<bool>>,
}

async fn start() -> Harness {
    let stub: Shared = Arc::default();
    let app = Router::new().fallback(serve).with_state(stub.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    // A port nobody listens on: bind and drop.
    let closed = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap()
    };
    let resolved: Arc<Mutex<Vec<RuntimeId>>> = Arc::default();
    let broken = Arc::new(tokio::sync::watch::Sender::new(false));
    let direct = Direct::with_resolver({
        let (resolved, broken) = (resolved.clone(), broken.clone());
        move |id| {
            // The resolver is synchronous: `try_lock` cannot fail here, one request resolves at a time.
            resolved.try_lock().unwrap().push(id.clone());
            format!("http://{}", if *broken.borrow() { closed } else { addr })
        }
    });
    Harness {
        upstream: KubernetesUpstream::new(direct).unwrap(),
        stub,
        resolved,
        broken,
    }
}

impl Upstream for Harness {
    async fn forward(
        &self,
        agent: &RuntimeId,
        route: &Route,
        request: UpstreamRequest,
    ) -> Result<UpstreamResponse, UpstreamError> {
        let mut answer = self.upstream.forward(agent, route, request).await?;
        // What the stub's server adds to every answer, and no scripted answer has.
        answer.headers.retain(|(k, _)| {
            !["date", "transfer-encoding", "content-length"].contains(&k.as_str())
        });
        Ok(answer)
    }
}

impl UpstreamUnderTest for Harness {
    async fn answer(&self, status: u16, headers: Vec<(String, String)>, chunks: Vec<Vec<u8>>) {
        self.stub.lock().await.script = Script {
            status,
            headers,
            chunks,
            ..Script::default()
        };
    }

    async fn answer_then_fail(
        &self,
        status: u16,
        headers: Vec<(String, String)>,
        chunks: Vec<Vec<u8>>,
    ) {
        self.stub.lock().await.script = Script {
            status,
            headers,
            chunks,
            fail_after: true,
            ..Script::default()
        };
    }

    async fn break_upstream(&self) {
        self.broken.send_replace(true);
    }

    async fn received(&self) -> Vec<(RuntimeId, UpstreamRequest)> {
        let agents = self.resolved.lock().await.clone();
        let seen = self.stub.lock().await.seen.clone();
        agents.into_iter().zip(seen).collect()
    }
}

async fn make() -> Option<Harness> {
    Some(start().await)
}
aap_ports::upstream_conformance!(make);

fn request(method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> UpstreamRequest {
    UpstreamRequest {
        method: method.into(),
        path_and_query: path.into(),
        headers: headers
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        body: body.to_vec(),
    }
}

fn agent() -> RuntimeId {
    RuntimeId::new("team-a", "coder")
}

#[tokio::test]
async fn the_headers_go_as_they_came_the_host_included_and_the_length_is_the_bodys() {
    let h = start().await;
    h.upstream
        .forward(
            &agent(),
            &Route::Default,
            request(
                "POST",
                "/a2a/v1/message:send",
                &[
                    ("host", "coder.team-a:8080"),
                    ("authorization", "Bearer t"),
                    ("content-length", "999"),
                    ("x-a", "1"),
                    ("x-a", "2"),
                ],
                b"{}",
            ),
        )
        .await
        .unwrap();
    let seen = h.stub.lock().await.seen.clone();
    assert_eq!(
        seen[0].headers,
        vec![
            ("authorization".to_owned(), "Bearer t".to_owned()),
            ("x-a".to_owned(), "1".to_owned()),
            ("x-a".to_owned(), "2".to_owned()),
        ]
    );
    assert_eq!(seen[0].body, b"{}");
    assert_eq!(
        h.stub.lock().await.hosts,
        ["coder.team-a:8080"],
        "the Host the caller used, not the address of the Service"
    );
}

#[tokio::test]
async fn methods_and_the_query_go_through_and_a_head_has_no_body() {
    let h = start().await;
    for method in ["GET", "HEAD", "DELETE", "PUT"] {
        let got = h
            .upstream
            .forward(
                &agent(),
                &Route::Default,
                request(method, "/x/y?a=1&b=%20", &[], b""),
            )
            .await
            .unwrap();
        assert_eq!(got.status, 200);
        got.collect_body().await.unwrap();
    }
    let seen = h.stub.lock().await.seen.clone();
    let methods: Vec<&str> = seen.iter().map(|r| r.method.as_str()).collect();
    assert_eq!(methods, ["GET", "HEAD", "DELETE", "PUT"]);
    assert!(seen.iter().all(|r| r.path_and_query == "/x/y?a=1&b=%20"));
}

#[tokio::test]
async fn the_body_streams_a_chunk_reaches_the_caller_before_the_agent_is_done() {
    let h = start().await;
    let gate = Arc::new(Notify::new());
    h.stub.lock().await.script = Script {
        status: 200,
        chunks: vec![b"first".to_vec(), b"second".to_vec()],
        gate: Some(gate.clone()),
        ..Script::default()
    };
    let got = h
        .upstream
        .forward(&agent(), &Route::Default, request("POST", "/s", &[], b""))
        .await
        .unwrap();
    let mut body = got.body;
    let first = tokio::time::timeout(Duration::from_secs(5), body.next())
        .await
        .expect("the first chunk comes while the agent still holds the second")
        .unwrap()
        .unwrap();
    assert_eq!(first, b"first");
    gate.notify_one();
    let mut rest = Vec::new();
    while let Some(chunk) = body.next().await {
        rest.extend(chunk.unwrap());
    }
    assert_eq!(rest, b"second");
}

#[tokio::test]
async fn a_refused_connection_is_unavailable_and_its_message_names_no_address() {
    let h = start().await;
    h.broken.send_replace(true);
    let err = h
        .upstream
        .forward(&agent(), &Route::Default, request("GET", "/x", &[], b""))
        .await
        .unwrap_err();
    let UpstreamError::Unavailable(source) = &err;
    let text = format!("{err} {source} {source:?}");
    assert!(!text.contains("127.0.0.1"), "{text}");
    assert_eq!(h.resolved.lock().await.len(), 1, "one try, no retry");
}

#[tokio::test]
async fn a_request_with_a_method_that_is_no_method_is_unavailable() {
    let h = start().await;
    let err = h
        .upstream
        .forward(
            &agent(),
            &Route::Default,
            request("NOT A METHOD", "/x", &[], b""),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, UpstreamError::Unavailable(_)));
    assert!(h.stub.lock().await.seen.is_empty());
}

#[tokio::test]
async fn a_revision_route_goes_to_the_direct_service_of_the_revision_in_the_same_namespace() {
    let h = start().await;
    h.upstream
        .forward(
            &agent(),
            &Route::Revision("coder-r2".to_owned()),
            request("POST", "/a2a/v1/message:send", &[], b"{}"),
        )
        .await
        .unwrap();
    h.upstream
        .forward(
            &agent(),
            &Route::Default,
            request("POST", "/a2a/v1/message:send", &[], b"{}"),
        )
        .await
        .unwrap();
    assert_eq!(
        *h.resolved.lock().await,
        vec![RuntimeId::new("team-a", "coder-r2"), agent()]
    );
}
