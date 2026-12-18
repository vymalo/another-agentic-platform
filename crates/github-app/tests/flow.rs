//! The manifest flow against a mock GitHub on a local port: the manifest, the conversion, the
//! write-only key, the record, and the HTTP surface.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use aap_github_app::{
    AppScope, FlowConfig, FlowError, GithubAppFlow, MemoryAppRegistry, MemorySecretWriter, router,
};
use aap_ports::memory::MemoryAuthenticator;
use axum::Router;
use axum::body::Body;
use axum::extract::Path;
use axum::http::{Request, StatusCode, header};
use axum::routing::post;
use http_body_util::BodyExt as _;
use tower::ServiceExt as _;
use url::Url;

const PEM: &str =
    "-----BEGIN RSA PRIVATE KEY-----\nMIITESTONLYNOTAKEY\n-----END RSA PRIVATE KEY-----\n";
const KEY: &[u8; 32] = b"0123456789abcdef0123456789abcdef";

/// GitHub's conversion endpoint: `good` and `good2` convert (the second to another App), anything else
/// is a used code.
async fn convert(Path(code): Path<String>) -> (StatusCode, String) {
    let (id, slug) = match code.as_str() {
        "good" => (1001, "another-alice-person"),
        "good2" => (1002, "another-alice-coder"),
        "boom" => return (StatusCode::INTERNAL_SERVER_ERROR, "{}".to_owned()),
        _ => {
            return (
                StatusCode::NOT_FOUND,
                r#"{"message":"Not Found"}"#.to_owned(),
            );
        }
    };
    (
        StatusCode::CREATED,
        serde_json::json!({
            "id": id, "slug": slug, "name": slug, "pem": PEM,
            "webhook_secret": "whsec", "client_secret": "csec",
            "owner": {"login": "alice"},
        })
        .to_string(),
    )
}

