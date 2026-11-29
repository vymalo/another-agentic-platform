//! `aap-auth-workload`: the Platform API's [`ClientAuthenticator`] for a workload certificate
//! (AD-065, ANR-1010; ANR-1482, AD-077).
//!
//! The orchestrator calls the Platform API over mutual TLS with a leaf from the OpenBao PKI, under
//! a role of its own (`platform-caller`). The leaf's **identity** is read through the
//! [`WorkloadIdentity`] port (AD-077 decision 5): three modes, three adapters behind it, no mode
//! in any signature.
//!
//! - **Mode 1 (DNS SAN, AD-077, ANR-1482).** A workload is named by **exactly one DNS SAN** of
//!   the shape `<serviceaccount>.<namespace>.svc`, lower-cased. The CN is **never** the identity
//!   (AD-077 decision 3).
//! - **Mode 2 (URI SAN, AD-065, AD-068).** The certificate's URI SAN, exactly. The original
//!   `ClientAuthenticator` reads it inline; an adapter behind `WorkloadIdentity` would be the
//!   future ANR-1482 follow-up, so the inline code is left alone.
//! - **Mode 3 (SPIRE SVID).** A future adapter. Not built.
//!
//! What the `ClientAuthenticator` checks, in this order, each with its own word
//! ([`InvalidCertificate`]):
//!
//! 1. the certificate parses (`Malformed`);
//! 2. it chains to **the configured CA bundle** (`BadChain`);
//! 3. its extended key usage names **client authentication** (`WrongUse`);
//! 4. it is inside its validity window (`Expired`);
//! 5. it carries an identity the [`WorkloadIdentity`] adapter accepts: `NoIdentity` (no usable
//!    SAN, or one that is not the shape the adapter expects), `UnknownIdentity` (one SAN the
//!    table does not name) or `Ambiguous` (multiple SANs);
//! 6. when the deployment names a revocation list, the list does not name it (leaf **or intermediate**), and the list is one
//!    this trust can use and is not past its bound (`Revoked`, or `Unavailable` when there is no usable list; ANR-1373).
//!
//! **Only `platform:agents.own` and `platform:agents.read.owner` are grantable this way** (AD-072:
//! the orchestrator holds both, the staff service the read-only one), and a permission outside
//! that set is refused when the configuration is loaded, not when a request arrives. A
//! certificate for another use is never accepted for this one: the extended key usage is checked,
//! so the prompt-signing leaf of the same PKI cannot call the Platform API.
//!
//! No type of this crate holds a key, a token or a certificate's bytes in a printable form: a
//! [`Certificate`]'s `Debug` says how long it is, and every error is a closed word.

#![warn(missing_docs)]

pub mod crl;
#[cfg(feature = "testkit")]
pub mod testkit;

mod dns_san;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::SystemTime;

use aap_ports::{
    Certificate, ClientAuthError, ClientAuthenticator, IdentityError, InvalidCertificate,
    MAX_INTERMEDIATES, Principal, WorkloadIdentity,
};
use crl::{CrlStore, CrlUnusable};
use rustls_pki_types::{CertificateDer, TrustAnchor, UnixTime};
use serde::Deserialize;
use x509_parser::prelude::{FromDer, GeneralName, X509Certificate};

pub use dns_san::DnsSanIdentity;

/// The permissions a workload certificate may carry (AD-065; AD-072 adds the read-only owner permission).
///
/// A workload is a service, not a person: it may act on the agents of one owner, and the staff service may only read them. Nothing
/// else is grantable this way, whatever the configuration says.
pub const GRANTABLE: &[&str] = &["platform:agents.own", "platform:agents.read.owner"];

/// Which identity mode the workload listener accepts (AD-077, ANR-1482).
///
/// `uriSan` is the **default**: the certificate's exact URI SAN, a SPIFFE id, is the workload's
/// name. `dnsSan` is mode 1 (AD-077 decision 3): the certificate's DNS SAN, of the shape
/// `<serviceaccount>.<namespace>.svc`, is the workload's name. `spiffe` is reserved for mode 3
/// (SPIRE SVID); not built.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum IdentityMode {
    /// Mode 2 (AD-065, AD-068): the certificate's URI SAN. **The default**, for backward
    /// compatibility with mode-2 configurations.
    #[default]
    UriSan,
    /// Mode 1 (AD-077, ANR-1482): the certificate's DNS SAN, exactly one, `<sa>.<ns>.svc`,
    /// lower-cased.
    DnsSan,
    /// Mode 3 (AD-077): an attested SPIFFE SVID. Reserved; not built.
    Spiffe,
}

