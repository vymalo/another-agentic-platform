//! Cases of the `WorkloadIdentity` suite (AD-077, ANR-1482). The DNS-SAN implementation
//! (`aap-auth-workload`) is held to these.
//!
//! The certificates are **fixtures**, not minted at test time: a checked-in test CA and its leaves
//! are what the card asks for, and a suite that generated its own CA would not prove that a real
//! CA bundle loads. So an implementation hands the suite the certificates it has, with the
//! identity each one names.
//!
//! **Not covered:** the chain, the EKU and `notAfter` — those are the
//! [`ClientAuthenticator`](crate::ClientAuthenticator)'s and are not re-asserted here. **Not
//! covered:** a revoked leaf — there is no CRL.
//!
//! The CN alone is **refused** (AD-077 decision 3): the CN is free text, while the DNS SAN is a
//! name Kubernetes already owns.

use super::*;
use crate::{Certificate, IdentityError, WorkloadIdentity};

/// A certificate the identity port accepts, and what it must make of it.
#[derive(Clone, Debug)]
pub struct Accepted {
    /// The certificate.
    pub certificate: Certificate,
    /// The DNS SAN it carries, which the configuration names (mode 1, AD-077).
    pub dns_san: String,
    /// The permissions the configuration maps that identity to, in byte order.
    pub permissions: Vec<String>,
}

/// A [`WorkloadIdentity`] the suite can ask for its fixtures.
///
/// The implementation is configured so that [`accepted`](Self::accepted)'s `dns_san` maps to
/// exactly its permissions; every other method hands a certificate that is valid in every respect
/// but one, so that each refusal has a single cause.
pub trait WorkloadIdentityUnderTest: crate::WorkloadIdentity + 'static {
    /// A certificate the identity port accepts, its DNS SAN, and the permissions it maps to.
    fn accepted(&self) -> impl Future<Output = Accepted> + Send;

    /// A certificate with the accepted URI SAN and **no** DNS SAN: refused as `NoIdentity` (the
    /// mode 1 adapter does not read URI SANs).
    fn no_dns_san(&self) -> impl Future<Output = Certificate> + Send;

    /// A certificate whose DNS SAN is not `<sa>.<ns>.svc` (it is `foo`, `a.b` or `a.b.c.d`):
    /// refused as `NoIdentity` (no usable DNS SAN).
    fn wrong_shape(&self) -> impl Future<Output = Certificate> + Send;

    /// A certificate with **two** DNS SANs: refused as `Ambiguous`.
    fn two_dns_sans(&self) -> impl Future<Output = Certificate> + Send;

    /// A certificate with **both** a DNS SAN and a URI SAN: refused as `Ambiguous` (mode 1 does
    /// not silently win, AD-077).
    fn dns_and_uri(&self) -> impl Future<Output = Certificate> + Send;

    /// A certificate with a **wildcard** DNS SAN (`*.ns.svc`): refused as `NoIdentity` (a
    /// wildcard never names one workload).
    fn wildcard(&self) -> impl Future<Output = Certificate> + Send;

    /// A certificate with the accepted DNS SAN, **upper-case** (`SA.NS.svc`): the suite accepts
    /// it, normalising to lower-case — the table key is `sa.ns.svc` and the principal's subject is
    /// the lower-cased form. ANR-1482: case-insensitive DNS SANs.
    fn uppercase(&self) -> impl Future<Output = Certificate> + Send;

    /// A certificate with the **CN** of the accepted workload and no DNS SAN: refused (AD-077
    /// decision 3, the CN is never the identity).
    fn cn_alone(&self) -> impl Future<Output = Certificate> + Send;

    /// A certificate with a DNS SAN the configuration does not name.
    fn unknown_identity(&self) -> impl Future<Output = (Certificate, String)> + Send;
}

/// What an error shows: its message, its debug form and those of its whole chain of sources.
fn shown(error: &IdentityError) -> String {
    format!("{error} {error:?}")
}

/// Panics when `error` shows `identity` or the sentinel.
fn assert_hides(when: &str, error: &IdentityError, identity: &str) {
    let text = shown(error);
    for secret in [identity, SENTINEL] {
        assert!(
            !text.contains(secret),
            "{when}: the error holds the identity ({secret}): {text}"
        );
    }
}

