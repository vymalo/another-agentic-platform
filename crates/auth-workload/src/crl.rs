//! The revocation list of the workload PKI (ANR-1373, AD-068's amendment).
//!
//! The deployment names a CRL URL (OpenBao's PKI CRL endpoint) and a refresh period; the API fetches the list, holds the last
//! one it could **adopt**, and checks every presented certificate against it. Three rules make it fail closed:
//!
//! 1. **A list that has never been read, or is older than the bound, refuses every certificate.** The age is measured from the
//!    fetch that adopted it, not from the last attempt: a fetch that fails keeps the old list, and the old list ages out.
//! 2. **A list is adopted only when it is one this trust can use**: it parses, its issuer is a CA of the configured bundle, its
//!    signature verifies with that CA's key, and its `nextUpdate` is still ahead. Anything else leaves the list in use alone.
//! 3. **A certificate the list names is refused, and so is one the list cannot be asked about** (`Chain` depth, status policy
//!    `Deny`, expiration `Enforce`): the word is [`InvalidCertificate::Revoked`](aap_ports::InvalidCertificate::Revoked), which
//!    covers "listed" and "not known to be good" alike.
//!
//! No type of this module holds a certificate, a serial or a subject: the store holds the CRL's DER (which is public), the time
//! it was adopted and the DER of the trusted issuers' subjects and keys. A message names which of the three rules failed and
//! nothing of the certificate.
//!
//! The age bound is a [`CrlAgePolicy`], not a constant, so that a test can make a list stale without waiting two hours; the
//! deployment's value is [`FixedAge`] (2 h by default, `workloadListener.crlMaxAgeSecs`).

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use rustls_pki_types::TrustAnchor;
use tokio::sync::watch;
use x509_parser::prelude::FromDer;

/// How old a revocation list may be and still be used (ANR-1373; the deployment's `workloadListener.crlMaxAgeSecs`).
///
/// A port, because the bound is a setting and because a test has to be able to make a list stale without waiting for it. The
/// clock is the caller's (`current(now)`), never read here.
pub trait CrlAgePolicy: fmt::Debug + Send + Sync {
    /// The oldest a list may be.
    fn max_age(&self) -> Duration;

    /// Whether a list adopted at `read_at` is usable at `now`. A `read_at` in the future is age zero (a clock that went back
    /// is not a reason to refuse every certificate).
    fn is_usable(&self, read_at: SystemTime, now: SystemTime) -> bool {
        age(read_at, now) <= self.max_age()
    }
}

/// The deployment's bound: a list is usable until it is `max` old.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixedAge(Duration);

impl FixedAge {
    /// Two hours: the bound the workload-certificate decision names.
    pub const DEFAULT: Duration = Duration::from_secs(2 * 60 * 60);

    /// A bound of `max`.
    pub const fn new(max: Duration) -> Self {
        Self(max)
    }
}

impl Default for FixedAge {
    fn default() -> Self {
        Self(Self::DEFAULT)
    }
}

impl CrlAgePolicy for FixedAge {
    fn max_age(&self) -> Duration {
        self.0
    }
}

/// Why a held list cannot be used, and so why every certificate is refused **now**.
///
/// It reaches `ClientAuthError::Unavailable` (a `503`), never `Invalid`: a workload whose good certificate was called bad
/// would be redeployed for nothing. It holds no certificate, serial or subject.
#[derive(Debug, thiserror::Error)]
pub enum CrlUnusable {
    /// No list has ever been adopted (the endpoint has not answered since the process started).
    #[error("the workload revocation list has never been read")]
    NeverRead,
    /// The last adopted list is older than the bound.
    #[error(
        "the workload revocation list is {} s old, past the {} s bound",
        .age.as_secs(),
        .max.as_secs()
    )]
    Aged {
        /// How old it is.
        age: Duration,
        /// The bound it passed.
        max: Duration,
    },
    /// The bytes held cannot be read as a CRL: a bug, never a deployment's (adoption parses them first), and still a refusal.
    #[error("the workload revocation list in use cannot be read")]
    Unreadable,
}

/// Why a fetched list was **not** adopted. The list in use stays, and its age decides.
#[derive(Debug, thiserror::Error)]
pub enum CrlRejected {
    /// It does not parse as a CRL `webpki` can read.
    #[error("the revocation list cannot be read as a CRL")]
    Malformed,
    /// Its issuer is not a CA of the configured bundle.
    #[error("the revocation list was not issued by a CA of the configured bundle")]
    Issuer,
    /// Its signature does not verify with its issuer's key.
    #[error("the revocation list's signature does not verify with its issuer's key")]
    Signature,
    /// Its `nextUpdate` is not in the future: the issuer has not refreshed it.
    #[error("the revocation list is already past its nextUpdate")]
    Expired,
}

/// The last adopted list, and when it was adopted.
struct Held {
    der: Arc<Vec<u8>>,
    read_at: SystemTime,
}

/// A trusted CA: the DER of its subject and of its `SubjectPublicKeyInfo`, what adoption compares and verifies against.
#[derive(Clone)]
struct TrustedIssuer {
    subject: Vec<u8>,
    spki: Vec<u8>,
}

/// The revocation list the listener checks certificates against (ANR-1373).
///
/// It is shared by every `WorkloadAuth` built from one CA bundle (a bundle reload rebuilds the authenticator and keeps this
/// store), and by the fetch loop of the API. `adopt` replaces the list only when the new one holds; `current` answers the list
/// to use or why there is none.
pub struct CrlStore {
    policy: Box<dyn CrlAgePolicy>,
    // `watch` channels used as cells: `retrust`, `adopt` and `current` are synchronous and called from the authenticator
    // and the fetch loop alike, and `send_replace` and `borrow` swap and read a value with no receiver and no wait.
    issuers: watch::Sender<Vec<TrustedIssuer>>,
    held: watch::Sender<Option<Held>>,
}