/// The `workloadClients` block of the Platform API's configuration file.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkloadClients {
    /// The identity mode (AD-077): how the certificate names the workload. Default: `uriSan`.
    #[serde(default)]
    pub mode: IdentityMode,
    /// The identities the workload listener accepts, each with what it may do. The shape of an
    /// entry depends on the mode: `spiffeId` in `uriSan`, `dnsSan` in `dnsSan`.
    #[serde(default)]
    pub clients: Vec<WorkloadClient>,
    /// The longest lifetime a presented leaf may have before the listener warns, in seconds (`workloadListener.maxLeafLifetimeSecs`).
    /// Absent: no warning. It is never a refusal: the lifetime is the issuer's, and refusing would break a working deployment whose
    /// PKI is not this one's (ANR-1374).
    #[serde(default)]
    pub max_leaf_lifetime_secs: Option<i64>,
}

/// One workload the listener accepts. The identity field is mode-dependent: `spiffeId` in
/// `uriSan` (mode 2), `dnsSan` in `dnsSan` (mode 1). A wrong-mode field is refused at load.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkloadClient {
    /// The certificate's URI SAN, exactly: `spiffe://another/ns/<ns>/sa/<sa>`. Required in
    /// `uriSan` mode; **absent** in `dnsSan` mode (AD-077: the CN is free text, the DNS SAN is a
    /// name Kubernetes already owns).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spiffe_id: Option<String>,
    /// The certificate's DNS SAN, exactly: `<sa>.<ns>.svc`, lower-cased. Required in `dnsSan`
    /// mode; absent in `uriSan` mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dns_san: Option<String>,
    /// What it may do. Only [`GRANTABLE`] is accepted.
    #[serde(default)]
    pub permissions: Vec<String>,
}

/// Why a `workloadClients` block is not usable. Each names its entry, never a value of the certificate.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// An entry in `uriSan` mode names no SPIFFE id.
    #[error(
        "workloadClients.clients[{index}] is missing spiffeId in mode uriSan: a certificate is known by its URI SAN"
    )]
    EmptySpiffeId {
        /// The entry's position.
        index: usize,
    },
    /// An entry in `dnsSan` mode names no DNS SAN.
    #[error(
        "workloadClients.clients[{index}] is missing dnsSan in mode dnsSan: a certificate is known by its DNS SAN (<sa>.<ns>.svc)"
    )]
    EmptyDnsSan {
        /// The entry's position.
        index: usize,
    },
    /// An entry in `uriSan` mode also names a DNS SAN: the field is mode-conditional and the
    /// mode is `uriSan`, so the DNS SAN is a mistake and not a hint.
    #[error(
        "workloadClients.clients[{index}] names dnsSan in mode uriSan: a URI SAN is the identity (AD-077, mode 2)"
    )]
    SpiffeIdRequired {
        /// The entry's position.
        index: usize,
    },
    /// An entry in `dnsSan` mode also names a SPIFFE id: the field is mode-conditional and the
    /// mode is `dnsSan`.
    #[error(
        "workloadClients.clients[{index}] names spiffeId in mode dnsSan: a DNS SAN is the identity (AD-077, mode 1)"
    )]
    DnsSanRequired {
        /// The entry's position.
        index: usize,
    },
    /// An entry names something that is not a SPIFFE id.
    #[error(
        "workloadClients.clients[{index}].spiffeId {spiffe_id:?} is not a SPIFFE id: it starts with spiffe://"
    )]
    NotAnIdentity {
        /// The entry's position.
        index: usize,
        /// The value, which is a name and not a secret.
        spiffe_id: String,
    },
    /// An entry's DNS SAN is not `<sa>.<ns>.svc`, lower-cased: a DNS label, a DNS label, `svc`.
    #[error(
        "workloadClients.clients[{index}].dnsSan {dns_san:?} is not the shape <sa>.<ns>.svc (AD-077, mode 1)"
    )]
    NotADnsIdentity {
        /// The entry's position.
        index: usize,
        /// The value, which is a name and not a secret.
        dns_san: String,
    },
    /// The same identity is named twice: one identity has one set of permissions.
    #[error("workloadClients.clients[{index}].{field} {identity:?} is named twice")]
    Duplicate {
        /// The entry's position.
        index: usize,
        /// Which field was duplicated (`spiffeId` or `dnsSan`).
        field: &'static str,
        /// The identity.
        identity: String,
    },
    /// A permission a workload may not carry.
    #[error(
        "workloadClients.clients[{index}].permissions names {permission:?}, which a workload certificate may not carry: only platform:agents.own and platform:agents.read.owner are grantable this way"
    )]
    NotGrantable {
        /// The entry's position.
        index: usize,
        /// The permission.
        permission: String,
    },
    /// The CA bundle cannot be read, or holds nothing that is a CA.
    #[error("the CA bundle: {0}")]
    Bundle(String),
}

