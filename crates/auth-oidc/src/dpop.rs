//! DPoP, proof of possession of a token's key (RFC 9449), checked by the resource server. The orchestrator of
//! another-agentic-system checks the same proof (its `orch-auth-jwt`, `dpop` module), so that one client works with
//! both: the same rules, limits, algorithms and configuration names.
//!
//! # What is checked, in this order
//!
//! 1. **One proof**: exactly one `DPoP` header, one JWT of at most 8 KiB.
//! 2. **Header**: `typ` is `dpop+jwt`; `alg` is `ES256` or `EdDSA`; `jwk` is the client's **public** key of that
//!    kind (P-256 or Ed25519), with its coordinates in full, and without a private or symmetric member.
//! 3. **Signature** by that `jwk`.
//! 4. **Claims**: `htm` is the request's method; `htu`, without query and fragment, is one of the configured public
//!    origins followed by the request's path (the API sits behind an edge and reads no forwarded header); `iat` is
//!    within the maximum age and the future skew; `jti` is present; `ath` is the hash of the access token.
//! 5. **After the token is valid and bound** to the proof's key: the `jti` has not been seen. Recording it last means
//!    a caller who holds no valid token cannot fill the cache. Once it is recorded, `iat` is checked again, so a
//!    proof that expired while the token was checked is refused.
//!
//! # Replay
//!
//! The `jti`s seen are kept **in the memory of this process**, for as long as a proof stays valid (the age, the
//! skew and one second for the clock's rounding), at most [`REPLAY_CAPACITY`] of them: past that every DPoP request is refused as unavailable until the oldest
//! expire. **The API keeps no shared store, so a deployment of several replicas accepts a proof once per replica
//! within that window**, and a restart forgets what was seen.

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use aap_ports::{AuthError, DpopRequest, InvalidProof};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jsonwebtoken::jwk::{Jwk, ThumbprintHash};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use serde::Deserialize;
use serde_json::{Map, Value};
use tokio::sync::watch;
use url::Url;

use crate::config::ConfigError;

/// How old a proof's `iat` may be by default, in seconds.
pub const DEFAULT_MAX_AGE_SECONDS: u64 = 60;

/// How far ahead of this process's clock a proof's `iat` may be by default, in seconds.
pub const DEFAULT_FUTURE_SKEW_SECONDS: u64 = 5;

/// The largest `maxAgeSeconds` accepted.
pub const MAX_AGE_LIMIT_SECONDS: u64 = 600;

/// The largest `futureSkewSeconds` accepted.
pub const FUTURE_SKEW_LIMIT_SECONDS: u64 = 60;

/// How many `jti`s are remembered at most.
pub const REPLAY_CAPACITY: usize = 100_000;

/// The longest proof read (8 KiB).
pub const MAX_PROOF_BYTES: usize = 8 * 1024;

/// The longest `jti` read.
const MAX_JTI_BYTES: usize = 256;

/// The members of a JWK that only a private or symmetric key has (RFC 7518 §6).
const PRIVATE_MEMBERS: [&str; 8] = ["d", "p", "q", "dp", "dq", "qi", "oth", "k"];

fn default_max_age() -> u64 {
    DEFAULT_MAX_AGE_SECONDS
}

fn default_future_skew() -> u64 {
    DEFAULT_FUTURE_SKEW_SECONDS
}

/// The `auth.dpop` block of the Platform API's file. Its names are the orchestrator's.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DpopConfig {
    /// The origins clients call this API at (`https://chat.example.com`): a proof's `htu` must be one of them
    /// followed by the request's path. Each is an `http(s)` origin with no path, query, fragment, credentials or
    /// trailing slash. At least one.
    pub public_origins: Vec<String>,
    /// How old a proof's `iat` may be, 1 to 600 seconds.
    #[serde(default = "default_max_age")]
    pub max_age_seconds: u64,
    /// How far ahead of the clock a proof's `iat` may be, 0 to 60 seconds.
    #[serde(default = "default_future_skew")]
    pub future_skew_seconds: u64,
}

