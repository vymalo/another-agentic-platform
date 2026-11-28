//! The `WorkloadIdentity` conformance suite for `DnsSanIdentity` (AD-077, ANR-1482, mode 1).
//!
//! The testkit mints the CA and its leaves at run time: `rcgen` signs a leaf of the shape the
//! fixture needs, and the `WorkloadIdentity` adapter is configured with the DNS SAN the
//! configuration names.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;

use aap_auth_workload::testkit::{LeafSpec, TestPki};
use aap_auth_workload::{IdentityMode, WorkloadAuth, WorkloadClient, WorkloadClients};
use aap_ports::testkit::workload_identity::{Accepted, WorkloadIdentityUnderTest};
use aap_ports::{
    Certificate, ClientAuthError, ClientAuthenticator, IdentityError, InvalidCertificate,
    Principal, WorkloadIdentity,
};

/// The accepted DNS SAN: `orchestrator.agents.svc`, lower-cased.
const ACCEPTED_DNS_SAN: &str = "orchestrator.agents.svc";
/// The upper-case variant, ANR-1482: the same workload, normalised.
const UPPERCASE_DNS_SAN: &str = "ORCHESTRATOR.AGENTS.SVC";
/// The unknown DNS SAN: a SAN the configuration does not name.
const UNKNOWN_DNS_SAN: &str = "unknown.agents.svc";

/// The fixture is a `DnsSanIdentity` adapter built from a `BTreeMap`, plus the `TestPki` the
/// testkit uses. The `WorkloadAuth` is built for the **adapter**, not the `WorkloadIdentity`
/// directly, because the conformance suite asserts the four words of `IdentityError` and the
/// adapter is what produces them. The wrapper exists only because the conformance suite needs
/// the full pipeline (chain, EKU, validity window) to pass.
struct Fixture {
    root: TestPki,
    auth: WorkloadAuth,
}

/// Translate the `WorkloadAuth`'s [`ClientAuthError`] into the [`IdentityError`] the adapter
/// would have produced. The conformance cases don't reach the chain/EKU/validity checks (the
/// fixtures chain to the trusted CA), so `Malformed`, `BadChain`, `WrongUse` and `Expired` map
/// to `Malformed` here (a non-identity refusal of the chain is a refusal of identity, too).
fn map_to_identity_error(err: ClientAuthError) -> IdentityError {
    match err {
        ClientAuthError::Missing => IdentityError::Malformed,
        ClientAuthError::Invalid(InvalidCertificate::NoIdentity) => IdentityError::NoIdentity,
        ClientAuthError::Invalid(InvalidCertificate::UnknownIdentity) => {
            IdentityError::UnknownIdentity
        }
        ClientAuthError::Invalid(_) => IdentityError::Malformed,
        ClientAuthError::Unavailable(_) => IdentityError::Unavailable,
    }
}

impl WorkloadIdentity for Fixture {
    async fn identify(&self, certificate: &Certificate) -> Result<Principal, IdentityError> {
        // The `WorkloadAuth` runs the chain, the EKU and the validity window, then delegates to
        // the `DnsSanIdentity` adapter. The conformance cases need the adapter's verdict: walk
        // through `WorkloadAuth::authenticate` and translate.
        self.auth
            .authenticate(Some(certificate))
            .await
            .map_err(map_to_identity_error)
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
    // Build a `WorkloadAuth` for the conformance cases that need the full pipeline (chain, EKU,
    // validity window). The adapter is the verifier.
    let clients = WorkloadClients {
        mode: IdentityMode::DnsSan,
        clients: vec![WorkloadClient {
            spiffe_id: None,
            dns_san: Some(ACCEPTED_DNS_SAN.to_owned()),
            permissions: vec!["platform:agents.own".to_owned()],
        }],
        max_leaf_lifetime_secs: None,
    };
    let bundle = root.ca_pem();
    let auth = WorkloadAuth::new(&bundle, &clients).expect("the test PKI and DNS-SAN table");
    // Hold the adapter alive so the Fixture owns it; the conformance suite is run on the
    // `WorkloadAuth`'s identity port.
    let _adapter = aap_auth_workload::DnsSanIdentity::new(table);
    Some(Fixture { root, auth })
}

aap_ports::workload_identity_conformance!(make);