/// Cases of the workload-identity suite, as plain async functions for harnesses that do not use
/// the macro.
#[allow(missing_docs)] // each case is named for what it asserts
pub mod cases {
    use super::*;

    /// The DNS SAN `<sa>.<ns>.svc` is the workload's name; the permissions are what the
    /// configuration maps it to.
    pub async fn a_dns_san_is_the_workload_and_its_permissions<W: WorkloadIdentityUnderTest>(w: W) {
        let Accepted {
            certificate,
            dns_san,
            permissions,
        } = w.accepted().await;
        let principal = w.identify(&certificate).await.unwrap();
        assert_eq!(principal.subject(), dns_san);
        assert_eq!(
            principal.permissions().collect::<Vec<_>>(),
            permissions,
            "the permissions the configuration maps the DNS SAN to, in byte order"
        );
        assert!(principal.holds("platform:agents.own"));
        assert_eq!(principal.with_prefix("platform:").count(), 1);
    }

    /// A certificate with no DNS SAN at all (only a URI SAN): refused as `NoIdentity` — mode 1
    /// reads DNS SANs alone.
    pub async fn a_certificate_without_a_dns_san_is_no_identity<W: WorkloadIdentityUnderTest>(
        w: W,
    ) {
        let certificate = w.no_dns_san().await;
        let err = w.identify(&certificate).await.unwrap_err();
        assert!(matches!(err, IdentityError::NoIdentity), "{err:?}");
        assert_eq!(err.class(), ErrorClass::Invalid);
    }

    /// A certificate whose DNS SAN is not `<sa>.<ns>.svc`: refused as `NoIdentity` — the SAN is
    /// there, it is just not the shape Kubernetes already owns.
    pub async fn a_dns_san_in_the_wrong_shape_is_no_identity<W: WorkloadIdentityUnderTest>(w: W) {
        let certificate = w.wrong_shape().await;
        let err = w.identify(&certificate).await.unwrap_err();
        assert!(matches!(err, IdentityError::NoIdentity), "{err:?}");
    }

    /// A certificate with **two** DNS SANs: refused as `Ambiguous` (which one?).
    pub async fn a_certificate_with_two_dns_sans_is_ambiguous<W: WorkloadIdentityUnderTest>(w: W) {
        let certificate = w.two_dns_sans().await;
        let err = w.identify(&certificate).await.unwrap_err();
        assert!(matches!(err, IdentityError::Ambiguous), "{err:?}");
    }

    /// A certificate with **both** a DNS SAN and a URI SAN: refused as `Ambiguous`. Mode 1 does
    /// not silently win — the adapter refuses the certificate rather than pick one SAN.
    pub async fn a_dns_and_a_uri_san_are_ambiguous<W: WorkloadIdentityUnderTest>(w: W) {
        let certificate = w.dns_and_uri().await;
        let err = w.identify(&certificate).await.unwrap_err();
        assert!(matches!(err, IdentityError::Ambiguous), "{err:?}");
    }

    /// A wildcard DNS SAN (`*.ns.svc`) is refused as `NoIdentity`: a wildcard never names one
    /// workload.
    pub async fn a_wildcard_dns_san_is_no_identity<W: WorkloadIdentityUnderTest>(w: W) {
        let certificate = w.wildcard().await;
        let err = w.identify(&certificate).await.unwrap_err();
        assert!(matches!(err, IdentityError::NoIdentity), "{err:?}");
    }

    /// AD-077 decision 3: the CN alone is refused — the CN is free text, while the DNS SAN is a
    /// name Kubernetes already owns.
    pub async fn the_cn_alone_is_no_identity<W: WorkloadIdentityUnderTest>(w: W) {
        let certificate = w.cn_alone().await;
        let err = w.identify(&certificate).await.unwrap_err();
        assert!(matches!(err, IdentityError::NoIdentity), "{err:?}");
    }

    /// Upper-case DNS SANs are one workload: `SA.NS.svc` and `sa.ns.svc` map to the same
    /// `Principal` (case-insensitive, AD-077).
    pub async fn an_uppercase_dns_san_normalises_to_the_same_workload<
        W: WorkloadIdentityUnderTest,
    >(
        w: W,
    ) {
        let Accepted { dns_san, .. } = w.accepted().await;
        let lower = dns_san.to_ascii_lowercase();
        let certificate = w.uppercase().await;
        let principal = w.identify(&certificate).await.unwrap();
        assert_eq!(
            principal.subject(),
            lower,
            "the upper-case SAN normalises to the lower-case subject"
        );
    }

