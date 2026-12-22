//! DPoP (RFC 9449) as the authenticator reads it: every check of the proof, the binding of the token to the proof's
//! key, the bearer that is refused when its token is bound, and what a deployment without DPoP does. The cases mirror
//! the orchestrator's (`orch-auth-jwt`, `tests/dpop.rs`). Tokens come from a `TestIdp`, proofs from a `DpopKey`.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use aap_auth_oidc::testkit::{Alg, DpopKey, Signing, now};
use aap_auth_oidc::{DpopConfig, OidcAuthenticator, Tuning};
use aap_ports::{
    AuthError, Authenticator, DpopRequest, InvalidDpopToken, InvalidProof, InvalidToken, Principal,
};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::{Rig, SUBJECT, tuning};
use serde_json::{Map, Value, json};

const ORIGIN: &str = "https://chat.example.com";
const PATH: &str = "/v1/me";
const URL: &str = "https://chat.example.com/v1/me";

async fn rig_with(config: DpopConfig) -> Rig {
    let mut rig = Rig::new().await;
    rig.auth = rig.auth.with_dpop(&config).unwrap();
    rig
}

async fn rig() -> Rig {
    rig_with(DpopConfig::new([ORIGIN])).await
}

async fn request(
    auth: &OidcAuthenticator,
    token: &str,
    proofs: &[&str],
    method: &str,
    path: &str,
) -> Result<Principal, AuthError> {
    auth.authenticate_dpop(DpopRequest {
        token,
        proofs,
        method,
        path,
    })
    .await
}

async fn dpop(rig: &Rig, token: &str, proofs: &[&str]) -> Result<Principal, AuthError> {
    request(&rig.auth, token, proofs, "GET", PATH).await
}

fn bound(rig: &Rig, key: &DpopKey) -> String {
    let mut claims = rig.claims();
    claims.insert("cnf".into(), json!({"jkt": key.jkt()}));
    rig.mint(&claims, Signing::Published(Alg::Rs256))
}

fn proof_with(key: &DpopKey, token: &str, edit: impl FnOnce(&mut Map<String, Value>)) -> String {
    let mut claims = DpopKey::claims("GET", URL, token);
    edit(&mut claims);
    key.sign(&key.header(), &claims)
}

fn proof_refused(result: &Result<Principal, AuthError>) -> InvalidProof {
    match result {
        Err(AuthError::InvalidProof(why)) => *why,
        other => panic!("expected a refused proof, got {other:?}"),
    }
}

fn token_refused(result: &Result<Principal, AuthError>) -> InvalidDpopToken {
    match result {
        Err(AuthError::InvalidDpopToken(why)) => *why,
        other => panic!("expected a refused token, got {other:?}"),
    }
}

// --- accepted ---

#[tokio::test]
async fn a_valid_proof_and_bound_token_are_accepted_with_their_permissions() {
    let rig = rig().await;
    for key in [DpopKey::es256(), DpopKey::ed25519()] {
        let token = bound(&rig, &key);
        let proof = key.proof("GET", URL, &token);
        let principal = dpop(&rig, &token, &[&proof]).await.unwrap();
        assert_eq!(principal.subject(), SUBJECT, "{}", key.alg());
        assert!(principal.holds("platform:agents.read"));
    }
}

#[tokio::test]
async fn any_public_origin_is_accepted_and_query_and_fragment_are_ignored() {
    let rig = rig_with(DpopConfig::new([ORIGIN, "http://localhost:3000"])).await;
    let key = DpopKey::es256();
    let token = bound(&rig, &key);
    for htu in [
        URL,
        "http://localhost:3000/v1/me",
        "https://chat.example.com/v1/me?x=1#y",
        "https://CHAT.example.com:443/v1/me",
    ] {
        let proof = key.proof("GET", htu, &token);
        dpop(&rig, &token, &[&proof])
            .await
            .unwrap_or_else(|e| panic!("{htu}: {e}"));
    }
}

