//! `MemoryRouteProvider`: a [`RouteProvider`] that keeps its routes in memory and enforces the rules of the port.

use std::collections::BTreeMap;
use std::sync::Arc;

use futures::future::BoxFuture;

use super::Cell;
use crate::testkit::RouteProviderUnderTest;
use crate::{RouteError, RouteId, RouteProvider, RouteRefusal, RouteSpec, RouteState};

#[derive(Default)]
struct State {
    routes: BTreeMap<RouteId, RouteSpec>,
    broken: bool,
}

/// An in-memory [`RouteProvider`]. A hostname names one route of a namespace; a public route needs
/// `allow_public`. Cheap to clone: every clone is a handle on the same routes.
#[derive(Clone, Default)]
pub struct MemoryRouteProvider {
    allow_public: bool,
    state: Arc<Cell<State>>,
}

impl MemoryRouteProvider {
    /// A provider that refuses public routes.
    pub fn new() -> Self {
        Self::default()
    }

    /// A provider that allows public routes when `allow_public`.
    pub fn with_allow_public(allow_public: bool) -> Self {
        Self {
            allow_public,
            ..Self::default()
        }
    }

    /// The routes held, in order.
    pub fn routes(&self) -> Vec<RouteSpec> {
        self.state.with(|s| s.routes.values().cloned().collect())
    }

    /// The backend cannot be reached until [`heal`](Self::heal).
    pub fn break_backend(&self) {
        self.state.with(|s| s.broken = true);
    }

    /// The backend can be reached again.
    pub fn heal(&self) {
        self.state.with(|s| s.broken = false);
    }
}

fn unavailable() -> RouteError {
    RouteError::Unavailable("scripted: unreachable".into())
}

impl RouteProvider for MemoryRouteProvider {
    fn ensure<'a>(&'a self, route: &'a RouteSpec) -> BoxFuture<'a, Result<RouteState, RouteError>> {
        Box::pin(async move {
            route.check()?;
            self.state.with(|s| {
                if s.broken {
                    return Err(unavailable());
                }
                if route.public && !self.allow_public {
                    return Ok(RouteState::Refused(RouteRefusal::PublicNotAllowed));
                }
                let clash = s
                    .routes
                    .values()
                    .filter(|other| {
                        other.id != route.id && other.id.namespace == route.id.namespace
                    })
                    .find_map(|other| {
                        route
                            .hostnames
                            .iter()
                            .find(|h| other.hostnames.contains(h))
                            .map(|h| (h.clone(), other.id.clone()))
                    });
                if let Some((hostname, by)) = clash {
                    return Ok(RouteState::Refused(RouteRefusal::HostnameClaimed {
                        hostname,
                        by,
                    }));
                }
                s.routes.insert(route.id.clone(), route.clone());
                Ok(RouteState::Programmed)
            })
        })
    }

    fn delete<'a>(&'a self, id: &'a RouteId) -> BoxFuture<'a, Result<(), RouteError>> {
        Box::pin(async move {
            self.state.with(|s| {
                if s.broken {
                    return Err(unavailable());
                }
                s.routes.remove(id);
                Ok(())
            })
        })
    }

    fn state<'a>(
        &'a self,
        id: &'a RouteId,
    ) -> BoxFuture<'a, Result<Option<RouteState>, RouteError>> {
        Box::pin(async move {
            self.state.with(|s| {
                if s.broken {
                    return Err(unavailable());
                }
                Ok(s.routes.contains_key(id).then_some(RouteState::Programmed))
            })
        })
    }
}

impl RouteProviderUnderTest for MemoryRouteProvider {
    fn allows_public(&self) -> bool {
        self.allow_public
    }

    async fn break_backend(&self) {
        Self::break_backend(self);
    }

    async fn heal(&self) {
        Self::heal(self);
    }
}