async fn github() -> (Url, Arc<AtomicU64>) {
    let hits = Arc::new(AtomicU64::new(0));
    let counted = hits.clone();
    let app = Router::new().route(
        "/app-manifests/{code}/conversions",
        post(move |path: Path<String>| {
            counted.fetch_add(1, Ordering::SeqCst);
            convert(path)
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (Url::parse(&format!("http://{addr}")).unwrap(), hits)
}

struct World {
    flow: GithubAppFlow<MemorySecretWriter, MemoryAppRegistry>,
    secrets: MemorySecretWriter,
    registry: MemoryAppRegistry,
    hits: Arc<AtomicU64>,
    now: Arc<AtomicU64>,
}

async fn world() -> World {
    let (api, hits) = github().await;
    let mut config = FlowConfig::new(
        Url::parse("https://platform.example").unwrap(),
        KEY.to_vec(),
    )
    .unwrap();
    config.api_base = api;
    let secrets = MemorySecretWriter::new();
    let registry = MemoryAppRegistry::new();
    let now = Arc::new(AtomicU64::new(1_000_000));
    let clock = now.clone();
    let flow = GithubAppFlow::new(config, secrets.clone(), registry.clone())
        .unwrap()
        .with_clock(move || clock.load(Ordering::SeqCst));
    World {
        flow,
        secrets,
        registry,
        hits,
        now,
    }
}

#[tokio::test]
async fn the_manifest_is_for_the_person_and_posts_to_githubs_new_app_page() {
    let w = world().await;
    let start = w.flow.start("alice", AppScope::Person, None).unwrap();
    let m = &start.manifest;
    assert!(m["name"].as_str().unwrap().starts_with("another-alice-"));
    assert!(m["name"].as_str().unwrap().len() <= 34);
    assert_eq!(
        m["redirect_url"],
        "https://platform.example/github-app/callback"
    );
    assert_eq!(m["public"], false);
    assert_eq!(m["default_permissions"]["contents"], "write");
    assert_eq!(m["default_permissions"]["pull_requests"], "write");
    assert_eq!(start.post_url.path(), "/settings/apps/new");
    assert_eq!(
        start
            .post_url
            .query_pairs()
            .find(|(k, _)| k == "state")
            .unwrap()
            .1,
        start.state
    );
    let org = w
        .flow
        .start("alice", AppScope::Person, Some("acme"))
        .unwrap();
    assert_eq!(org.post_url.path(), "/organizations/acme/settings/apps/new");
    let bad = w
        .flow
        .start("alice", AppScope::Person, Some("../x"))
        .unwrap_err();
    assert!(matches!(bad, FlowError::Invalid(_)));
}

#[tokio::test]
async fn the_code_is_exchanged_the_key_is_written_and_no_answer_carries_it() {
    let w = world().await;
    let start = w.flow.start("alice", AppScope::Person, None).unwrap();
    let done = w.flow.complete("good", &start.state).await.unwrap();

    assert_eq!(done.record.app_id, 1001);
    assert_eq!(done.record.slug, "another-alice-person");
    assert_eq!(done.record.owner_login, "alice");
    assert_eq!(
        done.install_url.as_str(),
        "https://github.com/apps/another-alice-person/installations/new"
    );
    // The key is in the store, at the path the record names.
    assert_eq!(
        w.secrets.reveal(&done.record.secret_path).await.unwrap(),
        PEM
    );
    // `github-apps/<app_id>`: one path for one App, whoever owns it.
    assert_eq!(done.record.secret_path.as_str(), "github-apps/1001");
    // The mapping is recorded against the person.
    assert_eq!(w.registry.all().await, vec![done.record.clone()]);
    // Nothing the flow returns, in any form, holds the key.
    let shown = format!(
        "{done:?}{:?}{}",
        w.flow.start("alice", AppScope::Person, None).unwrap(),
        serde_json::to_string(&done.record).unwrap()
    );
    assert!(!shown.contains("MIITESTONLYNOTAKEY"), "{shown}");
}

#[tokio::test]
async fn a_tampered_expired_or_malformed_flow_is_refused_before_github_is_asked() {
    let w = world().await;
    let start = w.flow.start("alice", AppScope::Person, None).unwrap();

    let mut forged = start.state.clone();
    forged.insert(3, 'x');
    assert!(matches!(
        w.flow.complete("good", &forged).await,
        Err(FlowError::BadState)
    ));
    assert!(matches!(
        w.flow.complete("good", "nonsense").await,
        Err(FlowError::BadState)
    ));
    // A state signed with another key.
    let mut other =
        FlowConfig::new(Url::parse("https://platform.example").unwrap(), vec![7; 32]).unwrap();
    other.api_base = Url::parse("http://127.0.0.1:9").unwrap();
    let other =
        GithubAppFlow::new(other, MemorySecretWriter::new(), MemoryAppRegistry::new()).unwrap();
    let alien = other.start("alice", AppScope::Person, None).unwrap().state;
    assert!(matches!(
        w.flow.complete("good", &alien).await,
        Err(FlowError::BadState)
    ));
    // A code that is not a code, in a URL path.
    assert!(matches!(
        w.flow.complete("../x", &start.state).await,
        Err(FlowError::BadCode)
    ));
    // Late.
    w.now.fetch_add(3600, Ordering::SeqCst);
    assert!(matches!(
        w.flow.complete("good", &start.state).await,
        Err(FlowError::ExpiredState)
    ));

    assert_eq!(w.hits.load(Ordering::SeqCst), 0);
    assert!(w.secrets.paths().await.is_empty());
    assert!(w.registry.all().await.is_empty());
}

#[tokio::test]
async fn a_refused_or_failing_conversion_stores_and_records_nothing() {
    let w = world().await;
    let start = w.flow.start("alice", AppScope::Person, None).unwrap();
    assert!(matches!(
        w.flow.complete("used", &start.state).await,
        Err(FlowError::Refused(404))
    ));
    assert!(matches!(
        w.flow.complete("boom", &start.state).await,
        Err(FlowError::GithubUnavailable)
    ));
    assert!(w.secrets.paths().await.is_empty());
    assert!(w.registry.all().await.is_empty());
}

#[tokio::test]
async fn a_store_that_fails_leaves_no_record_and_the_error_has_no_key() {
    let w = world().await;
    w.secrets.unavailable(true).await;
    let start = w.flow.start("alice", AppScope::Person, None).unwrap();
    let err = w.flow.complete("good", &start.state).await.unwrap_err();
    assert!(matches!(err, FlowError::Secrets(_)), "{err}");
    assert!(!format!("{err} {err:?}").contains("MIITESTONLYNOTAKEY"));
    assert!(w.registry.all().await.is_empty());
}

#[tokio::test]
async fn a_person_chooses_an_app_for_themselves_or_for_a_kombi_and_a_kombi_finds_its_own_first() {
    let w = world().await;
    let person = w.flow.start("alice", AppScope::Person, None).unwrap();
    w.flow.complete("good", &person.state).await.unwrap();

    // Only a person's App: every Kombi of theirs resolves to it.
    let r = w
        .flow
        .resolve("alice", Some("coder"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!((r.app_id, r.scope), (1001, AppScope::Person));

    let kombi = w
        .flow
        .start("alice", AppScope::Kombi("coder".into()), None)
        .unwrap();
    assert_ne!(kombi.manifest["name"], person.manifest["name"]);
    w.flow.complete("good2", &kombi.state).await.unwrap();
    let own = w
        .flow
        .resolve("alice", Some("coder"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (own.app_id, own.slug.as_str()),
        (1002, "another-alice-coder")
    );
    // Another Kombi, and no Kombi at all, still get the person's.
    assert_eq!(
        w.flow
            .resolve("alice", Some("writer"))
            .await
            .unwrap()
            .unwrap()
            .app_id,
        1001
    );
    assert_eq!(
        w.flow.resolve("alice", None).await.unwrap().unwrap().app_id,
        1001
    );
    // Nobody else's.
    assert!(
        w.flow
            .resolve("bob", Some("coder"))
            .await
            .unwrap()
            .is_none()
    );
    // Two keys, two paths.
    assert_eq!(w.secrets.paths().await.len(), 2);
}

#[test]
fn the_scope_of_a_request_is_checked() {
    assert_eq!(AppScope::parse("person", None), Ok(AppScope::Person));
    assert_eq!(
        AppScope::parse("kombi", Some("coder-1")),
        Ok(AppScope::Kombi("coder-1".into()))
    );
    assert!(AppScope::parse("kombi", None).is_err());
    assert!(AppScope::parse("kombi", Some("Bad Name")).is_err());
    assert!(AppScope::parse("person", Some("x")).is_err());
    assert!(AppScope::parse("team", None).is_err());
}

// ---- over HTTP

async fn call(app: &Router, req: Request<Body>) -> (StatusCode, axum::http::HeaderMap, String) {
    let response = app.clone().oneshot(req).await.unwrap();
    let (parts, body) = response.into_parts();
    let bytes = body.collect().await.unwrap().to_bytes();
    (
        parts.status,
        parts.headers,
        String::from_utf8(bytes.to_vec()).unwrap(),
    )
}

fn post_json(uri: &str, token: Option<&str>, body: &str) -> Request<Body> {
    let mut req = Request::post(uri).header(header::CONTENT_TYPE, "application/json");
    if let Some(token) = token {
        req = req.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    req.body(Body::from(body.to_owned())).unwrap()
}

fn get_as(uri: &str, token: &str) -> Request<Body> {
    Request::get(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap()
}

#[tokio::test]
async fn over_http_a_person_starts_github_redirects_back_and_gets_the_install_link() {
    let w = world().await;
    let secrets = w.secrets.clone();
    let auth = MemoryAuthenticator::new().with_token("t-alice", "alice", ["user"]);
    let app = router(w.flow, auth);

    // Not without a token.
    let (status, _, _) = call(
        &app,
        post_json("/github-app/manifest", None, r#"{"scope":"person"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // A scope that is not one.
    let (status, _, _) = call(
        &app,
        post_json(
            "/github-app/manifest",
            Some("t-alice"),
            r#"{"scope":"kombi"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, headers, body) = call(
        &app,
        post_json(
            "/github-app/manifest",
            Some("t-alice"),
            r#"{"scope":"person"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    let started: serde_json::Value = serde_json::from_str(&body).unwrap();
    let state = started["state"].as_str().unwrap();
    assert!(
        started["postUrl"]
            .as_str()
            .unwrap()
            .starts_with("https://github.com/settings/apps/new?state=")
    );

    // The browser comes back from GitHub: no token, the state says whom.
    let callback = Request::get(format!(
        "/github-app/callback?code=good&state={}",
        urlencode(state)
    ))
    .body(Body::empty())
    .unwrap();
    let (status, headers, body) = call(&app, callback).await;
    assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
    assert_eq!(
        headers[header::LOCATION],
        "https://github.com/apps/another-alice-person/installations/new"
    );
    assert!(!body.contains("MIITESTONLYNOTAKEY"));
    assert_eq!(secrets.paths().await.len(), 1);

    let (status, _, body) = call(
        &app,
        get_as("/github-app/install-url?scope=person", "t-alice"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("https://github.com/apps/another-alice-person/installations/new"));
    let (status, _, _) = call(
        &app,
        get_as("/github-app/install-url?scope=kombi&kombi=coder", "t-alice"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // What fills `github.app` of the Kombi's agent.
    let (status, _, body) = call(&app, get_as("/github-app/resolve?kombi=coder", "t-alice")).await;
    assert_eq!(status, StatusCode::OK);
    let resolved: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(resolved["github"]["app"]["id"], 1001);
    assert_eq!(resolved["github"]["app"]["owners"][0], "alice");
    // A Secret key of the agent's namespace, fed from `github-apps/1001` by an ExternalSecret.
    assert_eq!(
        resolved["github"]["app"]["privateKeySecretRef"],
        serde_json::json!({"name": "github-app-1001", "key": "private-key"})
    );
    assert!(!body.contains("MIITESTONLYNOTAKEY"));
}

#[tokio::test]
async fn over_http_a_bad_state_is_a_400_and_a_used_code_is_a_502() {
    let w = world().await;
    let start = w.flow.start("alice", AppScope::Person, None).unwrap();
    let app = router(w.flow, MemoryAuthenticator::new());
    let (status, _, _) = call(
        &app,
        Request::get("/github-app/callback?code=good&state=nope")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _, _) = call(
        &app,
        Request::get("/github-app/callback?code=good")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let uri = format!(
        "/github-app/callback?code=used&state={}",
        urlencode(&start.state)
    );
    let (status, _, body) = call(&app, Request::get(uri).body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
}

fn urlencode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

#[tokio::test]
async fn the_operator_resolves_for_a_person_and_only_with_the_permission() {
    let w = world().await;
    let start = w.flow.start("alice", AppScope::Person, None).unwrap();
    w.flow.complete("good", &start.state).await.unwrap();
    let auth = MemoryAuthenticator::new()
        .with_token("t-op", "operator", ["github-app:resolve"])
        .with_token("t-bob", "bob", Vec::<String>::new());
    let app = router(w.flow, auth);
    let uri = "/github-app/resolve-for?person=alice&kombi=coder";

    let (status, _, _) = call(&app, get_as(uri, "t-bob")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = call(&app, Request::get(uri).body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, _, body) = call(&app, get_as(uri, "t-op")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["github"]["app"]["id"], 1001);
    assert!(!body.contains("MIITESTONLYNOTAKEY"));

    let (status, _, _) = call(&app, get_as("/github-app/resolve-for?person=carol", "t-op")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = call(&app, get_as("/github-app/resolve-for", "t-op")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_person_is_known_by_their_subject_trimmed_and_lower_cased() {
    let w = world().await;
    let auth = MemoryAuthenticator::new().with_token("t", " Alice ", ["user"]);
    let start = w.flow.start("alice", AppScope::Person, None).unwrap();
    w.flow.complete("good", &start.state).await.unwrap();
    let app = router(w.flow, auth);
    let (status, _, _) = call(&app, get_as("/github-app/resolve", "t")).await;
    assert_eq!(status, StatusCode::OK);
}