// --- the proof ---

#[tokio::test]
async fn exactly_one_proof_is_needed() {
    let rig = rig().await;
    let key = DpopKey::es256();
    let token = bound(&rig, &key);
    let one = key.proof("GET", URL, &token);
    let two = key.proof("GET", URL, &token);
    for proofs in [vec![], vec![one.as_str(), two.as_str()]] {
        assert_eq!(
            proof_refused(&dpop(&rig, &token, &proofs).await),
            InvalidProof::Count
        );
    }
    // Refused, so not spent.
    dpop(&rig, &token, &[&one]).await.unwrap();
}

#[tokio::test]
async fn a_malformed_proof_is_refused() {
    let rig = rig().await;
    let key = DpopKey::es256();
    let token = bound(&rig, &key);
    let huge = format!("{}{}", key.proof("GET", URL, &token), "A".repeat(9000));
    for bad in [
        "",
        "a",
        "a.b",
        "a.b.c",
        "a.b.c.d",
        "....",
        "e30.e30.e30",
        &huge,
    ] {
        proof_refused(&dpop(&rig, &token, &[bad]).await);
    }
}

#[tokio::test]
async fn the_method_must_be_the_requests() {
    let rig = rig().await;
    let key = DpopKey::es256();
    let token = bound(&rig, &key);
    for method in ["POST", "get"] {
        let proof = key.proof(method, URL, &token);
        assert_eq!(
            proof_refused(&dpop(&rig, &token, &[&proof]).await),
            InvalidProof::Method,
            "{method}"
        );
    }
}

#[tokio::test]
async fn the_url_must_be_a_public_origin_and_the_requests_path() {
    let rig = rig().await;
    let key = DpopKey::es256();
    let token = bound(&rig, &key);
    for htu in [
        "https://evil.example.com/v1/me",
        "http://chat.example.com/v1/me",
        "https://chat.example.com:8443/v1/me",
        "https://chat.example.com/v1/info",
        "https://chat.example.com/v1/me/",
        "https://user@chat.example.com/v1/me",
        "not a url",
        "",
    ] {
        let proof = key.proof("GET", htu, &token);
        assert_eq!(
            proof_refused(&dpop(&rig, &token, &[&proof]).await),
            InvalidProof::Url,
            "{htu:?}"
        );
    }
    let proof = key.proof("GET", URL, &token);
    let other = request(&rig.auth, &token, &[&proof], "GET", "/v1/info").await;
    assert_eq!(proof_refused(&other), InvalidProof::Url);
}

#[tokio::test]
async fn a_stale_proof_and_one_from_the_future_are_refused() {
    let rig = rig().await;
    let key = DpopKey::es256();
    let token = bound(&rig, &key);
    let at = |offset: i64| {
        proof_with(&key, &token, |c| {
            c.insert("iat".into(), json!(i64::try_from(now()).unwrap() + offset));
        })
    };
    dpop(&rig, &token, &[&at(-50)]).await.unwrap();
    dpop(&rig, &token, &[&at(3)]).await.unwrap();
    assert_eq!(
        proof_refused(&dpop(&rig, &token, &[&at(-70)]).await),
        InvalidProof::TooOld
    );
    for offset in [10, 3600] {
        assert_eq!(
            proof_refused(&dpop(&rig, &token, &[&at(offset)]).await),
            InvalidProof::FromFuture
        );
    }
}

#[tokio::test]
async fn the_window_is_configurable() {
    let rig = rig_with(DpopConfig {
        max_age_seconds: 600,
        future_skew_seconds: 60,
        ..DpopConfig::new([ORIGIN])
    })
    .await;
    let key = DpopKey::es256();
    let token = bound(&rig, &key);
    for (offset, accepted) in [(-500, true), (50, true), (-700, false), (90, false)] {
        let proof = proof_with(&key, &token, |c| {
            c.insert("iat".into(), json!(i64::try_from(now()).unwrap() + offset));
        });
        assert_eq!(
            dpop(&rig, &token, &[&proof]).await.is_ok(),
            accepted,
            "{offset}"
        );
    }
}

