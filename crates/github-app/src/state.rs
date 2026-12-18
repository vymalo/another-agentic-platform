//! The `state` of a manifest flow: what GitHub gives back with the code, so that the callback knows
//! whom the App is for without a session. Signed (HMAC-SHA256) and time-limited.

use aws_lc_rs::hmac;
use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};

use crate::ports::AppScope;

/// What the state says.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Payload {
    /// The person's subject.
    pub person: String,
    pub scope: AppScope,
    /// The organisation the App is registered under, if not the person's own account.
    pub org: Option<String>,
    /// The App's hook id, minted when the flow starts so that it is in the manifest's webhook
    /// address and comes back with the code.
    pub hook: String,
    /// Seconds since the epoch after which the state is refused.
    pub exp: u64,
    /// So that two states for the same request differ.
    pub nonce: String,
}

/// Why a state is refused.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    Malformed,
    BadSignature,
    Expired,
}

/// The longest tag the callback decodes: an HMAC-SHA256 tag is 32 bytes, 43 base64url characters (44 with padding).
const MAX_TAG_LEN: usize = 44;

pub(crate) struct StateKey(hmac::Key);

impl StateKey {
    pub(crate) fn new(secret: &[u8]) -> Self {
        Self(hmac::Key::new(hmac::HMAC_SHA256, secret))
    }

    pub(crate) fn sign(
        &self,
        person: &str,
        scope: &AppScope,
        org: Option<&str>,
        hook: &str,
        exp: u64,
    ) -> String {
        let mut nonce = [0u8; 12];
        // A system that cannot give 12 random bytes cannot serve at all.
        let _ = SystemRandom::new().fill(&mut nonce);
        let payload = Payload {
            person: person.to_owned(),
            scope: scope.clone(),
            org: org.map(str::to_owned),
            hook: hook.to_owned(),
            exp,
            nonce: URL_SAFE_NO_PAD.encode(nonce),
        };
        let body = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&payload).unwrap_or_default());
        let tag = hmac::sign(&self.0, body.as_bytes());
        format!("{body}.{}", URL_SAFE_NO_PAD.encode(tag.as_ref()))
    }

    pub(crate) fn verify(&self, state: &str, now: u64) -> Result<Payload, Refused> {
        let (body, tag) = state.split_once('.').ok_or(Refused::Malformed)?;
        // The callback is unauthenticated and `state` is the caller's: bound the tag before decoding it.
        if tag.len() > MAX_TAG_LEN {
            return Err(Refused::Malformed);
        }
        let tag = URL_SAFE_NO_PAD
            .decode(tag)
            .map_err(|_| Refused::Malformed)?;
        // `verify` compares in constant time.
        hmac::verify(&self.0, body.as_bytes(), &tag).map_err(|_| Refused::BadSignature)?;
        let raw = URL_SAFE_NO_PAD
            .decode(body)
            .map_err(|_| Refused::Malformed)?;
        let payload: Payload = serde_json::from_slice(&raw).map_err(|_| Refused::Malformed)?;
        if payload.exp < now {
            return Err(Refused::Expired);
        }
        Ok(payload)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> StateKey {
        StateKey::new(b"a-test-secret-of-some-length-00")
    }

    #[test]
    fn a_signed_state_is_read_back_until_it_expires() {
        let state = key().sign("sub", &AppScope::Person, None, "hook", 100);
        assert_eq!(key().verify(&state, 50).map(|p| p.hook), Ok("hook".into()));
        assert_eq!(key().verify(&state, 101).map(|_| ()), Err(Refused::Expired));
    }

    #[test]
    fn a_tag_longer_than_an_hmac_tag_is_refused_before_it_is_decoded() {
        let state = key().sign("sub", &AppScope::Person, None, "hook", 100);
        let body = state.split('.').next().unwrap_or_default();
        let long = format!("{body}.{}", "A".repeat(10_000));
        assert_eq!(key().verify(&long, 50).map(|_| ()), Err(Refused::Malformed));
    }
}
