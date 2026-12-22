//! DPoP (RFC 9449) through the router: what is read from a request, the challenges, CORS, the permissions (the same as
//! a bearer's) and the log. The checks of the proof itself are `aap-auth-oidc`'s own tests.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use std::io::Write;
use std::sync::Arc;

use aap_auth_oidc::DpopConfig;
use aap_auth_oidc::testkit::{
    Alg, DpopKey, Signing, TEST_AUDIENCE, TEST_ROLES_CLAIM, TestAuthenticator,
};
use aap_platform_api::{ApiState, CorsOrigins, Needs, ROUTES, router};
use aap_ports::memory::MemoryObjects;
use axum::http::Method;
use common::*;
use serde_json::json;
use tokio::sync::watch;
use tracing_subscriber::fmt::MakeWriter;

const ORIGIN: &str = "https://platform.example.com";
const WEB: &str = "https://chat.example.com";
const BOTH: [&str; 2] = ["Bearer", "DPoP algs=\"ES256 EdDSA\""];

struct Dpop {
    api: Api,
    issuer: TestAuthenticator,
    key: DpopKey,
}

/// The router over the real authenticator, with DPoP on when `dpop`.
async fn start(dpop: bool) -> Dpop {
    let issuer = TestAuthenticator::start().await;
    let mut auth = issuer.authenticator().clone();
    if dpop {
        auth = auth.with_dpop(&DpopConfig::new([ORIGIN, WEB])).unwrap();
    }
    let objects = MemoryObjects::in_namespace(NS);
    let state = ApiState::new(objects.clone(), auth, defaults())
        .unwrap()
        .with_cors(CorsOrigins::new([WEB]).unwrap());
    Dpop {
        api: Api::from_router(router(state), objects),
        issuer,
        key: DpopKey::es256(),
    }
}

impl Dpop {
    fn bound(&self, permissions: &[&str]) -> String {
        let idp = self.issuer.idp();
        let mut claims = idp.bound_claims(TEST_AUDIENCE, "alice", &self.key);
        claims.insert(TEST_ROLES_CLAIM.into(), json!(permissions));
        idp.mint(&claims, Signing::Published(Alg::Rs256))
    }

    /// A DPoP request with a good proof for `method` and `path`.
    async fn call(&self, method: Method, path: &str, token: &str) -> Reply {
        let htu = format!("{ORIGIN}{path}");
        let proof = self.key.proof(method.as_str(), &htu, token);
        self.api
            .request(method, path)
            .header("authorization", &format!("DPoP {token}"))
            .header("dpop", &proof)
            .send()
            .await
    }
}