#[tokio::test]
async fn a_proof_is_good_once_and_another_keys_same_jti_is_not_a_replay() {
    let rig = rig().await;
    let (a, b) = (DpopKey::es256(), DpopKey::es256());
    let (ta, tb) = (bound(&rig, &a), bound(&rig, &b));
    let same = |c: &mut Map<String, Value>| {
        c.insert("jti".into(), json!("same"));
    };
    let one = proof_with(&a, &ta, same);
    dpop(&rig, &ta, &[&one]).await.unwrap();
    assert_eq!(
        proof_refused(&dpop(&rig, &ta, &[&one]).await),
        InvalidProof::Replayed
    );
    dpop(&rig, &tb, &[&proof_with(&b, &tb, same)])
        .await
        .unwrap();
    // A fresh proof for the same token and key is good.
    dpop(&rig, &ta, &[&a.proof("GET", URL, &ta)]).await.unwrap();
}

#[tokio::test]
async fn a_refused_request_does_not_spend_its_proof() {
    let rig = rig().await;
    let key = DpopKey::es256();
    let mut claims = rig.claims();
    claims.insert("cnf".into(), json!({"jkt": key.jkt()}));
    claims.insert("exp".into(), json!(now() - 3600));
    let token = rig.mint(&claims, Signing::Published(Alg::Rs256));
    let proof = key.proof("GET", URL, &token);
    for _ in 0..2 {
        assert_eq!(
            token_refused(&dpop(&rig, &token, &[&proof]).await),
            InvalidDpopToken::Token(InvalidToken::Expired)
        );
    }
}

#[tokio::test]
async fn concurrent_requests_with_one_proof_let_exactly_one_in() {
    let rig = rig().await;
    let key = DpopKey::es256();
    let token = bound(&rig, &key);
    let proof = key.proof("GET", URL, &token);
    let mut tasks = Vec::new();
    for _ in 0..16 {
        let (auth, token, proof) = (rig.auth.clone(), token.clone(), proof.clone());
        tasks.push(tokio::spawn(async move {
            request(&auth, &token, &[&proof], "GET", PATH).await.is_ok()
        }));
    }
    let mut accepted = 0;
    for task in tasks {
        accepted += usize::from(task.await.unwrap());
    }
    assert_eq!(accepted, 1);
}

#[tokio::test]
async fn a_full_replay_cache_refuses_as_unavailable_and_never_forgets() {
    let mut rig = Rig::with(
        |config| config,
        |_| Tuning {
            dpop_replay_capacity: 2,
            ..tuning()
        },
    )
    .await;
    rig.auth = rig.auth.with_dpop(&DpopConfig::new([ORIGIN])).unwrap();
    let key = DpopKey::es256();
    let token = bound(&rig, &key);
    let first = key.proof("GET", URL, &token);
    dpop(&rig, &token, &[&first]).await.unwrap();
    dpop(&rig, &token, &[&key.proof("GET", URL, &token)])
        .await
        .unwrap();
    let third = dpop(&rig, &token, &[&key.proof("GET", URL, &token)]).await;
    assert!(
        matches!(third, Err(AuthError::ReplayCacheFull)),
        "{third:?}"
    );
    assert_eq!(
        proof_refused(&dpop(&rig, &token, &[&first]).await),
        InvalidProof::Replayed
    );
}

#[tokio::test]
async fn ath_must_be_the_hash_of_this_token() {
    let rig = rig().await;
    let key = DpopKey::es256();
    let token = bound(&rig, &key);
    let proof = key.proof("GET", URL, "another-token");
    assert_eq!(
        proof_refused(&dpop(&rig, &token, &[&proof]).await),
        InvalidProof::TokenHash
    );
    for ath in [json!(""), json!("AAAA"), json!(5)] {
        let proof = proof_with(&key, &token, |c| {
            c.insert("ath".into(), ath.clone());
        });
        proof_refused(&dpop(&rig, &token, &[&proof]).await);
    }
}

