//! The OpenBao writer against a mock OpenBao on a local port, and the registry over fake ConfigMaps.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::sync::Arc;

use aap_github_app::{
    AppRecord, AppRegistry, AppScope, AppSecrets, SecretError, SecretPath, SecretValue,
    SecretWriter,
};
use aap_github_app_store::{
    ConfigMapAppRegistry, ConfigMaps, ConfigMapsError, OpenBaoAuth, OpenBaoConfig,
    OpenBaoSecretWriter, name_of,
};
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use tokio::sync::Mutex;
use url::Url;

// ---------------------------------------------------------------- OpenBao

#[derive(Default)]
struct Mock {
    /// `(path, token, body)` of each write.
    writes: Vec<(String, String, String)>,
    logins: Vec<String>,
    /// The token OpenBao accepts. A login hands out `t-1`, `t-2`, ...
    valid: String,
    reject_writes_with: Option<u16>,
}

type Shared = Arc<Mutex<Mock>>;

async fn write(
    State(m): State<Shared>,
    axum::extract::Path(path): axum::extract::Path<String>,
    headers: HeaderMap,
    body: String,
) -> StatusCode {
    let mut m = m.lock().await;
    let token = headers
        .get("x-vault-token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    if let Some(code) = m.reject_writes_with {
        return StatusCode::from_u16(code).unwrap();
    }
    if token != m.valid {
        return StatusCode::FORBIDDEN;
    }
    m.writes.push((path, token, body));
    StatusCode::OK
}

async fn login(State(m): State<Shared>, body: String) -> String {
    let mut m = m.lock().await;
    m.logins.push(body);
    let token = format!("t-{}", m.logins.len());
    m.valid = token.clone();
    serde_json::json!({"auth": {"client_token": token}}).to_string()
}