fn challenges(reply: &Reply) -> Vec<String> {
    reply
        .headers
        .get_all("www-authenticate")
        .iter()
        .map(|v| v.to_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn a_bound_token_with_a_proof_is_served_at_the_apis_origin_and_at_the_webs() {
    let t = start(true).await;
    let token = t.bound(&["platform:agents.read"]);
    let r = t.call(Method::GET, "/v1/me", &token).await;
    assert_eq!(r.code(), 200, "{}", r.text());
    assert_eq!(r.json(), json!({ "permissions": ["platform:agents.read"] }));
    // The query is not part of `htu`, and the web's own origin is one of the public ones.
    let proof = t.key.proof("GET", &format!("{WEB}/v1/me"), &token);
    let r = t
        .api
        .get("/v1/me?x=1")
        .header("authorization", &format!("dpop  {token}"))
        .header("dpop", &proof)
        .send()
        .await;
    assert_eq!(r.code(), 200, "{}", r.text());
}

#[tokio::test]
async fn forwarded_headers_do_not_move_the_url_a_proof_is_for() {
    let t = start(true).await;
    let token = t.bound(&["platform:agents.read"]);
    let proof = t.key.proof("GET", "https://evil.example.com/v1/me", &token);
    let r = t
        .api
        .get("/v1/me")
        .header("authorization", &format!("DPoP {token}"))
        .header("dpop", &proof)
        .header("host", "evil.example.com")
        .header("x-forwarded-host", "evil.example.com")
        .header("x-forwarded-proto", "https")
        .header("forwarded", "host=evil.example.com;proto=https")
        .send()
        .await;
    assert_eq!(r.code(), 401, "{}", r.text());
    assert_eq!(
        challenges(&r),
        ["DPoP error=\"invalid_dpop_proof\", algs=\"ES256 EdDSA\""]
    );
}

#[tokio::test]
async fn the_challenges_are_the_orchestrators() {
    let t = start(true).await;
    let bad_proof = "DPoP error=\"invalid_dpop_proof\", algs=\"ES256 EdDSA\"";
    let bad_token = "DPoP error=\"invalid_token\", algs=\"ES256 EdDSA\"";

    let r = t.api.get("/v1/me").send().await;
    assert_eq!(
        (r.code(), challenges(&r)),
        (401, BOTH.map(String::from).to_vec())
    );
    assert!(r.is_problem("missing-token"));

    let r = t.api.get("/v1/me").token("garbage").send().await;
    assert_eq!(
        challenges(&r),
        [
            "Bearer error=\"invalid_token\"",
            "DPoP algs=\"ES256 EdDSA\""
        ]
    );

    let token = t.bound(&["platform:agents.read"]);
    // Bound, sent as a bearer.
    let r = t.api.get("/v1/me").token(&token).send().await;
    assert_eq!(
        (r.code(), challenges(&r)),
        (401, vec![bad_token.to_owned()])
    );
    assert!(r.is_problem("invalid-token"));

    // No proof, two proofs, one that is not text.
    let authorization = format!("DPoP {token}");
    let proof = t.key.proof("GET", &format!("{ORIGIN}/v1/me"), &token);
    let call = || t.api.get("/v1/me").header("authorization", &authorization);
    for r in [
        call().send().await,
        call()
            .header("dpop", &proof)
            .header("dpop", &proof)
            .send()
            .await,
        call().header("dpop", "é").send().await,
    ] {
        assert_eq!(
            (r.code(), challenges(&r)),
            (401, vec![bad_proof.to_owned()])
        );
        assert!(r.is_problem("invalid-token"));
        assert!(!r.text().contains(&token) && !r.text().contains(&proof));
    }

    // Replayed.
    assert_eq!(call().header("dpop", &proof).send().await.code(), 200);
    let r = call().header("dpop", &proof).send().await;
    assert_eq!(
        (r.code(), challenges(&r)),
        (401, vec![bad_proof.to_owned()])
    );

    // The scheme alone, and an unbound token with the scheme.
    let r = t
        .api
        .get("/v1/me")
        .header("authorization", "DPoP")
        .send()
        .await;
    assert_eq!(
        (r.code(), challenges(&r)),
        (401, vec![bad_token.to_owned()])
    );
    let unbound = t.issuer.token_for("alice", &["platform:agents.read"]);
    let r = t.call(Method::GET, "/v1/me", &unbound).await;
    assert_eq!(
        (r.code(), challenges(&r)),
        (401, vec![bad_token.to_owned()])
    );

    // Two `Authorization` headers stay an error of the request.
    let r = call().header("authorization", "Bearer x").send().await;
    assert_eq!(r.code(), 400);
}

#[tokio::test]
async fn an_unbound_token_is_still_a_bearer_with_dpop_on() {
    let t = start(true).await;
    let token = t.issuer.token_for("alice", &["platform:agents.read"]);
    assert_eq!(t.api.get("/v1/me").token(&token).send().await.code(), 200);
}

#[tokio::test]
async fn without_dpop_the_scheme_is_no_credential_and_a_bound_token_is_refused() {
    let t = start(false).await;
    let token = t.bound(&["platform:agents.read"]);
    let r = t.call(Method::GET, "/v1/me", &token).await;
    assert_eq!((r.code(), challenges(&r)), (401, vec!["Bearer".to_owned()]));
    assert!(r.is_problem("missing-token"));
    let r = t.api.get("/v1/me").token(&token).send().await;
    assert_eq!(
        (r.code(), challenges(&r)),
        (401, vec!["Bearer error=\"invalid_token\"".to_owned()])
    );
}

#[tokio::test]
async fn the_permissions_of_a_dpop_request_are_a_bearers_on_every_route() {
    let t = start(true).await;
    for route in ROUTES.iter() {
        let path = route
            .path
            .replace("{owner}", "alice")
            .replace("{name}", "x")
            .replace("{revision}", "x-r1");
        let method = Method::from_bytes(route.verb.as_str().as_bytes()).unwrap();
        let Needs::Permission(needed) = route.needs else {
            let token = t.bound(&[]);
            assert_eq!(t.call(method, &path, &token).await.code(), 200, "{path}");
            continue;
        };
        let others: Vec<&str> = every_permission()
            .into_iter()
            .filter(|p| *p != needed)
            .collect();
        let r = t.call(method.clone(), &path, &t.bound(&others)).await;
        assert_eq!(r.code(), 403, "{method} {path}: {}", r.text());
        assert_eq!(r.json()["permission"], needed);
        let r = t.call(method.clone(), &path, &t.bound(&[needed])).await;
        assert!(
            !matches!(r.code(), 401 | 403),
            "{method} {path}: {}",
            r.text()
        );
    }
}

#[tokio::test]
async fn cors_allows_the_proof_and_exposes_the_challenge_only_with_dpop() {
    for dpop in [true, false] {
        let t = start(dpop).await;
        let r = t
            .api
            .request(Method::OPTIONS, "/v1/me")
            .header("origin", WEB)
            .header("access-control-request-method", "GET")
            .header("access-control-request-headers", "authorization,dpop")
            .send()
            .await;
        assert_eq!(r.code(), 200);
        let allowed = r.header("access-control-allow-headers").unwrap().to_owned();
        assert_eq!(allowed.split(',').any(|h| h == "dpop"), dpop, "{allowed}");
        let r = t.api.get("/v1/me").header("origin", WEB).send().await;
        let exposed = r
            .header("access-control-expose-headers")
            .unwrap()
            .to_owned();
        assert_eq!(exposed.contains("www-authenticate"), dpop, "{exposed}");
        assert_eq!(exposed.split(',').any(|h| h == "date"), dpop, "{exposed}");
    }
}

#[derive(Clone, Default)]
struct Capture(Arc<watch::Sender<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.send_modify(|c| c.extend_from_slice(buf));
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Capture {
    type Writer = Capture;
    fn make_writer(&'a self) -> Capture {
        self.clone()
    }
}

#[tokio::test]
async fn no_token_and_no_proof_reaches_the_log() {
    let capture = Capture::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(capture.clone())
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let t = start(true).await;
    let token = t.bound(&["platform:agents.read"]);
    let htu = format!("{ORIGIN}/v1/me");
    let good = t.key.proof("GET", &htu, &token);
    let bad = t.key.proof("POST", &htu, &token);
    let authorization = format!("DPoP {token}");
    // Accepted, replayed, refused, and the bound token as a bearer.
    for proof in [&good, &good, &bad] {
        let _ = t
            .api
            .get("/v1/me")
            .header("authorization", &authorization)
            .header("dpop", proof)
            .send()
            .await;
    }
    let _ = t.api.get("/v1/me").token(&token).send().await;

    let log = String::from_utf8(capture.0.borrow().clone()).unwrap();
    assert!(!log.is_empty(), "the requests are logged");
    for secret in [&token, &good, &bad] {
        for part in secret.split('.') {
            assert!(!log.contains(part), "a part of a credential is in the log");
        }
    }
}