impl WorkloadClients {
    /// The exact identities and their permissions, or the first reason the block is refused.
    ///
    /// # Errors
    ///
    /// [`ConfigError::EmptySpiffeId`], [`ConfigError::EmptyDnsSan`], [`ConfigError::Duplicate`],
    /// [`ConfigError::NotGrantable`], [`ConfigError::NotAnIdentity`], [`ConfigError::NotADnsIdentity`].
    pub fn table(&self) -> Result<BTreeMap<String, BTreeSet<String>>, ConfigError> {
        let mut table: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (index, client) in self.clients.iter().enumerate() {
            let identity = match self.mode {
                IdentityMode::UriSan => match client.spiffe_id.as_deref().map(str::trim) {
                    Some(s) if !s.is_empty() => {
                        if client.dns_san.is_some() {
                            return Err(ConfigError::SpiffeIdRequired { index });
                        }
                        if !s.starts_with("spiffe://") {
                            return Err(ConfigError::NotAnIdentity {
                                index,
                                spiffe_id: s.to_owned(),
                            });
                        }
                        s.to_owned()
                    }
                    _ => return Err(ConfigError::EmptySpiffeId { index }),
                },
                IdentityMode::DnsSan => match client.dns_san.as_deref().map(str::trim) {
                    Some(s) if !s.is_empty() => {
                        if client.spiffe_id.is_some() {
                            return Err(ConfigError::DnsSanRequired { index });
                        }
                        // The configuration is loaded before the adapter is built: the same shape
                        // check runs there. A workload's identity is the lower-cased form.
                        let lowered = s.to_ascii_lowercase();
                        let parts: Vec<&str> = lowered.split('.').collect();
                        if parts.len() != 3
                            || parts[2] != "svc"
                            || parts.iter().any(|p| !is_dns_label(p))
                        {
                            return Err(ConfigError::NotADnsIdentity {
                                index,
                                dns_san: s.to_owned(),
                            });
                        }
                        lowered
                    }
                    _ => return Err(ConfigError::EmptyDnsSan { index }),
                },
                IdentityMode::Spiffe => {
                    return Err(ConfigError::Bundle(
                        "identity mode `spiffe` is reserved (AD-077 mode 3, SPIRE SVID); not built"
                            .to_owned(),
                    ));
                }
            };
            let mut permissions = BTreeSet::new();
            for permission in &client.permissions {
                let permission = permission.trim();
                if !GRANTABLE.contains(&permission) {
                    return Err(ConfigError::NotGrantable {
                        index,
                        permission: permission.to_owned(),
                    });
                }
                permissions.insert(permission.to_owned());
            }
            let field = match self.mode {
                IdentityMode::UriSan => "spiffeId",
                IdentityMode::DnsSan => "dnsSan",
                IdentityMode::Spiffe => unreachable!(),
            };
            if table.insert(identity.to_owned(), permissions).is_some() {
                return Err(ConfigError::Duplicate {
                    index,
                    field,
                    identity: identity.to_owned(),
                });
            }
        }
        Ok(table)
    }
}