#[tokio::test]
async fn a_proof_missing_a_claim_or_with_a_bad_jti_is_refused() {
    let rig = rig().await;
    let key = DpopKey::es256();
    let token = bound(&rig, &key);
    for claim in ["jti", "htm", "htu", "iat", "ath"] {
        let proof = proof_with(&key, &token, |c| {
            c.remove(claim);
        });
        proof_refused(&dpop(&rig, &token, &[&proof]).await);
    }
    for jti in [String::new(), "x".repeat(300)] {
        let proof = proof_with(&key, &token, |c| {
            c.insert("jti".into(), json!(jti));
        });
        assert_eq!(
            proof_refused(&dpop(&rig, &token, &[&proof]).await),
            InvalidProof::Jti
        );
    }
}

#[tokio::test]
async fn a_key_with_private_material_is_refused() {
    let rig = rig().await;
    for key in [DpopKey::es256(), DpopKey::ed25519()] {
        let token = bound(&rig, &key);
        for member in ["d", "p", "q", "dp", "dq", "qi", "oth", "k"] {
            let mut header = key.header();
            header["jwk"]
                .as_object_mut()
                .unwrap()
                .insert(member.into(), json!("AAAA"));
            let proof = key.sign(&header, &DpopKey::claims("GET", URL, &token));
            assert_eq!(
                proof_refused(&dpop(&rig, &token, &[&proof]).await),
                InvalidProof::Key,
                "{member}"
            );
        }
    }
}

#[tokio::test]
async fn typ_must_be_dpop_jwt() {
    let rig = rig().await;
    let key = DpopKey::es256();
    let token = bound(&rig, &key);
    for typ in [
        Some("JWT"),
        Some("dpop"),
        Some("DPOP+JWT"),
        Some("at+jwt"),
        None,
    ] {
        let mut header = key.header();
        match typ {
            Some(typ) => header.insert("typ".into(), json!(typ)),
            None => header.remove("typ"),
        };
        let proof = key.sign(&header, &DpopKey::claims("GET", URL, &token));
        assert_eq!(
            proof_refused(&dpop(&rig, &token, &[&proof]).await),
            InvalidProof::Type,
            "{typ:?}"
        );
    }
}

#[tokio::test]
async fn alg_none_hmac_rsa_and_the_rest_are_refused() {
    let rig = rig().await;
    let key = DpopKey::es256();
    let token = bound(&rig, &key);
    for alg in [
        "HS256", "HS512", "RS256", "PS256", "ES384", "none", "None", "x",
    ] {
        let mut header = key.header();
        header.insert("alg".into(), json!(alg));
        let proof = key.sign(&header, &DpopKey::claims("GET", URL, &token));
        proof_refused(&dpop(&rig, &token, &[&proof]).await);
    }
    // Unsigned, as an attacker would make it.
    let mut header = key.header();
    header.insert("alg".into(), json!("none"));
    let part = |v: &Map<String, Value>| URL_SAFE_NO_PAD.encode(serde_json::to_vec(v).unwrap());
    let unsigned = format!(
        "{}.{}.",
        part(&header),
        part(&DpopKey::claims("GET", URL, &token))
    );
    proof_refused(&dpop(&rig, &token, &[&unsigned]).await);
}