impl fmt::Debug for CrlStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never the DER: its length, the issuers' count and whether one is held.
        let issuers = self.issuers.borrow().len();
        let held = self.held.borrow().is_some();
        f.debug_struct("CrlStore")
            .field("max_age", &self.policy.max_age())
            .field("issuers", &issuers)
            .field("held", &held)
            .finish()
    }
}

impl CrlStore {
    /// An empty store with `policy` as its age bound. No issuer is trusted until [`retrust`](Self::retrust).
    pub fn new(policy: Box<dyn CrlAgePolicy>) -> Self {
        Self {
            policy,
            issuers: watch::Sender::new(Vec::new()),
            held: watch::Sender::new(None),
        }
    }

    /// The bound, for the API's messages and for a test.
    pub fn max_age(&self) -> Duration {
        self.policy.max_age()
    }

    /// Trust `anchors` as the issuers of a list: their subject and public key are what `adopt` compares and verifies against.
    ///
    /// Called when the authenticator is built, and again when its CA bundle is reloaded, so that a rotated CA also changes
    /// which lists are adoptable. The list already held is kept; it is used only while a certificate's chain names its issuer.
    pub fn retrust(&self, anchors: &[TrustAnchor<'_>]) {
        let issuers = anchors
            .iter()
            .map(|anchor| TrustedIssuer {
                subject: anchor.subject.as_ref().to_vec(),
                spki: anchor.subject_public_key_info.as_ref().to_vec(),
            })
            .collect();
        self.issuers.send_replace(issuers);
    }

    /// Adopt `der` as the list to use, read at `read_at`.
    ///
    /// # Errors
    ///
    /// [`CrlRejected`] when the list is not one this trust can use. The list in use is untouched, and a fetch that fails is
    /// therefore not an outage until the held list ages out.
    pub fn adopt(&self, der: &[u8], read_at: SystemTime) -> Result<(), CrlRejected> {
        // 1. The parser the check uses can read it. `webpki` is stricter than `x509-parser` (version 2, a nextUpdate, the
        //    extensions it understands), so this is the first word.
        webpki::BorrowedCertRevocationList::from_der(der).map_err(|_| CrlRejected::Malformed)?;
        // 2. Its issuer is a CA of the configured bundle, and its signature verifies with that CA's key.
        let (_, crl) = x509_parser::revocation_list::CertificateRevocationList::from_der(der)
            .map_err(|_| CrlRejected::Malformed)?;
        {
            let issuer = crl.issuer().as_raw();
            let issuers = self.issuers.borrow();
            let trusted = issuers
                .iter()
                .find(|trusted| {
                    trusted.subject.as_slice() == issuer || sequence_der(&trusted.subject) == issuer
                })
                .ok_or(CrlRejected::Issuer)?;
            let spki_der = sequence_der(&trusted.spki);
            let (_, spki) = x509_parser::x509::SubjectPublicKeyInfo::from_der(&spki_der)
                .map_err(|_| CrlRejected::Malformed)?;
            crl.verify_signature(&spki)
                .map_err(|_| CrlRejected::Signature)?;
        }
        // 3. Its nextUpdate is still ahead: an issuer that has stopped publishing is not a list this API adopts.
        let next = crl.next_update().ok_or(CrlRejected::Expired)?;
        let next = u64::try_from(next.timestamp()).map_err(|_| CrlRejected::Expired)?;
        if SystemTime::UNIX_EPOCH + Duration::from_secs(next) <= read_at {
            return Err(CrlRejected::Expired);
        }
        self.held.send_replace(Some(Held {
            der: Arc::new(der.to_vec()),
            read_at,
        }));
        Ok(())
    }

    /// The list to check a certificate against at `now`, or why there is none.
    ///
    /// # Errors
    ///
    /// [`CrlUnusable::NeverRead`] or [`CrlUnusable::Aged`] — both mean **refuse every certificate**, as `Unavailable` (`503`).
    pub fn current(&self, now: SystemTime) -> Result<Arc<Vec<u8>>, CrlUnusable> {
        let held = self.held.borrow();
        let Some(held) = held.as_ref() else {
            return Err(CrlUnusable::NeverRead);
        };
        if !self.policy.is_usable(held.read_at, now) {
            return Err(CrlUnusable::Aged {
                age: age(held.read_at, now),
                max: self.policy.max_age(),
            });
        }
        Ok(held.der.clone())
    }
}

/// The DER of a SEQUENCE from its content. `webpki`'s `TrustAnchor` keeps the **content** of the certificate's `subject` and
/// `subjectPublicKeyInfo` — `expect_tag` returns the value of the tag — while `x509-parser` parses the **whole TLV**. A CRL's issuer is
/// compared as the whole TLV, and its signature is verified against the whole `SubjectPublicKeyInfo`, so the anchor's content is
/// wrapped in the SEQUENCE header first.
fn sequence_der(content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(content.len() + 6);
    out.push(0x30);
    match content.len() {
        len if len < 128 => out.push(len as u8),
        len if len < 256 => {
            out.push(0x81);
            out.push(len as u8);
        }
        len if len < 65_536 => {
            out.push(0x82);
            out.push((len >> 8) as u8);
            out.push(len as u8);
        }
        len => {
            out.push(0x83);
            out.push((len >> 16) as u8);
            out.push((len >> 8) as u8);
            out.push(len as u8);
        }
    }
    out.extend_from_slice(content);
    out
}

/// How old `read_at` is at `now`; a clock that went back is age zero.
fn age(read_at: SystemTime, now: SystemTime) -> Duration {
    now.duration_since(read_at).unwrap_or(Duration::ZERO)
}