/// A DNS label is one of `[a-z0-9]([-a-z0-9]{0,61}[a-z0-9])?`: lower-case letters, digits and
/// `-`, starting and ending with a letter or a digit, at most 63 characters. The check is what
/// RFC 1123 says a Kubernetes name is.
fn is_dns_label(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 63
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && s.bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && s.bytes()
            .last()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// The identity adapter the configuration's mode chose (AD-077, ANR-1482). An enum, not a
/// `dyn WorkloadIdentity`: the trait's `identify` returns `impl Future`, which is not dyn-compatible,
/// and the mode is a closed set anyway.
enum Identity {
    UriSan(UriSanIdentity),
    DnsSan(DnsSanIdentity),
}

impl WorkloadIdentity for Identity {
    async fn identify(&self, certificate: &Certificate) -> Result<Principal, IdentityError> {
        match self {
            Self::UriSan(adapter) => adapter.identify(certificate).await,
            Self::DnsSan(adapter) => adapter.identify(certificate).await,
        }
    }
}

/// The [`ClientAuthenticator`] of the workload listener: one CA bundle, and the [`WorkloadIdentity`]
/// adapter the configuration's mode names (AD-077, ANR-1482).
pub struct WorkloadAuth {
    anchors: Vec<TrustAnchor<'static>>,
    identity: Identity,
    /// The identities the configuration names, kept here for [`identities`](Self::identities) so
    /// the mode-1 (DNS SAN) and mode-2 (URI SAN) tables are both enumerable without a downcast.
    identity_table: BTreeMap<String, BTreeSet<String>>,
    max_leaf_lifetime_secs: Option<i64>,
    revocation: Option<Arc<CrlStore>>,
}

impl std::fmt::Debug for WorkloadAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never the bundle's bytes or the identities' permissions: the shape only.
        f.debug_struct("WorkloadAuth")
            .field("anchors", &self.anchors.len())
            .field("identities", &self.identity_table.len())
            .field("max_leaf_lifetime_secs", &self.max_leaf_lifetime_secs)
            .field("revocation", &self.revocation.is_some())
            .finish()
    }
}

impl WorkloadAuth {
    /// The authenticator of `clients`, trusting the CA bundle in `bundle` (PEM, one or more certificates).
    ///
    /// # Errors
    ///
    /// [`ConfigError::Bundle`] when the bundle is not PEM, holds no certificate or holds one that is not a
    /// CA; and every [`ConfigError`] of [`WorkloadClients::table`].
    pub fn new(bundle: &str, clients: &WorkloadClients) -> Result<Self, ConfigError> {
        Self::with_roots(roots_from_pem(bundle)?, clients)
    }

    /// [`new`](Self::new), with the bundle already in DER.
    ///
    /// # Errors
    ///
    /// [`ConfigError::Bundle`] when there is no certificate or one is not a CA; and every
    /// [`ConfigError`] of [`WorkloadClients::table`].
    pub fn with_roots(
        roots: Vec<CertificateDer<'static>>,
        clients: &WorkloadClients,
    ) -> Result<Self, ConfigError> {
        if roots.is_empty() {
            return Err(ConfigError::Bundle(
                "no certificate in the CA bundle".to_owned(),
            ));
        }
        // A bundle that cannot be an anchor is refused at load, not at the first request. `webpki` parses a
        // trust anchor without asking whether it may sign, so the CA bit is read here. The anchors are kept,
        // so a request parses the bundle no more.
        let mut anchors = Vec::with_capacity(roots.len());
        for der in &roots {
            let (_, parsed) = X509Certificate::from_der(der.as_ref()).map_err(|_| {
                ConfigError::Bundle("a certificate of the bundle cannot be read".to_owned())
            })?;
            if !parsed.is_ca() {
                return Err(ConfigError::Bundle(
                    "a certificate of the bundle is not a CA: its basicConstraints does not say so"
                        .to_owned(),
                ));
            }
            let anchor = webpki::anchor_from_trusted_cert(der).map_err(|e| {
                ConfigError::Bundle(format!("a certificate of the bundle is not a CA: {e}"))
            })?;
            anchors.push(anchor.to_owned());
        }
        let table = clients.table()?;
        // The identity port is mode-specific. Mode 1 reads DNS SANs; mode 2 reads URI SANs
        // (URI SAN mode keeps the legacy inline logic: a future ANR-1482 follow-up would
        // wrap it behind the port, too).
        let identity = match clients.mode {
            IdentityMode::UriSan => Identity::UriSan(UriSanIdentity::new(table.clone())),
            IdentityMode::DnsSan => Identity::DnsSan(DnsSanIdentity::new(table.clone())),
            IdentityMode::Spiffe => {
                return Err(ConfigError::Bundle(
                    "identity mode `spiffe` is reserved (AD-077 mode 3, SPIRE SVID); not built"
                        .to_owned(),
                ));
            }
        };
        Ok(Self {
            anchors,
            identity,
            identity_table: table,
            max_leaf_lifetime_secs: clients.max_leaf_lifetime_secs,
            revocation: None,
        })
    }

