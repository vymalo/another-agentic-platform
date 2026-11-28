//! The `WorkloadIdentity` conformance suite for `DnsSanIdentity` (AD-077, ANR-1482, mode 1).
//!
//! The testkit mints the CA and its leaves at run time: `rcgen` signs a leaf of the shape the
//! fixture needs, and the `WorkloadIdentity` adapter is configured with the DNS SAN the
//! configuration names.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;

use aap_auth_workload::DnsSanIdentity;
use aap_auth_workload::testkit::{LeafSpec, TestPki};
use aap_ports::testkit::workload_identity::{Accepted, WorkloadIdentityUnderTest};
use aap_ports::{Certificate, IdentityError, Principal, WorkloadIdentity};

/// The accepted DNS SAN: `orchestrator.agents.svc`, lower-cased.
const ACCEPTED_DNS_SAN: &str = "orchestrator.agents.svc";
/// The upper-case variant, ANR-1482: the same workload, normalised.
const UPPERCASE_DNS_SAN: &str = "ORCHESTRATOR.AGENTS.SVC";
/// The unknown DNS SAN: a SAN the configuration does not name.
const UNKNOWN_DNS_SAN: &str = "unknown.agents.svc";

/// The fixture is a `DnsSanIdentity` adapter built from a `BTreeMap`, plus the `TestPki` the
/// testkit uses.
///
/// The suite runs on the **adapter**, not through `WorkloadAuth`: the suite asserts the words of
/// `IdentityError`, and `WorkloadAuth` answers `ClientAuthError`, whose closed set has no
/// `Ambiguous` (it folds an ambiguous certificate into `UnknownIdentity`, since the listener
/// answers one `401` either way). Going through it would make two cases pass for the wrong reason.
/// The chain, the EKU and the validity window are the `client_authenticator_conformance!` suite's.
struct Fixture {
    root: TestPki,
    identity: DnsSanIdentity,
}

impl WorkloadIdentity for Fixture {
    async fn identify(&self, certificate: &Certificate) -> Result<Principal, IdentityError> {
        self.identity.identify(certificate).await
    }
}

impl WorkloadIdentityUnderTest for Fixture {
    async fn accepted(&self) -> Accepted {
        let leaf = self.root.leaf(&LeafSpec::dns_san_client(ACCEPTED_DNS_SAN));
        Accepted {
            certificate: Certificate::new(leaf.cert_der),
            dns_san: ACCEPTED_DNS_SAN.to_owned(),
            permissions: vec!["platform:agents.own".to_owned()],
        }
    }

    async fn no_dns_san(&self) -> Certificate {
        // A leaf with only a URI SAN: refused as `NoIdentity` by mode 1.
        let leaf = self.root.leaf(&LeafSpec::client(
            "spiffe://another/ns/agents/sa/orchestrator",
        ));
        Certificate::new(leaf.cert_der)
    }

    async fn wrong_shape(&self) -> Certificate {
        // Two labels: `foo.bar`, mode 1 is `<sa>.<ns>.svc`.
        let leaf = self.root.leaf(&LeafSpec::dns_san_client("foo.bar"));
        Certificate::new(leaf.cert_der)
    }

    async fn two_dns_sans(&self) -> Certificate {
        // Two DNS SANs: refused as `Ambiguous`.
        let leaf = self.root.leaf(&LeafSpec::multi_dns_san_client(&[
            "orchestrator.agents.svc",
            "other.agents.svc",
        ]));
        Certificate::new(leaf.cert_der)
    }

    async fn dns_and_uri(&self) -> Certificate {
        // Both a DNS SAN and a URI SAN: refused as `Ambiguous`.
        let leaf = self.root.leaf(&LeafSpec::dns_and_uri_client(
            ACCEPTED_DNS_SAN,
            "spiffe://another/ns/agents/sa/orchestrator",
        ));
        Certificate::new(leaf.cert_der)
    }

    async fn wildcard(&self) -> Certificate {
        // `*.ns.svc` — a wildcard never names one workload.
        let leaf = self.root.leaf(&LeafSpec::dns_san_client("*.agents.svc"));
        Certificate::new(leaf.cert_der)
    }

    async fn uppercase(&self) -> Certificate {
        // ANR-1482: `SA.NS.svc` and `sa.ns.svc` are one workload.
        let leaf = self.root.leaf(&LeafSpec::dns_san_client(UPPERCASE_DNS_SAN));
        Certificate::new(leaf.cert_der)
    }

    async fn cn_alone(&self) -> Certificate {
        // AD-077 decision 3: the CN alone is never the identity. The leaf carries no SAN, only the
        // CN; the testkit's `cn` field sets the common name.
        let mut spec = LeafSpec::client("ignored");
        spec.hosts.clear();
        spec.uris.clear();
        spec.cn = Some("orchestrator.agents.svc".to_owned());
        let leaf = self.root.leaf(&spec);
        Certificate::new(leaf.cert_der)
    }

    async fn unknown_identity(&self) -> (Certificate, String) {
        let leaf = self.root.leaf(&LeafSpec::dns_san_client(UNKNOWN_DNS_SAN));
        (Certificate::new(leaf.cert_der), UNKNOWN_DNS_SAN.to_owned())
    }
}

async fn make() -> Option<Fixture> {
    let root = TestPki::new("runtime root");
    let mut table: BTreeMap<String, std::collections::BTreeSet<String>> = BTreeMap::new();
    let mut perms = std::collections::BTreeSet::new();
    perms.insert("platform:agents.own".to_owned());
    table.insert(ACCEPTED_DNS_SAN.to_owned(), perms);
    Some(Fixture {
        root,
        identity: DnsSanIdentity::new(table),
    })
}

aap_ports::workload_identity_conformance!(make);