impl DpopConfig {
    /// DPoP for requests made to `public_origins`, with the default window.
    pub fn new(public_origins: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            public_origins: public_origins.into_iter().map(Into::into).collect(),
            max_age_seconds: DEFAULT_MAX_AGE_SECONDS,
            future_skew_seconds: DEFAULT_FUTURE_SKEW_SECONDS,
        }
    }

    /// Whether this configuration can work.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] for no origin, an entry that is not an origin, or a window out of range.
    pub fn validate(&self) -> Result<(), ConfigError> {
        self.origins().map(|_| ())
    }

    fn origins(&self) -> Result<Vec<Url>, ConfigError> {
        if self.public_origins.is_empty() {
            return Err(ConfigError::NoDpopOrigin);
        }
        if !(1..=MAX_AGE_LIMIT_SECONDS).contains(&self.max_age_seconds)
            || self.future_skew_seconds > FUTURE_SKEW_LIMIT_SECONDS
        {
            return Err(ConfigError::DpopWindow);
        }
        self.public_origins
            .iter()
            .map(|text| origin(text).ok_or(ConfigError::DpopOrigin))
            .collect()
    }
}

/// A public origin as a URL: `http(s)://host[:port]`, with nothing before the host or after the port.
fn origin(text: &str) -> Option<Url> {
    if text != text.trim() || text.ends_with('/') {
        return None;
    }
    let url = Url::parse(text).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

/// Whether the origin is plain `http` to somewhere other than this machine.
fn plain_http_elsewhere(origin: &Url) -> bool {
    origin.scheme() == "http"
        && !matches!(origin.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
}

/// The `jti`s seen, oldest first. Every entry is kept for the same time, so the order of insertion is the order of
/// expiry and eviction only looks at the front.
#[derive(Default)]
struct Seen {
    order: VecDeque<(Instant, String)>,
    set: HashSet<String>,
}

/// What recording a `jti` came to.
#[derive(Debug, PartialEq, Eq)]
enum Admit {
    Fresh,
    Replayed,
    Full,
}

impl Seen {
    fn admit(&mut self, key: &str, now: Instant, keep: Duration, capacity: usize) -> Admit {
        while self
            .order
            .front()
            .is_some_and(|(expires, _)| *expires <= now)
        {
            if let Some((_, old)) = self.order.pop_front() {
                self.set.remove(&old);
            }
        }
        if self.set.contains(key) {
            return Admit::Replayed;
        }
        if self.order.len() >= capacity {
            return Admit::Full;
        }
        self.set.insert(key.to_owned());
        self.order.push_back((now + keep, key.to_owned()));
        Admit::Fresh
    }
}

/// A proof that passed every check that does not need the token to be valid.
pub(crate) struct Proven {
    /// The RFC 7638 SHA-256 thumbprint of the proof's key, which the token's `cnf.jkt` must equal.
    pub(crate) jkt: String,
    /// What the replay cache remembers: the key and the `jti`.
    replay_key: String,
    /// The proof's `iat`, to be checked again once it is recorded.
    iat: i64,
}

/// The claims of a proof this reads. `nonce` and the rest are ignored.
#[derive(Deserialize)]
struct Claims {
    jti: String,
    htm: String,
    htu: String,
    iat: i64,
    ath: String,
}

/// The DPoP checks of one authenticator.
pub(crate) struct Dpop {
    origins: Vec<Url>,
    max_age: i64,
    future_skew: i64,
    keep: Duration,
    capacity: usize,
    /// A `watch` channel used as a cell: nothing is awaited while it is changed.
    seen: watch::Sender<Seen>,
}

fn b64_exact(text: &str, len: usize) -> bool {
    URL_SAFE_NO_PAD
        .decode(text)
        .is_ok_and(|bytes| bytes.len() == len)
}

/// The proof's key, read from the header's `jwk`: only the members of a public key of the kind `alg` signs with.
fn read_key(alg: Algorithm, raw: Option<&Value>) -> Result<(Jwk, DecodingKey), InvalidProof> {
    let raw = raw.and_then(Value::as_object).ok_or(InvalidProof::Key)?;
    if PRIVATE_MEMBERS.iter().any(|m| raw.contains_key(*m)) {
        return Err(InvalidProof::Key);
    }
    let text = |name: &str| raw.get(name).and_then(Value::as_str);
    let coordinate = |name: &str| {
        text(name)
            .filter(|v| b64_exact(v, 32))
            .ok_or(InvalidProof::Key)
    };
    let (members, key) = match (alg, text("kty"), text("crv")) {
        (Algorithm::ES256, Some("EC"), Some("P-256")) => {
            let (x, y) = (coordinate("x")?, coordinate("y")?);
            let key = DecodingKey::from_ec_components(x, y).map_err(|_| InvalidProof::Key)?;
            (
                serde_json::json!({"kty": "EC", "crv": "P-256", "x": x, "y": y}),
                key,
            )
        }
        (Algorithm::EdDSA, Some("OKP"), Some("Ed25519")) => {
            let x = coordinate("x")?;
            let key = DecodingKey::from_ed_components(x).map_err(|_| InvalidProof::Key)?;
            (
                serde_json::json!({"kty": "OKP", "crv": "Ed25519", "x": x}),
                key,
            )
        }
        _ => return Err(InvalidProof::Key),
    };
    let jwk = serde_json::from_value::<Jwk>(members).map_err(|_| InvalidProof::Key)?;
    Ok((jwk, key))
}

/// The time now, in seconds since the epoch.
fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(i64::MAX)
}

impl Dpop {
    pub(crate) fn new(config: &DpopConfig, capacity: usize) -> Result<Self, ConfigError> {
        let origins = config.origins()?;
        if origins.iter().any(plain_http_elsewhere) {
            tracing::warn!(
                "a DPoP public origin is plain http; tokens and proofs would cross the network in the clear"
            );
        }
        let secs = |s: u64| i64::try_from(s).unwrap_or(i64::MAX);
        Ok(Self {
            origins,
            max_age: secs(config.max_age_seconds),
            future_skew: secs(config.future_skew_seconds),
            // A proof is good until `iat + maxAge`, and its `iat` may be `futureSkew` ahead of the clock. The
            // clock is read in whole seconds, rounded down, so it is good for up to one second more than that:
            // the record must not expire before the proof does.
            keep: Duration::from_secs(config.max_age_seconds + config.future_skew_seconds + 1),
            capacity,
            seen: watch::Sender::new(Seen::default()),
        })
    }

    /// Whether `htu` is this request's public URL, ignoring its query and fragment.
    fn htu_matches(&self, htu: &str, path: &str) -> bool {
        let Ok(mut given) = Url::parse(htu) else {
            return false;
        };
        if !matches!(given.scheme(), "http" | "https")
            || !given.username().is_empty()
            || given.password().is_some()
        {
            return false;
        }
        given.set_query(None);
        given.set_fragment(None);
        self.origins.iter().any(|origin| {
            let mut expected = origin.clone();
            expected.set_path(if path.is_empty() { "/" } else { path });
            expected == given
        })
    }

    /// Whether a proof issued at `iat` is inside the window at `now`, both in whole seconds since the epoch.
    fn in_window(&self, iat: i64, now: i64) -> Result<(), InvalidProof> {
        if iat < now.saturating_sub(self.max_age) {
            return Err(InvalidProof::TooOld);
        }
        if iat > now.saturating_add(self.future_skew) {
            return Err(InvalidProof::FromFuture);
        }
        Ok(())
    }

    /// Every check of the proof that needs neither the token to be valid nor any state.
    pub(crate) fn check_proof(&self, request: &DpopRequest<'_>) -> Result<Proven, InvalidProof> {
        let [proof] = request.proofs else {
            return Err(InvalidProof::Count);
        };
        if proof.is_empty() || proof.len() > MAX_PROOF_BYTES {
            return Err(InvalidProof::Malformed);
        }
        // The header twice: as JSON, to see the members a typed key would drop (a private `d`), and as the library
        // reads it (which refuses `none` and an algorithm it does not know).
        let raw_header = proof
            .split('.')
            .next()
            .and_then(|part| URL_SAFE_NO_PAD.decode(part).ok())
            .and_then(|bytes| serde_json::from_slice::<Map<String, Value>>(&bytes).ok())
            .ok_or(InvalidProof::Malformed)?;
        let header = decode_header(proof).map_err(|_| InvalidProof::Malformed)?;
        if header.typ.as_deref() != Some("dpop+jwt") {
            return Err(InvalidProof::Type);
        }
        if !matches!(header.alg, Algorithm::ES256 | Algorithm::EdDSA) {
            return Err(InvalidProof::Algorithm);
        }
        let (jwk, key) = read_key(header.alg, raw_header.get("jwk"))?;
        let mut validation = Validation::new(header.alg);
        validation.validate_exp = false;
        validation.validate_nbf = false;
        validation.validate_aud = false;
        validation.set_required_spec_claims::<&str>(&[]);
        let claims = decode::<Claims>(proof, &key, &validation)
            .map_err(|_| InvalidProof::Signature)?
            .claims;

        if claims.htm != request.method {
            return Err(InvalidProof::Method);
        }
        if !self.htu_matches(&claims.htu, request.path) {
            return Err(InvalidProof::Url);
        }
        let now = unix_now();
        self.in_window(claims.iat, now)?;
        if claims.jti.is_empty() || claims.jti.len() > MAX_JTI_BYTES {
            return Err(InvalidProof::Jti);
        }
        let hash = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, request.token.as_bytes());
        if claims.ath != URL_SAFE_NO_PAD.encode(hash.as_ref()) {
            return Err(InvalidProof::TokenHash);
        }
        let jkt = jwk
            .thumbprint(ThumbprintHash::SHA256)
            .map_err(|_| InvalidProof::Key)?;
        Ok(Proven {
            replay_key: format!("{jkt}:{}", claims.jti),
            iat: claims.iat,
            jkt,
        })
    }

    /// Remembers the proof's `jti`, and says it was not seen within the window.
    ///
    /// # Errors
    ///
    /// [`AuthError::InvalidProof`] for a proof that was seen; [`AuthError::ReplayCacheFull`] when there is no room
    /// to remember one.
    pub(crate) fn admit(&self, proven: &Proven) -> Result<(), AuthError> {
        self.admit_at(proven, Instant::now(), unix_now)
    }

    /// [`Self::admit`] with both clocks given: `now` for the records, `wall` in seconds since the epoch.
    fn admit_at(
        &self,
        proven: &Proven,
        now: Instant,
        wall: impl FnOnce() -> i64,
    ) -> Result<(), AuthError> {
        let mut admitted = Admit::Full;
        self.seen.send_modify(|seen| {
            admitted = seen.admit(&proven.replay_key, now, self.keep, self.capacity);
        });
        match admitted {
            // Checked again, on a clock read after the record: validating the token takes time, and a record
            // of this proof may have expired meanwhile. The proof stays recorded.
            Admit::Fresh => self
                .in_window(proven.iat, wall())
                .map_err(AuthError::InvalidProof),
            Admit::Replayed => Err(AuthError::InvalidProof(InvalidProof::Replayed)),
            Admit::Full => Err(AuthError::ReplayCacheFull),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const KEEP: Duration = Duration::from_secs(65);

    #[test]
    fn a_jti_is_fresh_once_and_then_replayed_until_it_expires() {
        let mut seen = Seen::default();
        let t0 = Instant::now();
        assert_eq!(seen.admit("a", t0, KEEP, 10), Admit::Fresh);
        assert_eq!(
            seen.admit("a", t0 + Duration::from_secs(64), KEEP, 10),
            Admit::Replayed
        );
        assert_eq!(seen.admit("a", t0 + KEEP, KEEP, 10), Admit::Fresh);
    }

    #[test]
    fn a_jti_is_remembered_for_as_long_as_its_proof_can_be_accepted() {
        let dpop = Dpop::new(&DpopConfig::new(["https://a.example"]), 10).unwrap();
        // The worst case: admitted right as a second begins, with an `iat` as far ahead as allowed.
        let admitted = 1_000;
        let iat = admitted + dpop.future_skew;
        let last = iat + dpop.max_age;
        assert!(dpop.in_window(iat, last).is_ok());
        assert!(dpop.in_window(iat, last + 1).is_err());

        let mut seen = Seen::default();
        let t0 = Instant::now();
        assert_eq!(seen.admit("a", t0, dpop.keep, 10), Admit::Fresh);
        // The clock still reads `last` until just before the next second begins.
        let still_valid = Duration::from_secs(u64::try_from(last - admitted).unwrap())
            + Duration::from_millis(999);
        assert_eq!(
            seen.admit("a", t0 + still_valid, dpop.keep, 10),
            Admit::Replayed
        );
    }

    #[test]
    fn a_proof_admitted_after_its_window_is_refused_though_its_record_is_gone() {
        let dpop = Dpop::new(&DpopConfig::new(["https://a.example"]), 10).unwrap();
        let proven = Proven {
            jkt: "k".to_owned(),
            replay_key: "k:a".to_owned(),
            iat: 1_000,
        };
        let t0 = Instant::now();
        assert!(dpop.admit_at(&proven, t0, || proven.iat).is_ok());

        // A replay that passed the first `iat` check, then stalled until the record expired.
        let past = proven.iat + dpop.max_age + 1;
        let refused = dpop.admit_at(&proven, t0 + dpop.keep, || {
            // The clock is read only once the proof is recorded.
            assert!(dpop.seen.borrow().set.contains("k:a"));
            past
        });
        assert!(matches!(
            refused,
            Err(AuthError::InvalidProof(InvalidProof::TooOld))
        ));
    }

    #[test]
    fn expired_entries_are_evicted_so_the_cache_stays_bounded() {
        let mut seen = Seen::default();
        let t0 = Instant::now();
        for i in 0..100 {
            let at = t0 + Duration::from_secs(i);
            assert_eq!(seen.admit(&format!("k{i}"), at, KEEP, 1000), Admit::Fresh);
        }
        assert_eq!(seen.order.len(), 65, "only the last 65 s are kept");
        assert_eq!(seen.set.len(), seen.order.len());
    }

    #[test]
    fn a_full_cache_refuses_and_never_forgets_a_live_entry() {
        let mut seen = Seen::default();
        let t0 = Instant::now();
        assert_eq!(seen.admit("a", t0, KEEP, 2), Admit::Fresh);
        assert_eq!(seen.admit("b", t0, KEEP, 2), Admit::Fresh);
        assert_eq!(seen.admit("c", t0, KEEP, 2), Admit::Full);
        assert_eq!(seen.admit("a", t0, KEEP, 2), Admit::Replayed);
        assert_eq!(seen.admit("c", t0 + KEEP, KEEP, 2), Admit::Fresh);
    }

    #[test]
    fn htu_is_compared_by_origin_and_path_without_query_or_fragment() {
        let dpop = Dpop::new(
            &DpopConfig::new(["https://chat.example.com", "http://localhost:3000"]),
            10,
        )
        .unwrap();
        let ok = |htu: &str, path: &str| dpop.htu_matches(htu, path);
        assert!(ok("https://chat.example.com/v1/me", "/v1/me"));
        assert!(ok("https://CHAT.example.com:443/v1/me", "/v1/me"));
        assert!(ok("https://chat.example.com/v1/me?x=1#y", "/v1/me"));
        assert!(ok("http://localhost:3000/v1/me", "/v1/me"));
        assert!(!ok("https://chat.example.com/v1/me", "/v1/info"));
        assert!(!ok("https://evil.example.com/v1/me", "/v1/me"));
        assert!(!ok("http://chat.example.com/v1/me", "/v1/me"));
        assert!(!ok("https://chat.example.com:8443/v1/me", "/v1/me"));
        assert!(!ok("https://u@chat.example.com/v1/me", "/v1/me"));
        assert!(!ok("not a url", "/v1/me"));
        assert!(!ok("javascript:alert(1)", "/v1/me"));
    }

    #[test]
    fn a_configuration_needs_origins_and_a_window_in_range() {
        for ok in [
            "https://chat.example.com",
            "http://localhost:3000",
            "https://a.b:8443",
        ] {
            assert!(DpopConfig::new([ok]).validate().is_ok(), "{ok}");
        }
        for bad in [
            "chat.example.com",
            "ftp://chat.example.com",
            "https://u:p@chat.example.com",
            "https://chat.example.com/",
            "https://chat.example.com/app",
            "https://chat.example.com?x=1",
            "https://chat.example.com#x",
            " https://chat.example.com",
            "",
        ] {
            assert!(
                matches!(
                    DpopConfig::new([bad]).validate(),
                    Err(ConfigError::DpopOrigin)
                ),
                "{bad}"
            );
        }
        assert!(matches!(
            DpopConfig::new(Vec::<String>::new()).validate(),
            Err(ConfigError::NoDpopOrigin)
        ));
        for (age, skew) in [(0, 5), (601, 5), (60, 61)] {
            let config = DpopConfig {
                max_age_seconds: age,
                future_skew_seconds: skew,
                ..DpopConfig::new(["https://a.example"])
            };
            assert!(
                matches!(config.validate(), Err(ConfigError::DpopWindow)),
                "{age} {skew}"
            );
        }
    }
}
