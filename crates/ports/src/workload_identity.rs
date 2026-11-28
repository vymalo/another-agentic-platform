//! `WorkloadIdentity`: which workload a certificate names, and what it may do (AD-077).
//!
//! The Platform API has a workload listener (AD-068) that takes a client certificate over mutual
//! TLS, and the **identity** half of that certificate is what this trait is. The chain, the EKU and
//! the validity window are the [`ClientAuthenticator`](crate::ClientAuthenticator)'s (`auth-workload`),
//! and the identity it picks out is the part that depends on the deployment's choice of issuer:
//!
//! - **Mode 1 (DNS SAN, AD-077).** A workload's certificate carries exactly one DNS SAN, of the
//!   shape `<serviceaccount>.<namespace>.svc`. The `ClientAuthenticator` is unchanged by the
//!   choice; this port is what reads the SAN and turns it into a [`Principal`].
//! - **Mode 2 (URI SAN, AD-065, AD-068).** The URI SAN, which the existing `ClientAuthenticator`
//!   already reads inline. Mode 2 needs no change to `ClientAuthenticator` and **the trait does not
//!   exist for it**; an adapter behind `WorkloadIdentity` is what an ANR-1482 follow-up would
//!   write, so mode 2's inline code is left alone.
//!
//! AD-077 decision 5: identity is read through a port, with a conformance testkit (AD-020); the
//! DNS SAN, the URI SAN and an attested SVID are adapters behind it, and no SPIRE API appears in
//! any trait signature, so a deployment without SPIRE carries no SPIRE dependency.
//!
//! The trait is mode-agnostic: it takes a certificate and a table, and returns a `Principal`. The
//! mode is the adapter's choice.

use std::fmt;
use std::future::Future;

use crate::{BoxError, Certificate, Classify, ErrorClass, Principal};

/// Why a certificate was not turned into a workload identity. **A closed set of words**, so the
/// reason of an error cannot be made of the certificate, of its subject or of a SAN.
///
/// The variants cover the cases the conformance suite asserts (AD-077, ANR-1482):
/// - `Malformed`: not a certificate at all, or one whose parts cannot be read.
/// - `NoIdentity`: no SAN that names a workload (a DNS SAN is the wrong shape; a URI SAN that is
///   not a SPIFFE id; nothing).
/// - `Ambiguous`: more than one SAN could be the identity (multiple DNS SANs, or both a DNS and a
///   URI SAN).
/// - `UnknownIdentity`: exactly one SAN, but the configuration does not name it.
/// - `Unavailable`: the trust the table depends on cannot be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IdentityError {
    /// Not a certificate at all, or one whose parts cannot be read.
    Malformed,
    /// No usable SAN: none at all, or one that does not match the shape the adapter expects
    /// (a DNS SAN that is not `<sa>.<ns>.svc`, for one).
    NoIdentity,
    /// More than one SAN could be the identity, or a DNS and a URI SAN together: the identity is
    /// ambiguous and the set has no separate word for each shape.
    Ambiguous,
    /// A valid certificate whose SAN the configuration does not name.
    UnknownIdentity,
    /// The trust the table depends on cannot be read. It says nothing about the certificate: a
    /// workload whose good certificate is called bad would be redeployed for nothing.
    Unavailable,
}

impl IdentityError {
    /// Every reason, for a test that has to see each.
    pub const ALL: [Self; 5] = [
        Self::Malformed,
        Self::NoIdentity,
        Self::Ambiguous,
        Self::UnknownIdentity,
        Self::Unavailable,
    ];

    /// The word for a log and for the problem detail.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::NoIdentity => "no identity",
            Self::Ambiguous => "ambiguous",
            Self::UnknownIdentity => "unknown identity",
            Self::Unavailable => "unavailable",
        }
    }
}

impl fmt::Display for IdentityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

// `Classify` is a bound on `Error`, and the closed set is a complete error: its `Display` is the
// word, and it carries no source (the trust failure is `UnavailableTrust`, not this).
impl std::error::Error for IdentityError {}

impl Classify for IdentityError {
    fn class(&self) -> ErrorClass {
        match self {
            Self::Malformed | Self::NoIdentity | Self::Ambiguous | Self::UnknownIdentity => {
                ErrorClass::Invalid
            }
            Self::Unavailable => ErrorClass::Transient,
        }
    }
}

/// Which workload a certificate names, and what it may do (AD-077). The identity half of a client
/// certificate: the chain, the EKU and the validity window are the
/// [`ClientAuthenticator`](crate::ClientAuthenticator)'s, this trait is what reads the SAN.
///
/// [`identify`](Self::identify) returns a [`Principal`] or one of the closed words of
/// [`IdentityError`]. The trait must not leak a mode: the adapter knows whether it reads a DNS
/// SAN, a URI SAN or an attested SVID, and the caller does not.
pub trait WorkloadIdentity: Send + Sync {
    /// The workload `certificate` names, and what it may do.
    ///
    /// # Errors
    ///
    /// [`IdentityError::Malformed`] for a certificate that does not parse;
    /// [`IdentityError::NoIdentity`] for one with no usable SAN;
    /// [`IdentityError::Ambiguous`] for one with more than one SAN that could be the identity;
    /// [`IdentityError::UnknownIdentity`] for one whose SAN the table does not name;
    /// [`IdentityError::Unavailable`] when the trust the table depends on cannot be read.
    fn identify(
        &self,
        certificate: &Certificate,
    ) -> impl Future<Output = Result<Principal, IdentityError>> + Send;
}

/// A failure to read the trust an adapter needs. Carried by the [`IdentityError::Unavailable`]
/// variant so the cause can be inspected without putting it in the message.
#[derive(Debug, thiserror::Error)]
#[error("the workload identity trust is unavailable")]
pub struct UnavailableTrust(#[source] pub BoxError);

impl From<UnavailableTrust> for IdentityError {
    fn from(value: UnavailableTrust) -> Self {
        Self::Unavailable
    }
}