    /// The identities this authenticator accepts, in byte order.
    ///
    /// - In `uriSan` mode: the SPIFFE ids the configuration names.
    /// - In `dnsSan` mode: the DNS SANs the configuration names.
    /// - In `spiffe` mode: empty (mode 3 is reserved; not built).
    pub fn identities(&self) -> Vec<&str> {
        // Both modes keep the table beside the adapter, so the identities are enumerable without
        // a downcast from the enum.
        self.identity_table.keys().map(|k| k.as_str()).collect()
    }

    /// The trust anchors, in the order of the bundle: what a [`CrlStore`] is told to trust.
    pub fn anchors(&self) -> &[TrustAnchor<'static>] {
        &self.anchors
    }

    /// Check every certificate against `store` as well (ANR-1373). The store is shared with the fetch loop and survives a
    /// CA bundle reload; a list it cannot serve refuses every certificate as `Unavailable`, never as `Invalid`.
    #[must_use]
    pub fn with_revocation(mut self, store: Arc<CrlStore>) -> Self {
        self.revocation = Some(store);
        self
    }

    /// The revocation store, when this authenticator checks one.
    pub fn revocation(&self) -> Option<&Arc<CrlStore>> {
        self.revocation.as_ref()
    }
}

impl ClientAuthenticator for WorkloadAuth {
    async fn authenticate(
        &self,
        certificate: Option<&Certificate>,
    ) -> Result<Principal, ClientAuthError> {
        let Some(certificate) = certificate else {
            return Err(ClientAuthError::Missing);
        };
        let der = certificate.as_der();
        // 1. It parses.
        let (_, parsed) =
            X509Certificate::from_der(der).map_err(|_| invalid(InvalidCertificate::Malformed))?;
        let leaf = CertificateDer::from(der);
        let end_entity = webpki::EndEntityCert::try_from(&leaf)
            .map_err(|_| invalid(InvalidCertificate::Malformed))?;
        // The intermediates the peer sent are untrusted help to build the chain; trust is the configured bundle's alone. A peer that
        // sends more than a PKI has levels is not asking to be checked.
        if certificate.intermediates().len() > MAX_INTERMEDIATES {
            return Err(invalid(InvalidCertificate::Malformed));
        }
        let intermediates: Vec<CertificateDer<'_>> = certificate
            .intermediates()
            .iter()
            .map(|der| CertificateDer::from(der.as_slice()))
            .collect();

        // 2-4. It chains to the configured bundle, is for client authentication, and is in its window.
        //
        // `KeyUsage::client_auth()` is *required if present*: `webpki` accepts a leaf that carries no
        // extended key usage at all. The extension is therefore required here, by hand, after the chain
        // — otherwise a role of the same CA that issues leaves without an EKU would be callable.
        //
        // The revocation list (ANR-1373), when the deployment names one: a list that was never read or is past its bound is
        // `Unavailable` (`503`), never a bad certificate. The DER is parsed on each request (it is small) because the
        // options borrow it; adoption has already proved that `webpki` can read it.
        let held = match &self.revocation {
            Some(store) => Some(
                store
                    .current(SystemTime::now())
                    .map_err(|why| ClientAuthError::Unavailable(Box::new(why)))?,
            ),
            None => None,
        };
        let crl_parsed = match held.as_deref() {
            Some(der) => Some(
                webpki::BorrowedCertRevocationList::from_der(der)
                    .map_err(|_| ClientAuthError::Unavailable(Box::new(CrlUnusable::Unreadable)))?,
            ),
            None => None,
        };
        let crls: Vec<webpki::CertRevocationList<'_>> =
            crl_parsed.into_iter().map(Into::into).collect();
        let refs: Vec<&webpki::CertRevocationList<'_>> = crls.iter().collect();
        let revocation = if refs.is_empty() {
            None
        } else {
            Some(
                webpki::RevocationOptionsBuilder::new(&refs)
                    .map_err(|_| ClientAuthError::Unavailable(Box::new(CrlUnusable::Unreadable)))?
                    .with_depth(webpki::RevocationCheckDepth::Chain)
                    .with_status_policy(webpki::UnknownStatusPolicy::Deny)
                    .with_expiration_policy(webpki::ExpirationPolicy::Enforce)
                    .build(),
            )
        };
        end_entity
            .verify_for_usage(
                webpki::ALL_VERIFICATION_ALGS,
                &self.anchors,
                &intermediates,
                UnixTime::now(),
                webpki::KeyUsage::client_auth(),
                revocation,
                None,
            )
            .map_err(|e| invalid(reason(e)))?;
        let usage = parsed
            .extended_key_usage()
            .map_err(|_| invalid(InvalidCertificate::Malformed))?;
        if !usage.is_some_and(|extension| extension.value.client_auth) {
            return Err(invalid(InvalidCertificate::WrongUse));
        }

        // 5. The identity port picks the workload out of the certificate (AD-077, ANR-1482).
        let principal = self
            .identity
            .identify(certificate)
            .await
            .map_err(map_identity_error)?;
        // A workload certificate should be short-lived: its lifetime is the revocation story (ANR-1374, AD-068's amendment). A longer
        // one is warned about **once**, with its length and never the identity, and is still accepted: the lifetime is the issuer's, and
        // refusing would break a working deployment whose PKI is not this one's. It is checked here, after every refusal, so a leaf the
        // listener turns away cannot spend the one warning on a certificate nobody is using.
        if let Some(max) = self.max_leaf_lifetime_secs {
            let lifetime = leaf_lifetime_secs(&parsed);
            if too_long(lifetime, max) {
                warn_once(lifetime, max);
            }
        }
        Ok(principal)
    }
}