#[tokio::test]
async fn the_key_must_be_the_one_that_signed_and_of_the_algorithms_kind() {
    let rig = rig().await;
    let (a, b) = (DpopKey::es256(), DpopKey::es256());
    let token = bound(&rig, &a);
    let forged = b.sign(&a.header(), &DpopKey::claims("GET", URL, &token));
    assert_eq!(
        proof_refused(&dpop(&rig, &token, &[&forged]).await),
        InvalidProof::Signature
    );
    for (key, alg) in [(&DpopKey::ed25519(), "ES256"), (&a, "EdDSA")] {
        let mut header = key.header();
        header.insert("alg".into(), json!(alg));
        let proof = key.sign(&header, &DpopKey::claims("GET", URL, &token));
        assert_eq!(
            proof_refused(&dpop(&rig, &token, &[&proof]).await),
            InvalidProof::Key
        );
    }
    for jwk in [
        None,
        Some(json!("x")),
        Some(json!({"kty": "EC", "crv": "P-384", "x": "AAAA", "y": "AAAA"})),
        Some(json!({"kty": "EC", "crv": "P-256", "x": "AAAA", "y": "AAAA"})),
        Some(json!({"kty": "oct"})),
        Some(json!({"kty": "RSA", "n": "AQAB", "e": "AQAB"})),
    ] {
        let mut header = a.header();
        match &jwk {
            Some(jwk) => header.insert("jwk".into(), jwk.clone()),
            None => header.remove("jwk"),
        };
        let proof = a.sign(&header, &DpopKey::claims("GET", URL, &token));
        let why = proof_refused(&dpop(&rig, &token, &[&proof]).await);
        // A `jwk` that is no key at all is refused by the header's own parse.
        assert!(
            matches!(why, InvalidProof::Key | InvalidProof::Malformed),
            "{jwk:?}: {why:?}"
        );
    }
}

// --- the token and its binding ---

#[tokio::test]
async fn the_token_must_be_bound_to_the_proofs_key_and_to_nothing_else() {
    let rig = rig().await;
    let (owner, thief) = (DpopKey::es256(), DpopKey::es256());
    let token = bound(&rig, &owner);
    let proof = thief.proof("GET", URL, &token);
    assert_eq!(
        token_refused(&dpop(&rig, &token, &[&proof]).await),
        InvalidDpopToken::OtherKey
    );

    let with_cnf = |cnf: Option<Value>| {
        let mut claims = rig.claims();
        if let Some(cnf) = cnf {
            claims.insert("cnf".into(), cnf);
        }
        rig.mint(&claims, Signing::Published(Alg::Rs256))
    };
    for cnf in [
        None,
        Some(json!({})),
        Some(json!({"x5t#S256": "abc"})),
        Some(json!({"jkt": 5})),
        Some(json!("jkt")),
        Some(Value::Null),
    ] {
        let token = with_cnf(cnf.clone());
        let proof = owner.proof("GET", URL, &token);
        assert_eq!(
            token_refused(&dpop(&rig, &token, &[&proof]).await),
            InvalidDpopToken::NotBound,
            "{cnf:?}"
        );
    }
    // Bound to the key and to a certificate this API cannot check.
    let token = with_cnf(Some(json!({"jkt": owner.jkt(), "x5t#S256": "abc"})));
    let proof = owner.proof("GET", URL, &token);
    assert_eq!(
        token_refused(&dpop(&rig, &token, &[&proof]).await),
        InvalidDpopToken::Token(InvalidToken::BoundToken)
    );
}

#[tokio::test]
async fn the_token_is_validated_as_a_bearer_is_and_refused_as_a_dpop_token() {
    let rig = rig().await;
    let key = DpopKey::es256();
    let mint = |edit: &dyn Fn(&mut Map<String, Value>), signing| {
        let mut claims = rig.claims();
        claims.insert("cnf".into(), json!({"jkt": key.jkt()}));
        edit(&mut claims);
        rig.mint(&claims, signing)
    };
    let rs = Signing::Published(Alg::Rs256);
    let cases = [
        mint(
            &|c| {
                c.insert("exp".into(), json!(now() - 3600));
            },
            rs,
        ),
        mint(
            &|c| {
                c.insert("aud".into(), json!("other"));
            },
            rs,
        ),
        mint(
            &|c| {
                c.insert("iss".into(), json!("https://evil.example"));
            },
            rs,
        ),
        mint(&|_| {}, Signing::Unpublished(Alg::Rs256)),
        mint(&|_| {}, Signing::NoneAlg),
        mint(&|_| {}, Signing::Hs256WithPublicKey),
        String::new(),
    ];
    for token in cases {
        let proof = key.proof("GET", URL, &token);
        let result = dpop(&rig, &token, &[&proof]).await;
        assert!(
            matches!(
                result,
                Err(AuthError::InvalidDpopToken(InvalidDpopToken::Token(_)))
            ),
            "{result:?}"
        );
    }
}

