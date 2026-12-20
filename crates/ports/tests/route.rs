//! The route provider suite runs on the in-memory provider; the `none` provider and the checks of a spec have
//! their own cases; and the suite fails the providers it is meant to fail.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use aap_ports::memory::MemoryRouteProvider;
use aap_ports::{
    NoRouteProvider, RouteError, RouteId, RouteProvider, RouteRefusal, RouteSpec, RouteState,
};

mod memory_private {
    async fn make() -> Option<aap_ports::memory::MemoryRouteProvider> {
        Some(aap_ports::memory::MemoryRouteProvider::new())
    }
    aap_ports::route_provider_conformance!(make);
}

mod memory_public {
    async fn make() -> Option<aap_ports::memory::MemoryRouteProvider> {
        Some(aap_ports::memory::MemoryRouteProvider::with_allow_public(
            true,
        ))
    }
    aap_ports::route_provider_conformance!(make);
}

fn spec(hosts: &[&str]) -> RouteSpec {
    RouteSpec {
        id: RouteId::new("team", "coder"),
        agent: "coder".to_owned(),
        hostnames: hosts.iter().map(|h| (*h).to_owned()).collect(),
        public: false,
        tls_secret: None,
    }
}

#[tokio::test]
async fn the_none_provider_checks_a_route_and_exposes_nothing() {
    let none = NoRouteProvider;
    let r = spec(&["coder.example.test"]);
    assert_eq!(none.ensure(&r).await.unwrap(), RouteState::NotExposed);
    assert!(!RouteState::NotExposed.is_programmed());
    assert_eq!(none.state(&r.id).await.unwrap(), None);
    none.delete(&r.id).await.unwrap();
    assert!(matches!(
        none.ensure(&spec(&[])).await.unwrap_err(),
        RouteError::Invalid(_)
    ));
}

#[test]
fn a_spec_is_checked_for_agent_hostnames_and_duplicates() {
    assert!(
        spec(&["a.example.test", "b-1.example.test"])
            .check()
            .is_ok()
    );
    let mut no_agent = spec(&["a.example.test"]);
    no_agent.agent.clear();
    for bad in [
        no_agent,
        spec(&[]),
        spec(&["*.example.test"]),
        spec(&["A.example.test"]),
        spec(&["-a.example.test"]),
        spec(&["a-.example.test"]),
        spec(&["a..example.test"]),
        spec(&["localhost"]),
        spec(&["a.example.test", "a.example.test"]),
        spec(&[&format!("{}.example.test", "a".repeat(64))]),
        spec(&[&format!("{}.test", "a.".repeat(130))]),
    ] {
        assert!(bad.check().is_err(), "{bad:?}");
    }
}

#[tokio::test]
async fn the_memory_provider_names_the_route_that_holds_a_hostname() {
    let p = MemoryRouteProvider::new();
    let first = spec(&["coder.example.test"]);
    let mut second = spec(&["coder.example.test"]);
    second.id = RouteId::new("team", "other");
    p.ensure(&first).await.unwrap();
    assert_eq!(
        p.ensure(&second).await.unwrap(),
        RouteState::Refused(RouteRefusal::HostnameClaimed {
            hostname: "coder.example.test".to_owned(),
            by: first.id.clone()
        })
    );
    assert_eq!(p.routes(), vec![first]);
}

// ---- providers the suite must fail --------------------------------------------------------------

mod faulty {
    use super::*;
    use aap_ports::testkit::{self, RouteProviderUnderTest};
    use futures::future::BoxFuture;

    #[derive(Clone, Copy, PartialEq)]
    enum Fault {
        /// Every route is kept under a key of its own, so no claim is ever seen.
        IgnoresClaims,
        /// Public routes are programmed although the provider says it does not allow them.
        PublicAllowedAgainstItsWord,
        /// A spec no provider accepts is called programmed.
        InvalidIsProgrammed,
    }

    #[derive(Clone)]
    struct Faulty(Fault, MemoryRouteProvider);

    fn alone(id: &RouteId) -> RouteId {
        RouteId::new(id.to_string(), "x")
    }

    impl RouteProvider for Faulty {
        fn ensure<'a>(
            &'a self,
            route: &'a RouteSpec,
        ) -> BoxFuture<'a, Result<RouteState, RouteError>> {
            Box::pin(async move {
                match self.0 {
                    Fault::IgnoresClaims => {
                        let mut own = route.clone();
                        own.id = alone(&route.id);
                        self.1.ensure(&own).await
                    }
                    Fault::PublicAllowedAgainstItsWord => self.1.ensure(route).await,
                    Fault::InvalidIsProgrammed if route.check().is_err() => {
                        Ok(RouteState::Programmed)
                    }
                    Fault::InvalidIsProgrammed => self.1.ensure(route).await,
                }
            })
        }

        fn delete<'a>(&'a self, id: &'a RouteId) -> BoxFuture<'a, Result<(), RouteError>> {
            Box::pin(async move {
                match self.0 {
                    Fault::IgnoresClaims => self.1.delete(&alone(id)).await,
                    _ => self.1.delete(id).await,
                }
            })
        }

        fn state<'a>(
            &'a self,
            id: &'a RouteId,
        ) -> BoxFuture<'a, Result<Option<RouteState>, RouteError>> {
            Box::pin(async move {
                match self.0 {
                    Fault::IgnoresClaims => self.1.state(&alone(id)).await,
                    _ => self.1.state(id).await,
                }
            })
        }
    }

    impl RouteProviderUnderTest for Faulty {
        fn allows_public(&self) -> bool {
            // the provider "says" it refuses public routes; the wrapped one allows them
            self.0 != Fault::PublicAllowedAgainstItsWord
        }
        async fn break_backend(&self) {
            self.1.break_backend();
        }
        async fn heal(&self) {
            self.1.heal();
        }
    }

    fn faulty(fault: Fault, allow_public: bool) -> Faulty {
        Faulty(fault, MemoryRouteProvider::with_allow_public(allow_public))
    }

    #[tokio::test]
    #[should_panic]
    async fn a_provider_that_ignores_claims_fails_the_suite() {
        testkit::route::a_claimed_hostname_is_refused(faulty(Fault::IgnoresClaims, false)).await;
    }

    #[tokio::test]
    #[should_panic]
    async fn a_provider_that_allows_public_routes_against_its_word_fails_the_suite() {
        testkit::route::a_public_route_needs_the_providers_leave(faulty(
            Fault::PublicAllowedAgainstItsWord,
            true,
        ))
        .await;
    }

    #[tokio::test]
    #[should_panic]
    async fn a_provider_that_calls_an_invalid_route_programmed_fails_the_suite() {
        testkit::route::an_invalid_route_is_an_error_not_a_state(faulty(
            Fault::InvalidIsProgrammed,
            false,
        ))
        .await;
    }
}
