//! Where an agent is reached while the activator fronts it: `<name>-direct.<namespace>` (AD-058 P3a-2), a Service the operator
//! keeps next to the agent's own, whose selector is always the agent's workload.

use std::fmt;
use std::sync::Arc;

use aap_ports::RuntimeId;

type Resolver = dyn Fn(&RuntimeId) -> String + Send + Sync;

/// The address of an agent's `-direct` Service. Cheap to clone.
#[derive(Clone)]
pub struct Direct {
    base: Arc<Resolver>,
}

impl fmt::Debug for Direct {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Direct").finish_non_exhaustive()
    }
}

impl Direct {
    /// `http://<name>-direct.<namespace><suffix>:<port>`. `suffix` is the cluster's (`.svc`, or `.svc.cluster.local`), with or
    /// without its leading dot; empty is none. `port` is the A2A port of the agents (8080).
    #[must_use]
    pub fn in_cluster(suffix: &str, port: u16) -> Self {
        let suffix = suffix.trim().trim_start_matches('.');
        let suffix = if suffix.is_empty() {
            String::new()
        } else {
            format!(".{suffix}")
        };
        Self::with_resolver(move |id| {
            format!("http://{}-direct.{}{suffix}:{port}", id.name(), id.scope())
        })
    }

    /// The base URL (scheme, authority and any path prefix, no trailing `/`) `resolve` names for each agent. For tests, and for
    /// a deployment whose agents are not at the cluster's service addresses.
    #[must_use]
    pub fn with_resolver(resolve: impl Fn(&RuntimeId) -> String + Send + Sync + 'static) -> Self {
        Self {
            base: Arc::new(resolve),
        }
    }

    /// The URL of `path_and_query` (starting with `/`) on `agent`.
    #[must_use]
    pub fn url(&self, agent: &RuntimeId, path_and_query: &str) -> String {
        format!("{}{path_and_query}", (self.base)(agent))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_is_the_direct_service_of_the_agent_in_its_namespace() {
        let id = RuntimeId::new("team-a", "coder");
        for (suffix, want) in [
            ("", "http://coder-direct.team-a:8080/x?y=1"),
            (".svc", "http://coder-direct.team-a.svc:8080/x?y=1"),
            ("svc", "http://coder-direct.team-a.svc:8080/x?y=1"),
            (
                " .svc.cluster.local ",
                "http://coder-direct.team-a.svc.cluster.local:8080/x?y=1",
            ),
        ] {
            assert_eq!(Direct::in_cluster(suffix, 8080).url(&id, "/x?y=1"), want);
        }
        assert_eq!(
            Direct::in_cluster(".svc", 9000).url(&id, "/"),
            "http://coder-direct.team-a.svc:9000/"
        );
    }
}
