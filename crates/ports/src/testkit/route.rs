//! Cases of the route provider suite (AD-090): the rules every [`RouteProvider`](crate::RouteProvider) keeps.
//!
//! Every case names its namespace, routes and hostnames afresh, so the cases run in parallel against one backend.

use std::future::Future;

use crate::testkit::unique;
use crate::{
    Classify, ErrorClass, MAX_HOSTNAMES, RouteError, RouteId, RouteProvider, RouteRefusal,
    RouteSpec, RouteState,
};

/// A [`RouteProvider`] the suite can drive.
pub trait RouteProviderUnderTest: RouteProvider + 'static {
    /// Whether the provider was built to allow public routes.
    fn allows_public(&self) -> bool;
    /// From now on the backend cannot be reached (until `heal`).
    fn break_backend(&self) -> impl Future<Output = ()> + Send;
    /// The backend can be reached again.
    fn heal(&self) -> impl Future<Output = ()> + Send;
}

fn host() -> String {
    format!("{}.example.test", unique("h"))
}

fn route(namespace: &str, hostnames: &[&str]) -> RouteSpec {
    RouteSpec {
        id: RouteId::new(namespace, unique("route")),
        agent: unique("agent"),
        hostnames: hostnames.iter().map(|h| (*h).to_owned()).collect(),
        public: false,
        tls_secret: None,
    }
}