async fn openbao() -> (Url, Shared) {
    let shared: Shared = Arc::default();
    let app = Router::new()
        .route("/v1/{*rest}", post(dispatch))
        .with_state(shared.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (Url::parse(&format!("http://{addr}")).unwrap(), shared)
}

async fn dispatch(
    state: State<Shared>,
    axum::extract::Path(rest): axum::extract::Path<String>,
    headers: HeaderMap,
    body: String,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    if rest == "auth/kubernetes/login" {
        login(state, body).await.into_response()
    } else if let Some(path) = rest.strip_prefix("secret/data/") {
        write(state, axum::extract::Path(path.to_owned()), headers, body)
            .await
            .into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

fn secrets() -> AppSecrets {
    AppSecrets::Key {
        private_key_pem: SecretValue::new("PEM-NOT-A-KEY"),
        client_secret: SecretValue::new("csec"),
    }
}

fn webhook() -> AppSecrets {
    AppSecrets::Webhook {
        webhook_secret: SecretValue::new("whsec"),
    }
}

fn dir_with(name: &str, content: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("aap-gh-store-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(name);
    std::fs::write(&file, content).unwrap();
    file
}

fn k8s_writer(addr: Url, jwt: std::path::PathBuf) -> OpenBaoSecretWriter {
    OpenBaoSecretWriter::new(OpenBaoConfig {
        addr,
        mount: "secret".into(),
        auth: OpenBaoAuth::Kubernetes {
            role: "aap-github-app".into(),
            mount: "kubernetes".into(),
            jwt_path: jwt,
        },
        namespace: None,
        ca_pem: None,
    })
    .unwrap()
}

#[tokio::test]
async fn the_key_is_written_to_kv_v2_after_a_kubernetes_login_and_the_token_is_kept() {
    let (addr, mock) = openbao().await;
    let writer = k8s_writer(addr, dir_with("jwt", "sa-token\n"));
    writer
        .put(&SecretPath::key_of_app(1001), secrets())
        .await
        .unwrap();
    writer
        .put(&SecretPath::webhook_of_app(1001), webhook())
        .await
        .unwrap();

    let m = mock.lock().await;
    assert_eq!(m.logins.len(), 1, "one login serves both writes");
    let login: serde_json::Value = serde_json::from_str(&m.logins[0]).unwrap();
    assert_eq!(login["role"], "aap-github-app");
    assert_eq!(login["jwt"], "sa-token");
    assert_eq!(m.writes.len(), 2);
    assert_eq!(m.writes[0].0, "github-apps/1001/key");
    let body: serde_json::Value = serde_json::from_str(&m.writes[0].2).unwrap();
    assert_eq!(body["data"]["private_key"], "PEM-NOT-A-KEY");
    assert_eq!(body["data"]["client_secret"], "csec");
    assert!(body["data"].get("webhook_secret").is_none(), "{body}");
    // The webhook secret is alone at its own path.
    assert_eq!(m.writes[1].0, "github-apps/1001/webhook");
    let body: serde_json::Value = serde_json::from_str(&m.writes[1].2).unwrap();
    assert_eq!(body["data"], serde_json::json!({"webhook_secret": "whsec"}));
}

#[tokio::test]
async fn a_token_that_openbao_no_longer_accepts_is_replaced_once() {
    let (addr, mock) = openbao().await;
    let writer = k8s_writer(addr, dir_with("jwt2", "sa-token"));
    writer
        .put(&SecretPath::key_of_app(1), secrets())
        .await
        .unwrap();
    // OpenBao forgets the token (expiry, revocation).
    mock.lock().await.valid = "something-else".into();
    writer
        .put(&SecretPath::key_of_app(2), secrets())
        .await
        .unwrap();
    let m = mock.lock().await;
    assert_eq!(m.logins.len(), 2);
    assert_eq!(m.writes.len(), 2);
}

#[tokio::test]
async fn a_policy_that_refuses_the_write_is_refused_and_a_dead_store_is_unavailable() {
    let (addr, mock) = openbao().await;
    let writer = k8s_writer(addr, dir_with("jwt3", "sa-token"));
    mock.lock().await.reject_writes_with = Some(400);
    let err = writer
        .put(&SecretPath::key_of_app(1), secrets())
        .await
        .unwrap_err();
    assert!(matches!(err, SecretError::Refused(_)), "{err:?}");
    mock.lock().await.reject_writes_with = Some(503);
    let err = writer
        .put(&SecretPath::key_of_app(1), secrets())
        .await
        .unwrap_err();
    assert!(matches!(err, SecretError::Unavailable(_)), "{err:?}");
    // Nothing reachable.
    let dead = k8s_writer(
        Url::parse("http://127.0.0.1:1").unwrap(),
        dir_with("jwt4", "x"),
    );
    let err = dead
        .put(&SecretPath::key_of_app(1), secrets())
        .await
        .unwrap_err();
    assert!(matches!(err, SecretError::Unavailable(_)));
    // No error, in any form, holds a value.
    let shown = format!("{err} {err:?}");
    assert!(!shown.contains("PEM-NOT-A-KEY") && !shown.contains("sa-token"));
}

#[tokio::test]
async fn a_token_file_is_read_at_each_write() {
    let (addr, mock) = openbao().await;
    mock.lock().await.valid = "file-token".into();
    let file = dir_with("token", "file-token\n");
    let writer = OpenBaoSecretWriter::new(OpenBaoConfig {
        addr,
        mount: "secret".into(),
        auth: OpenBaoAuth::TokenFile(file.clone()),
        namespace: None,
        ca_pem: None,
    })
    .unwrap();
    writer
        .put(&SecretPath::key_of_app(7), secrets())
        .await
        .unwrap();
    assert!(mock.lock().await.logins.is_empty());
}

#[test]
fn a_mount_or_role_that_cannot_sit_in_a_path_is_refused_before_anything_is_sent() {
    let config = |mount: &str, role: &str| OpenBaoConfig {
        addr: Url::parse("http://127.0.0.1:1").unwrap(),
        mount: mount.into(),
        auth: OpenBaoAuth::Kubernetes {
            role: role.into(),
            mount: "kubernetes".into(),
            jwt_path: "/nonexistent".into(),
        },
        namespace: None,
        ca_pem: None,
    };
    assert!(OpenBaoSecretWriter::new(config("secret", "r")).is_ok());
    assert!(OpenBaoSecretWriter::new(config("../x", "r")).is_err());
    assert!(OpenBaoSecretWriter::new(config("secret", "a/b")).is_err());
    assert!(OpenBaoSecretWriter::new(config("", "r")).is_err());
}

// ---------------------------------------------------------------- registry

#[derive(Clone, Default)]
struct FakeMaps(Arc<Mutex<BTreeMap<String, String>>>);

impl ConfigMaps for FakeMaps {
    async fn get(&self, name: &str) -> Result<Option<String>, ConfigMapsError> {
        Ok(self.0.lock().await.get(name).cloned())
    }
    async fn put(&self, name: &str, record: String) -> Result<(), ConfigMapsError> {
        self.0.lock().await.insert(name.to_owned(), record);
        Ok(())
    }
}

fn record(person: &str, scope: AppScope, app_id: u64) -> AppRecord {
    AppRecord {
        person: person.into(),
        scope,
        hook: format!("hook-of-{app_id}"),
        app_id,
        slug: format!("another-{app_id}"),
        owner_login: "alice".into(),
        secret_path: SecretPath::webhook_of_app(app_id),
    }
}

#[tokio::test]
async fn a_record_survives_a_new_registry_over_the_same_maps_and_is_replaced_by_the_next() {
    let maps = FakeMaps::default();
    let first = ConfigMapAppRegistry::new(maps.clone());
    first
        .record(record("alice", AppScope::Person, 1))
        .await
        .unwrap();
    first
        .record(record("alice", AppScope::Kombi("coder".into()), 2))
        .await
        .unwrap();
    first
        .record(record("bob", AppScope::Person, 3))
        .await
        .unwrap();

    // A restart: a new registry, the same ConfigMaps.
    let second = ConfigMapAppRegistry::new(maps.clone());
    assert_eq!(
        second
            .find("alice", &AppScope::Person)
            .await
            .unwrap()
            .unwrap()
            .app_id,
        1
    );
    assert_eq!(
        second
            .find("alice", &AppScope::Kombi("coder".into()))
            .await
            .unwrap()
            .unwrap()
            .app_id,
        2
    );
    assert_eq!(
        second
            .find("bob", &AppScope::Person)
            .await
            .unwrap()
            .unwrap()
            .app_id,
        3
    );
    assert!(
        second
            .find("bob", &AppScope::Kombi("coder".into()))
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        second
            .find("carol", &AppScope::Person)
            .await
            .unwrap()
            .is_none()
    );

    second
        .record(record("alice", AppScope::Person, 9))
        .await
        .unwrap();
    assert_eq!(
        second
            .find("alice", &AppScope::Person)
            .await
            .unwrap()
            .unwrap()
            .app_id,
        9
    );
    // One ConfigMap for each person and scope, and one for each App's hook.
    assert_eq!(maps.0.lock().await.len(), 3 + 4);
}

#[tokio::test]
async fn an_app_is_found_by_its_hook_after_a_restart_and_an_unknown_hook_is_a_miss() {
    let maps = FakeMaps::default();
    ConfigMapAppRegistry::new(maps.clone())
        .record(record("alice", AppScope::Person, 1))
        .await
        .unwrap();
    ConfigMapAppRegistry::new(maps.clone())
        .record(record("bob", AppScope::Kombi("coder".into()), 2))
        .await
        .unwrap();

    let after = ConfigMapAppRegistry::new(maps.clone());
    let found = after.find_by_hook("hook-of-2").await.unwrap().unwrap();
    assert_eq!((found.app_id, found.person.as_str()), (2, "bob"));
    assert!(after.find_by_hook("hook-of-3").await.unwrap().is_none());
    assert!(after.find_by_hook("").await.unwrap().is_none());
    // A hook that is not an object name still maps to one (the name is a hash).
    let odd = record("carol", AppScope::Person, 4);
    let odd = AppRecord {
        hook: "Aa_-/../x y".into(),
        ..odd
    };
    after.record(odd.clone()).await.unwrap();
    assert_eq!(after.find_by_hook("Aa_-/../x y").await.unwrap(), Some(odd));
    // Every name is a valid object name.
    for name in maps.0.lock().await.keys() {
        assert!(
            name.len() <= 63
                && name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "{name}"
        );
    }
}

#[tokio::test]
async fn a_record_found_by_hook_that_names_another_hook_is_an_error_not_a_miss() {
    let maps = FakeMaps::default();
    let registry = ConfigMapAppRegistry::new(maps.clone());
    registry
        .record(record("alice", AppScope::Person, 1))
        .await
        .unwrap();
    // Plant alice's record under the name of another hook.
    let mut held = maps.0.lock().await;
    let json = held
        .iter()
        .find(|(k, _)| k.starts_with("github-app-hook-"))
        .unwrap()
        .1
        .clone();
    held.insert(aap_github_app_store::hook_name_of("hook-of-other"), json);
    drop(held);
    assert!(registry.find_by_hook("hook-of-other").await.is_err());
}

#[tokio::test]
async fn the_name_is_a_valid_object_name_for_any_subject_and_the_record_holds_no_secret() {
    let name = name_of(
        "https://idp.example/realms/x|user:Ünï/..",
        &AppScope::Person,
    );
    assert!(name.len() <= 63 && name.starts_with("github-app-"));
    assert!(
        name.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    );
    assert_ne!(
        name_of("a", &AppScope::Person),
        name_of("a", &AppScope::Kombi("a".into()))
    );

    let maps = FakeMaps::default();
    let registry = ConfigMapAppRegistry::new(maps.clone());
    registry
        .record(record("alice", AppScope::Person, 1))
        .await
        .unwrap();
    let stored = maps.0.lock().await.values().next().unwrap().clone();
    assert!(stored.contains("github-apps/1"), "{stored}");
    assert!(!stored.to_lowercase().contains("pem") && !stored.contains("secret\":"));
}

#[tokio::test]
async fn a_record_that_is_garbled_or_another_persons_is_an_error_not_a_miss() {
    let maps = FakeMaps::default();
    let registry = ConfigMapAppRegistry::new(maps.clone());
    let name = name_of("alice", &AppScope::Person);
    maps.0.lock().await.insert(name.clone(), "{not json".into());
    assert!(registry.find("alice", &AppScope::Person).await.is_err());
    let other = serde_json::to_string(&record("mallory", AppScope::Person, 5)).unwrap();
    maps.0.lock().await.insert(name, other);
    assert!(registry.find("alice", &AppScope::Person).await.is_err());
}
