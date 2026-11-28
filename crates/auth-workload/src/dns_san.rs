//! `DnsSanIdentity`: the [`WorkloadIdentity`] adapter for mode 1 (AD-077, ANR-1482).
//!
//! A workload is named by **exactly one DNS SAN** of the shape `<serviceaccount>.<namespace>.svc`,
//! lower-cased. The CN is **never** the identity (AD-077 decision 3). A URI SAN, alongside or in
//! place of the DNS SAN, is refused as ambiguous (AD-077: mode 2's URI SAN is not allowed to
//! silently win).

use std::collections::BTreeMap;

use aap_ports::{Certificate, IdentityError, Principal, WorkloadIdentity};
use x509_parser::prelude::{FromDer, GeneralName, X509Certificate};

use crate::is_dns_label;

/// The adapter that reads a workload's DNS SAN, mode 1 of AD-077.
pub struct DnsSanIdentity {
    /// The DNS SAN a certificate may carry, and the permissions it maps to. The key is the
    /// lower-cased `<sa>.<ns>.svc`.
    table: BTreeMap<String, Box<[String]>>,
}

impl std::fmt::Debug for DnsSanIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never the table's identities: the shape only.
        f.debug_struct("DnsSanIdentity")
            .field("entries", &self.table.len())
            .finish()
    }
}

impl DnsSanIdentity {
    /// Build the adapter from a `<sa>.<ns>.svc -> permissions` table (the table returned by
    /// [`crate::WorkloadClients::table`] in `dnsSan` mode).
    pub fn new(table: BTreeMap<String, std::collections::BTreeSet<String>>) -> Self {
        Self {
            table: table
                .into_iter()
                .map(|(k, v)| (k, v.into_iter().collect()))
                .collect(),
        }
    }

    /// The DNS SANs the adapter accepts, in byte order.
    pub fn identities(&self) -> impl Iterator<Item = &str> {
        self.table.keys().map(String::as_str)
    }
}

impl WorkloadIdentity for DnsSanIdentity {
    async fn identify(&self, certificate: &Certificate) -> Result<Principal, IdentityError> {
        let (_, parsed) = X509Certificate::from_der(certificate.as_der())
            .map_err(|_| IdentityError::Malformed)?;
        let ext = parsed
            .subject_alternative_name()
            .map_err(|_| IdentityError::Malformed)?;
        let names: &[GeneralName<'_>] = ext
            .map(|e| e.value.general_names.as_slice())
            .unwrap_or_default();
        // The DNS SANs, the URI SANs, and nothing else. A certificate with both DNS and URI SANs
        // is refused as ambiguous (AD-077): mode 1 does not silently win.
        let mut dns_san: Option<String> = None;
        let mut uri_san: Option<String> = None;
        for name in names {
            match name {
                GeneralName::DNSName(d) => {
                    if dns_san.is_some() || uri_san.is_some() {
                        return Err(IdentityError::Ambiguous);
                    }
                    dns_san = Some((*d).to_owned());
                }
                GeneralName::URI(u) => {
                    if uri_san.is_some() || dns_san.is_some() {
                        return Err(IdentityError::Ambiguous);
                    }
                    uri_san = Some((*u).to_owned());
                }
                _ => {}
            }
        }
        // The DNS SAN, lower-cased, and the only thing that may name a workload in mode 1.
        let Some(dns) = dns_san else {
            // No DNS SAN at all: refused as `NoIdentity` (the URI SAN, if any, is mode 2's
            // concern, not ours; the CN is never the identity, AD-077 decision 3).
            return Err(IdentityError::NoIdentity);
        };
        // A wildcard never names one workload.
        if dns.starts_with("*.") {
            return Err(IdentityError::NoIdentity);
        }
        let lowered = dns.to_ascii_lowercase();
        let parts: Vec<&str> = lowered.split('.').collect();
        if parts.len() != 3 || parts[2] != "svc" || parts.iter().any(|p| !is_dns_label(p)) {
            return Err(IdentityError::NoIdentity);
        }
        let Some(permissions) = self.table.get(&lowered) else {
            return Err(IdentityError::UnknownIdentity);
        };
        Ok(Principal::new(lowered, permissions.iter().cloned()))
    }
}