#[tokio::test]
async fn with_dpop_a_bound_token_is_no_bearer_and_an_unbound_one_still_is() {
    let rig = rig().await;
    let key = DpopKey::es256();
    let mut certificate = rig.claims();
    certificate.insert("cnf".into(), json!({"x5t#S256": "abc"}));
    for token in [
        bound(&rig, &key),
        rig.mint(&certificate, Signing::Published(Alg::Rs256)),
    ] {
        assert_eq!(
            token_refused(&rig.check(&token).await),
            InvalidDpopToken::Token(InvalidToken::BoundToken)
        );
    }
    rig.check_claims(&rig.claims()).await.unwrap();
    assert!(matches!(
        rig.auth.authenticate(None).await,
        Err(AuthError::Missing)
    ));
}

#[tokio::test]
async fn without_dpop_nothing_changes() {
    let rig = Rig::new().await;
    assert!(!rig.auth.accepts_dpop());
    let key = DpopKey::es256();
    let token = bound(&rig, &key);
    let proof = key.proof("GET", URL, &token);
    assert!(matches!(
        dpop(&rig, &token, &[&proof]).await,
        Err(AuthError::Missing)
    ));
    assert!(matches!(
        rig.check(&token).await,
        Err(AuthError::Invalid(InvalidToken::BoundToken))
    ));
    rig.check_claims(&rig.claims()).await.unwrap();
}

#[tokio::test]
async fn a_refusal_never_shows_a_token_or_a_proof() {
    let rig = rig().await;
    let (owner, thief) = (DpopKey::es256(), DpopKey::es256());
    let token = bound(&rig, &owner);
    let proof = thief.proof("POST", URL, &token);
    let results = [
        dpop(&rig, &token, &[&proof]).await,
        dpop(&rig, &token, &[&thief.proof("GET", URL, &token)]).await,
        dpop(&rig, &token, &[&proof, &proof]).await,
        rig.check(&token).await,
    ];
    let secrets = [
        token.as_str(),
        proof.as_str(),
        token.split('.').nth(1).unwrap(),
        proof.split('.').nth(1).unwrap(),
    ];
    for result in results {
        let shown = format!("{result:?}");
        let error = result.unwrap_err().to_string();
        for secret in secrets {
            assert!(
                !shown.contains(secret) && !error.contains(secret),
                "{shown}"
            );
        }
    }
}

#[test]
fn the_file_block_is_the_orchestrators_and_refuses_an_unknown_key() {
    let config: DpopConfig = serde_yaml::from_str("publicOrigins: [https://a.example]").unwrap();
    assert_eq!(
        (config.max_age_seconds, config.future_skew_seconds),
        (60, 5)
    );
    let config: DpopConfig = serde_yaml::from_str(
        "{publicOrigins: [https://a.example], maxAgeSeconds: 30, futureSkewSeconds: 2}",
    )
    .unwrap();
    assert_eq!(
        (config.max_age_seconds, config.future_skew_seconds),
        (30, 2)
    );
    assert!(serde_yaml::from_str::<DpopConfig>("{publicOrigin: [x]}").is_err());
    assert!(serde_yaml::from_str::<DpopConfig>("{}").is_err());
}