    /// A DNS SAN the configuration does not name is refused as `UnknownIdentity`.
    pub async fn a_dns_san_the_configuration_does_not_name_is_unknown<
        W: WorkloadIdentityUnderTest,
    >(
        w: W,
    ) {
        let (certificate, identity) = w.unknown_identity().await;
        let err = w.identify(&certificate).await.unwrap_err();
        assert!(
            matches!(err, IdentityError::UnknownIdentity),
            "{identity}: {err:?}"
        );
    }

    /// An error does not carry the DNS SAN, the certificate or its identity: every refusal must be
    /// safe to log and to put in a problem detail.
    pub async fn an_error_does_not_carry_the_dns_san_or_the_certificate<
        W: WorkloadIdentityUnderTest,
    >(
        w: W,
    ) {
        let (certificate, identity) = w.unknown_identity().await;
        let err = w.identify(&certificate).await.unwrap_err();
        assert_hides("an unknown DNS SAN", &err, &identity);
        let debug = format!("{certificate:?}");
        assert!(
            !debug.contains(&identity),
            "a certificate's Debug shows the identity: {debug}"
        );
        assert!(
            !debug.contains(&hex(certificate.as_der())),
            "a certificate's Debug shows its bytes: {debug}"
        );
    }

    /// Garbage bytes are not a certificate: refused as `Malformed`.
    pub async fn garbage_is_malformed<W: WorkloadIdentityUnderTest>(w: W) {
        let certificate = Certificate::new(b"not a certificate".to_vec());
        let err = w.identify(&certificate).await.unwrap_err();
        assert!(matches!(err, IdentityError::Malformed), "{err:?}");
    }

    /// Only the configured permissions are granted: a workload never gets a permission the
    /// configuration did not name.
    pub async fn only_the_configured_permissions_are_granted<W: WorkloadIdentityUnderTest>(w: W) {
        let Accepted {
            certificate,
            permissions,
            ..
        } = w.accepted().await;
        let principal = w.identify(&certificate).await.unwrap();
        assert_eq!(
            principal.with_prefix("platform:").collect::<Vec<_>>(),
            permissions,
            "a workload never gets a permission the configuration did not name"
        );
        assert!(!principal.holds("platform:agents.write"));
        assert!(!principal.holds("secrets.pick"));
    }
}

/// The bytes of `der` as lowercase hex, for a test that looks for them in a message.
fn hex(der: &[u8]) -> String {
    let mut out = String::with_capacity(der.len() * 2);
    for byte in der {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// Generate one `#[tokio::test]` per case of the workload-identity suite. `$make` is a path to an
/// `async fn() -> Option<W>` where `W: WorkloadIdentityUnderTest`; `None` skips the suite, unless
/// `AAP_TEST_REQUIRE_BACKEND=1`, which fails it instead.
#[macro_export]
macro_rules! workload_identity_conformance {
    ($make:path) => {
        $crate::workload_identity_conformance!(@cases $make;
            a_dns_san_is_the_workload_and_its_permissions,
            a_certificate_without_a_dns_san_is_no_identity,
            a_dns_san_in_the_wrong_shape_is_no_identity,
            a_certificate_with_two_dns_sans_is_ambiguous,
            a_dns_and_a_uri_san_are_ambiguous,
            a_wildcard_dns_san_is_no_identity,
            the_cn_alone_is_no_identity,
            an_uppercase_dns_san_normalises_to_the_same_workload,
            a_dns_san_the_configuration_does_not_name_is_unknown,
            an_error_does_not_carry_the_dns_san_or_the_certificate,
            garbage_is_malformed,
            only_the_configured_permissions_are_granted,
        );
    };
    (@cases $make:path; $($case:ident),* $(,)?) => {
        $(
            #[tokio::test]
            async fn $case() {
                let Some(identity) = $make().await else {
                    $crate::testkit::skipped(&format!("{}: workload identity not configured", stringify!($case)));
                    return;
                };
                $crate::testkit::workload_identity::cases::$case(identity).await;
            }
        )*
    };
}