macro_rules! cases {
    ($($(#[$doc:meta])* pub async fn $name:ident<$p:ident>($arg:ident: $ty:ty) $body:block)*) => {
        $($(#[$doc])* pub async fn $name<$p: RouteProviderUnderTest>($arg: $ty) $body)*
    };
}

cases! {
    /// A valid private route is programmed, and the provider then holds it.
    pub async fn a_valid_route_is_programmed<P>(p: P) {
        let r = route(&unique("ns"), &[&host()]);
        assert_eq!(p.ensure(&r).await.unwrap(), RouteState::Programmed);
        assert_eq!(p.state(&r.id).await.unwrap(), Some(RouteState::Programmed));
    }

    /// A route nobody made is not held.
    pub async fn a_route_nobody_made_is_not_held<P>(p: P) {
        let id = RouteId::new(unique("ns"), unique("route"));
        assert_eq!(p.state(&id).await.unwrap(), None);
    }

    /// Asking twice is one route.
    pub async fn ensure_is_idempotent<P>(p: P) {
        let r = route(&unique("ns"), &[&host()]);
        assert_eq!(p.ensure(&r).await.unwrap(), RouteState::Programmed);
        assert_eq!(p.ensure(&r).await.unwrap(), RouteState::Programmed);
        assert_eq!(p.state(&r.id).await.unwrap(), Some(RouteState::Programmed));
    }

    /// A second route of the namespace cannot claim a hostname the first holds, and the first stays.
    pub async fn a_claimed_hostname_is_refused<P>(p: P) {
        let ns = unique("ns");
        let shared = host();
        let first = route(&ns, &[&shared]);
        let second = route(&ns, &[&host(), &shared]);
        assert_eq!(p.ensure(&first).await.unwrap(), RouteState::Programmed);
        assert_eq!(
            p.ensure(&second).await.unwrap(),
            RouteState::Refused(RouteRefusal::HostnameClaimed {
                hostname: shared,
                by: first.id.clone(),
            })
        );
        assert_eq!(p.state(&second.id).await.unwrap(), None, "a refusal holds nothing");
        assert_eq!(p.state(&first.id).await.unwrap(), Some(RouteState::Programmed));
    }

    /// A hostname names a place in one namespace: another namespace may use the same name.
    pub async fn a_hostname_is_claimed_within_a_namespace<P>(p: P) {
        let shared = host();
        let one = route(&unique("ns"), &[&shared]);
        let two = route(&unique("ns"), &[&shared]);
        assert_eq!(p.ensure(&one).await.unwrap(), RouteState::Programmed);
        assert_eq!(p.ensure(&two).await.unwrap(), RouteState::Programmed);
    }

    /// An update replaces the hostnames, and the ones it drops are free for another route.
    pub async fn an_update_releases_the_hostnames_it_drops<P>(p: P) {
        let ns = unique("ns");
        let (old, new) = (host(), host());
        let mut first = route(&ns, &[&old]);
        assert_eq!(p.ensure(&first).await.unwrap(), RouteState::Programmed);
        first.hostnames = vec![new];
        assert_eq!(p.ensure(&first).await.unwrap(), RouteState::Programmed);
        let second = route(&ns, &[&old]);
        assert_eq!(p.ensure(&second).await.unwrap(), RouteState::Programmed);
    }

    /// Deleting a route releases its hostnames and is idempotent.
    pub async fn deleting_a_route_releases_its_hostnames<P>(p: P) {
        let ns = unique("ns");
        let shared = host();
        let first = route(&ns, &[&shared]);
        assert_eq!(p.ensure(&first).await.unwrap(), RouteState::Programmed);
        p.delete(&first.id).await.unwrap();
        p.delete(&first.id).await.unwrap();
        assert_eq!(p.state(&first.id).await.unwrap(), None);
        let second = route(&ns, &[&shared]);
        assert_eq!(p.ensure(&second).await.unwrap(), RouteState::Programmed);
    }

    /// Deleting one route leaves the others.
    pub async fn deleting_a_route_leaves_the_others<P>(p: P) {
        let ns = unique("ns");
        let (a, b) = (route(&ns, &[&host()]), route(&ns, &[&host()]));
        p.ensure(&a).await.unwrap();
        p.ensure(&b).await.unwrap();
        p.delete(&a.id).await.unwrap();
        assert_eq!(p.state(&b.id).await.unwrap(), Some(RouteState::Programmed));
    }

    /// A public route is programmed only by a provider that allows it, and refused (holding nothing) otherwise.
    pub async fn a_public_route_needs_the_providers_leave<P>(p: P) {
        let mut r = route(&unique("ns"), &[&host()]);
        r.public = true;
        let got = p.ensure(&r).await.unwrap();
        if p.allows_public() {
            assert_eq!(got, RouteState::Programmed);
        } else {
            assert_eq!(got, RouteState::Refused(RouteRefusal::PublicNotAllowed));
            assert_eq!(p.state(&r.id).await.unwrap(), None);
        }
    }

    /// A refused update leaves the route as it was.
    pub async fn a_refused_update_changes_nothing<P>(p: P) {
        let ns = unique("ns");
        let taken = host();
        let holder = route(&ns, &[&taken]);
        let mut mine = route(&ns, &[&host()]);
        p.ensure(&holder).await.unwrap();
        p.ensure(&mine).await.unwrap();
        let before = mine.hostnames.clone();
        mine.hostnames = vec![taken];
        assert!(matches!(p.ensure(&mine).await.unwrap(), RouteState::Refused(_)));
        // `mine` still holds its first hostname: another route of the namespace cannot take it
        let thief = route(&ns, &[&before[0]]);
        assert!(matches!(p.ensure(&thief).await.unwrap(), RouteState::Refused(_)));
    }

    /// A spec no provider accepts is an `Invalid` error, never a state, and holds nothing.
    pub async fn an_invalid_route_is_an_error_not_a_state<P>(p: P) {
        let ns = unique("ns");
        let nine: Vec<String> = (0..=MAX_HOSTNAMES).map(|_| host()).collect();
        let nine: Vec<&str> = nine.iter().map(String::as_str).collect();
        let dup = host();
        let cases = [
            route(&ns, &[]),
            route(&ns, &nine),
            route(&ns, &["*.example.test"]),
            route(&ns, &["Upper.example.test"]),
            route(&ns, &["nodot"]),
            route(&ns, &[&dup, &dup]),
        ];
        for r in cases {
            let err = p.ensure(&r).await.unwrap_err();
            assert!(matches!(err, RouteError::Invalid(_)), "{err:?}");
            assert_eq!(err.class(), ErrorClass::Invalid);
            assert_eq!(p.state(&r.id).await.unwrap(), None);
        }
    }

    /// An unreachable backend is a transient error, and changes nothing.
    pub async fn an_unreachable_backend_is_a_transient_error<P>(p: P) {
        let ns = unique("ns");
        let kept = route(&ns, &[&host()]);
        p.ensure(&kept).await.unwrap();
        p.break_backend().await;
        let fresh = route(&ns, &[&host()]);
        let err = p.ensure(&fresh).await.unwrap_err();
        assert!(matches!(err, RouteError::Unavailable(_)), "{err:?}");
        assert_eq!(err.class(), ErrorClass::Transient);
        assert!(p.delete(&kept.id).await.is_err());
        assert!(p.state(&kept.id).await.is_err());
        p.heal().await;
        assert_eq!(p.state(&kept.id).await.unwrap(), Some(RouteState::Programmed));
        assert_eq!(p.state(&fresh.id).await.unwrap(), None);
    }
}

/// Generate one `#[tokio::test]` per case of the route provider suite. `$make` is a path to an
/// `async fn() -> Option<P>` where `P: RouteProviderUnderTest`; `None` skips the suite, unless
/// `AAP_TEST_REQUIRE_BACKEND=1`, which fails it instead.
#[macro_export]
macro_rules! route_provider_conformance {
    ($make:path) => {
        $crate::route_provider_conformance!(@cases $make;
            a_valid_route_is_programmed, a_route_nobody_made_is_not_held, ensure_is_idempotent,
            a_claimed_hostname_is_refused, a_hostname_is_claimed_within_a_namespace,
            an_update_releases_the_hostnames_it_drops, deleting_a_route_releases_its_hostnames,
            deleting_a_route_leaves_the_others, a_public_route_needs_the_providers_leave,
            a_refused_update_changes_nothing, an_invalid_route_is_an_error_not_a_state,
            an_unreachable_backend_is_a_transient_error,
        );
    };
    (@cases $make:path; $($case:ident),* $(,)?) => {
        $(
            #[tokio::test]
            async fn $case() {
                let Some(provider) = $make().await else {
                    $crate::testkit::skipped(&format!("{}: route provider not configured", stringify!($case)));
                    return;
                };
                $crate::testkit::route::$case(provider).await;
            }
        )*
    };
}