/// The [`WorkloadIdentity`] adapter for mode 2 (uriSan): the certificate's **exact** URI SAN,
/// mapped to a fixed set of permissions.
///
/// The legacy inline URI-SAN logic of AD-065/AD-068, kept here so the rest of the crate stays
/// unchanged and a future ANR-1482 follow-up can move the adapter behind the port, too.
struct UriSanIdentity {
    table: BTreeMap<String, Box<[String]>>,
}

impl std::fmt::Debug for UriSanIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UriSanIdentity")
            .field("entries", &self.table.len())
            .finish()
    }
}

impl UriSanIdentity {
    fn new(table: BTreeMap<String, BTreeSet<String>>) -> Self {
        Self {
            table: table
                .into_iter()
                .map(|(k, v)| (k, v.into_iter().collect()))
                .collect(),
        }
    }
}

impl WorkloadIdentity for UriSanIdentity {
    async fn identify(&self, certificate: &Certificate) -> Result<Principal, IdentityError> {
        let (_, parsed) = X509Certificate::from_der(certificate.as_der())
            .map_err(|_| IdentityError::Malformed)?;
        let uris: Vec<&str> = parsed
            .subject_alternative_name()
            .ok()
            .flatten()
            .map(|extension| {
                extension
                    .value
                    .general_names
                    .iter()
                    .filter_map(|name| match name {
                        GeneralName::URI(uri) => Some(*uri),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let identity = match uris.as_slice() {
            [] => return Err(IdentityError::NoIdentity),
            // More than one URI SAN is ambiguous, and the set has no separate word for that.
            [_first, _second, ..] => return Err(IdentityError::Ambiguous),
            [only] => *only,
        };
        let permissions = self
            .table
            .get(identity)
            .ok_or(IdentityError::UnknownIdentity)?;
        Ok(Principal::new(identity, permissions.iter().cloned()))
    }
}

/// Map an [`IdentityError`] to the closed [`InvalidCertificate`] set the
/// [`ClientAuthenticator`] answers. Mode 2's `Ambiguous` (two URI SANs) and mode 1's
/// `Ambiguous` (two DNS SANs, or DNS + URI) both fall under `UnknownIdentity`: the set has no
/// separate word for "ambiguous" — the identity is unknown because there is more than one.
fn map_identity_error(err: IdentityError) -> ClientAuthError {
    match err {
        IdentityError::Malformed => invalid(InvalidCertificate::Malformed),
        IdentityError::NoIdentity => invalid(InvalidCertificate::NoIdentity),
        // The listener answers one `401` with one closed word either way: an ambiguous
        // certificate and an unknown one are both "not a workload this API knows", and
        // `InvalidCertificate` has no `Ambiguous`. The distinction stays in the port, where an
        // adapter's own suite can see it.
        IdentityError::Ambiguous | IdentityError::UnknownIdentity => {
            invalid(InvalidCertificate::UnknownIdentity)
        }
        IdentityError::Unavailable => {
            // The identity table is local state, not a network call: `Unavailable` is reserved for
            // adapters that fetch their trust. Surface as `Malformed` so the listener answers 401,
            // not 503, which would be misleading here.
            invalid(InvalidCertificate::Malformed)
        }
    }
}

/// A leaf's lifetime in seconds, `notAfter - notBefore`, as the certificate states it.
fn leaf_lifetime_secs(cert: &X509Certificate<'_>) -> i64 {
    cert.validity().not_after.timestamp() - cert.validity().not_before.timestamp()
}

/// Whether a lifetime exceeds the configured maximum. A maximum of 0 or less is not a maximum (the file refuses it, and this keeps a
/// misconfiguration from warning about every certificate).
fn too_long(lifetime: i64, max: i64) -> bool {
    max > 0 && lifetime > max
}

/// One warning per process, whoever presents a long-lived leaf first: the point is to tell the operator their issuer's lifetime is
/// longer than the deployment meant, and a warning per handshake would be a flood.
fn warn_once(lifetime: i64, max: i64) {
    // `set` succeeds once per process, for whichever caller gets there first.
    static WARNED: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();
    if WARNED.set(()).is_ok() {
        tracing::warn!(
            leaf_lifetime_secs = lifetime,
            max_leaf_lifetime_secs = max,
            "a workload certificate lives longer than workloadListener.maxLeafLifetimeSecs: a revoked one is trusted until it expires when no CRL is configured (ANR-1374)"
        );
    }
}

/// The closed word for a chain-verification failure.
#[allow(deprecated)] // the two deprecated CRL signature-algorithm variants are still what 0.103 returns
fn reason(error: webpki::Error) -> InvalidCertificate {
    use webpki::Error;
    match error {
        Error::CertExpired { .. } | Error::CertNotValidYet { .. } => InvalidCertificate::Expired,
        Error::RequiredEkuNotFoundContext(_) | Error::EmptyEkuExtension => {
            InvalidCertificate::WrongUse
        }
        Error::BadDer | Error::BadDerTime | Error::InvalidCertValidity => {
            InvalidCertificate::Malformed
        }
        // A list names the certificate, the list cannot say it is not revoked, or the list itself cannot be used. The closed
        // set has no word for "not known to be good", and the remedy is the same: refuse it.
        Error::CertRevoked
        | Error::UnknownRevocationStatus
        | Error::CrlExpired { .. }
        | Error::InvalidCrlSignatureForPublicKey
        | Error::IssuerNotCrlSigner
        | Error::InvalidCrlNumber
        | Error::UnsupportedCrlIssuingDistributionPoint
        | Error::UnsupportedCrlVersion
        | Error::UnsupportedDeltaCrl
        | Error::UnsupportedIndirectCrl
        | Error::UnsupportedRevocationReason
        | Error::UnsupportedRevocationReasonsPartitioning
        | Error::UnsupportedCrlSignatureAlgorithm
        | Error::UnsupportedCrlSignatureAlgorithmForPublicKey
        | Error::UnsupportedCrlSignatureAlgorithmContext(_)
        | Error::UnsupportedCrlSignatureAlgorithmForPublicKeyContext(_) => {
            InvalidCertificate::Revoked
        }
        _ => InvalidCertificate::BadChain,
    }
}

fn invalid(reason: InvalidCertificate) -> ClientAuthError {
    ClientAuthError::Invalid(reason)
}

/// The certificates of a PEM bundle, in DER: what [`WorkloadAuth::with_roots`] takes, and what the TLS listener builds its
/// client-certificate verifier from, so that the two read **one** bundle in **one** way (ANR-1011).
///
/// # Errors
///
/// [`ConfigError::Bundle`] when a block cannot be read. A bundle with no block is `Ok` and empty: the callers refuse it.
pub fn parse_bundle(bundle: &str) -> Result<Vec<CertificateDer<'static>>, ConfigError> {
    roots_from_pem(bundle)
}

/// The certificates of a PEM bundle. Text between blocks (a comment, a header) is skipped to the next
/// block; a block that cannot be read, or text with no block after it, refuses the bundle.
fn roots_from_pem(bundle: &str) -> Result<Vec<CertificateDer<'static>>, ConfigError> {
    const BEGIN: &[u8] = b"-----BEGIN";
    let mut rest = bundle.as_bytes();
    let mut roots = Vec::new();
    loop {
        // Blank lines and text between blocks are not a certificate.
        rest = match rest.iter().position(|b| !b.is_ascii_whitespace()) {
            Some(at) => &rest[at..],
            None => break,
        };
        match x509_parser::pem::parse_x509_pem(rest) {
            Ok((next, pem)) => {
                roots.push(CertificateDer::from(pem.contents));
                rest = next;
            }
            Err(_) if !rest.starts_with(BEGIN) => match find(BEGIN, rest) {
                Some(at) => rest = &rest[at..],
                // Text after the last block is a comment or a header; no block and no roots is refused
                // by the caller as an empty bundle.
                None => break,
            },
            Err(_) => return Err(not_pem()),
        }
    }
    Ok(roots)
}

fn not_pem() -> ConfigError {
    ConfigError::Bundle("the bundle is not PEM certificates".to_owned())
}

/// The first position of `needle` in `haystack`.
fn find(needle: &[u8], haystack: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn a_lifetime_past_the_maximum_is_warned_about_and_never_refused() {
        // ANR-1374: the decision is the whole of the warning, and a leaf is never refused for its length.
        assert!(too_long(25 * 3600, 24 * 3600), "an hour past the maximum");
        assert!(!too_long(24 * 3600, 24 * 3600), "exactly the maximum");
        assert!(!too_long(10, 0), "a maximum of 0 is not one");
        assert!(!too_long(10, -1), "nor a negative one");
    }

    #[test]
    fn a_leaves_lifetime_is_the_difference_of_its_two_dates() {
        // The fixture is valid for years (it must not expire under a test): the lifetime is read from the certificate, not from the
        // clock, so a leaf with `notAfter == notBefore` would be 0 and never "long".
        let pem = include_str!("../tests/fixtures/accepted.pem");
        let roots = roots_from_pem(pem).expect("a certificate");
        let der = roots.first().expect("one certificate");
        let (_, parsed) = X509Certificate::from_der(der.as_ref()).expect("a certificate");
        let lifetime = leaf_lifetime_secs(&parsed);
        assert!(
            lifetime > 86_400,
            "the fixture lives longer than a day: {lifetime}"
        );
        assert_eq!(
            lifetime,
            parsed.validity().not_after.timestamp() - parsed.validity().not_before.timestamp()
        );
        // The same leaf against a maximum below its lifetime: warned about, not refused.
        assert!(too_long(lifetime, 86_400));
    }
}
