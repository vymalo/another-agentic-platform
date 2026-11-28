//! The revocation store (ANR-1373): adoption and the age bound, without a socket.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::{Duration, SystemTime};

use aap_auth_workload::crl::{CrlAgePolicy, CrlRejected, CrlStore, CrlUnusable, FixedAge};
use aap_auth_workload::testkit::{LeafSpec, TestPki};
use rustls_pki_types::CertificateDer;

const ID: &str = "spiffe://another/ns/test/sa/orchestrator";

fn store(pki: &TestPki) -> CrlStore {
    let der: Vec<CertificateDer<'static>> = aap_auth_workload::parse_bundle(&pki.ca_pem()).unwrap();
    let anchors = der
        .iter()
        .map(|der| webpki::anchor_from_trusted_cert(der).unwrap().to_owned())
        .collect::<Vec<_>>();
    let store = CrlStore::new(Box::new(FixedAge::new(Duration::from_secs(7200))));
    store.retrust(&anchors);
    store
}

#[test]
fn a_list_that_was_never_read_is_unusable() {
    let pki = TestPki::new("CA");
    let store = store(&pki);
    assert!(matches!(
        store.current(SystemTime::now()),
        Err(CrlUnusable::NeverRead)
    ));
}

#[test]
fn a_fresh_list_is_adopted_and_served() {
    let pki = TestPki::new("CA");
    let store = store(&pki);
    let leaf = pki.leaf(&LeafSpec::client(ID));
    let crl = pki.crl(&[&leaf], (2099, 1, 1));
    let now = SystemTime::now();
    store.adopt(&crl, now).unwrap();
    assert_eq!(store.current(now).unwrap().as_slice(), crl.as_slice());
}

#[test]
fn a_list_past_its_bound_is_unusable() {
    let pki = TestPki::new("CA");
    let store = store(&pki);
    let crl = pki.crl(&[], (2099, 1, 1));
    let now = SystemTime::now();
    store
        .adopt(&crl, now - Duration::from_secs(3 * 60 * 60))
        .unwrap();
    assert!(matches!(store.current(now), Err(CrlUnusable::Aged { .. })));
}

#[test]
fn a_list_from_another_ca_is_not_adopted() {
    let pki = TestPki::new("CA");
    let other = TestPki::new("other CA");
    let store = store(&pki);
    let crl = other.crl(&[], (2099, 1, 1));
    assert!(matches!(
        store.adopt(&crl, SystemTime::now()),
        Err(CrlRejected::Issuer)
    ));
}

#[test]
fn a_list_that_is_not_a_crl_is_not_adopted() {
    let pki = TestPki::new("CA");
    let store = store(&pki);
    assert!(matches!(
        store.adopt(b"not a crl", SystemTime::now()),
        Err(CrlRejected::Malformed)
    ));
}

#[test]
fn a_list_past_its_next_update_is_not_adopted() {
    let pki = TestPki::new("CA");
    let store = store(&pki);
    // The CRL is valid until 2020, and the fetch is now: the issuer has not refreshed it.
    let crl = pki.crl(&[], (2020, 1, 2));
    assert!(matches!(
        store.adopt(&crl, SystemTime::now()),
        Err(CrlRejected::Expired)
    ));
}

#[test]
fn a_rejected_list_leaves_the_one_in_use_alone() {
    let pki = TestPki::new("CA");
    let store = store(&pki);
    let good = pki.crl(&[], (2099, 1, 1));
    let now = SystemTime::now();
    store.adopt(&good, now).unwrap();
    assert!(store.adopt(b"not a crl", now).is_err());
    assert_eq!(store.current(now).unwrap().as_slice(), good.as_slice());
}

#[test]
fn a_bound_of_zero_makes_every_list_stale_at_once() {
    let pki = TestPki::new("CA");
    let der: Vec<CertificateDer<'static>> = aap_auth_workload::parse_bundle(&pki.ca_pem()).unwrap();
    let anchors = der
        .iter()
        .map(|der| webpki::anchor_from_trusted_cert(der).unwrap().to_owned())
        .collect::<Vec<_>>();
    let store = CrlStore::new(Box::new(FixedAge::new(Duration::ZERO)));
    store.retrust(&anchors);
    let now = SystemTime::now();
    store
        .adopt(&pki.crl(&[], (2099, 1, 1)), now - Duration::from_secs(1))
        .unwrap();
    assert!(matches!(store.current(now), Err(CrlUnusable::Aged { .. })));
    assert_eq!(
        FixedAge::new(Duration::from_secs(1)).max_age(),
        Duration::from_secs(1)
    );
}
