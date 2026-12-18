//! The operator's side: `HttpGithubAppSource` asks the platform's `/github-app/resolve-for` and answers the controller's
//! port, against the real router on a local port.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use aap_github_app::{
    AppScope, FlowConfig, GithubAppFlow, HttpGithubAppSource, MemoryAppRegistry,
    MemorySecretWriter, router,
};
use aap_ports::memory::MemoryAuthenticator;
use aap_ports::{GithubAppRef, GithubAppSource as _, GithubAppSourceError};
use axum::Router;
use axum::extract::Path;
use axum::http::StatusCode;
use axum::routing::post;
use url::Url;

async fn serve(app: Router) -> Url {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Url::parse(&format!("http://{addr}")).unwrap()
}

/// A platform with alice's person App (id 1001) made, and a token for the operator.
async fn platform() -> Url {
    let github = serve(Router::new().route(
        "/app-manifests/{code}/conversions",
        post(|Path(_): Path<String>| async {
            (
                StatusCode::CREATED,
                serde_json::json!({"id": 1001, "slug": "another-alice", "pem": "PEM",
                    "webhook_secret": "w", "client_secret": "c", "owner": {"login": "alice"}})
                .to_string(),
            )
        }),
    ))
    .await;
    let mut config =
        FlowConfig::new(Url::parse("https://platform.example").unwrap(), vec![9; 32]).unwrap();
    config.api_base = github;
    let now = Arc::new(AtomicU64::new(1_000_000));
    let clock = now.clone();
    let flow = GithubAppFlow::new(config, MemorySecretWriter::new(), MemoryAppRegistry::new())
        .unwrap()
        .with_clock(move || clock.load(Ordering::SeqCst));
    let start = flow.start("alice", AppScope::Person, None).unwrap();
    flow.complete("code", &start.state).await.unwrap();
    let auth = MemoryAuthenticator::new()
        .with_token("op-token", "operator", ["github-app:resolve"])
        .with_token("weak", "someone", Vec::<String>::new());
    serve(router(flow, auth)).await
}

fn token_file(name: &str, token: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("aap-ghc-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("token");
    std::fs::write(&file, format!("{token}\n")).unwrap();
    file
}

#[tokio::test]
async fn the_operator_finds_the_persons_app_and_a_person_with_none_gets_none() {
    let base = platform().await;
    let source = HttpGithubAppSource::new(base, token_file("ok", "op-token")).unwrap();
    assert_eq!(
        source.app_of("alice", "coder").await.unwrap(),
        Some(GithubAppRef {
            id: "1001".into(),
            owners: vec!["alice".into()],
            secret_name: "github-app-1001".into(),
            secret_key: "private-key".into(),
        })
    );
    assert_eq!(source.app_of("bob", "coder").await.unwrap(), None);
}

#[tokio::test]
async fn a_token_the_platform_refuses_or_a_platform_that_is_down_is_unavailable_never_none() {
    let base = platform().await;
    for (name, token) in [("weak", "weak"), ("wrong", "nope")] {
        let source = HttpGithubAppSource::new(base.clone(), token_file(name, token)).unwrap();
        let err = source.app_of("alice", "coder").await.unwrap_err();
        assert!(
            matches!(err, GithubAppSourceError::Unavailable(_)),
            "{name}: {err:?}"
        );
    }
    let missing = HttpGithubAppSource::new(base.clone(), "/nonexistent/token".into()).unwrap();
    assert!(matches!(
        missing.app_of("alice", "coder").await.unwrap_err(),
        GithubAppSourceError::Unavailable(_)
    ));
    let down = HttpGithubAppSource::new(
        Url::parse("http://127.0.0.1:1").unwrap(),
        token_file("down", "op-token"),
    )
    .unwrap();
    assert!(matches!(
        down.app_of("alice", "coder").await.unwrap_err(),
        GithubAppSourceError::Unavailable(_)
    ));
}

#[tokio::test]
async fn an_answer_that_is_not_an_app_is_invalid() {
    let base = serve(Router::new().route(
        "/github-app/resolve-for",
        axum::routing::get(|| async { r#"{"github":{"app":{"id":"x"}}}"# }),
    ))
    .await;
    let source = HttpGithubAppSource::new(base, token_file("bad", "t")).unwrap();
    assert!(matches!(
        source.app_of("alice", "coder").await.unwrap_err(),
        GithubAppSourceError::Invalid(_)
    ));
}
