//! `ToolUniverse`: its judgement, its users and its pass.

use std::sync::Arc;

use std::collections::BTreeMap;

use aap_api::{AgentService, SharedStatus, ToolProvider, ToolUniverse};
use aap_domain::{
    ConfigIssue, UniverseIssue, check_chain, unknown_includes, validate_tool_universe,
};
use aap_tool_probe::ProbeOutcome;
use kube::runtime::reflector::{ObjectRef, Store};
use kube::{Api, ResourceExt};

use super::{Resolution, Shared, SharedContext};
use crate::error::Error;
use crate::service::{Referent, read_referent};
use crate::watches::{universes_above, universes_using_provider, users_of_tool_universe};

impl Shared for ToolUniverse {
    const CONTROLLER: &'static str = "tooluniverse";
    const WOKEN_BY_UNIVERSES: bool = true;
    const WOKEN_BY_PROVIDERS: bool = true;
    fn judge(&self) -> Result<(), Vec<ConfigIssue>> {
        validate_tool_universe(self)
    }
    fn users(&self, ctx: &SharedContext) -> Vec<Arc<AgentService>> {
        users_of_tool_universe(&ctx.services, &ctx.configs, ctx.universes.as_ref(), self)
    }
    fn current(&self) -> Option<&SharedStatus> {
        self.status.as_ref()
    }
    async fn probe(&self, _ctx: &SharedContext, _accepted: bool) -> Option<ProbeOutcome> {
        None
    }
    /// The universe's own status judges its `extends` chain against the universes of its namespace, and reports the `include`
    /// names its providers do not list (AD-089). The first is a refusal (`Accepted`), the second never is.
    async fn resolve(&self, ctx: &SharedContext, accepted: bool) -> Result<Resolution, Error> {
        let (Some(universes), Some(ns)) = (ctx.universes.as_ref(), self.namespace()) else {
            return Ok(Resolution::default());
        };
        // A cache that has not listed the cluster yet holds none of the parents: a chain judged now would be falsely broken.
        if universes.wait_until_ready().await.is_err() {
            return Err(Error::Malformed(
                "the cache of the universes stopped before it listed the cluster",
            ));
        }
        let same: BTreeMap<String, ToolUniverse> = universes
            .state()
            .iter()
            .filter(|u| u.namespace().as_deref() == Some(ns.as_str()))
            .map(|u| (u.name_any(), ToolUniverse::clone(u)))
            .collect();
        let flat = match check_chain(self, &same) {
            Ok(flat) => flat,
            Err(why) => {
                let name = self.name_any();
                let hint = if matches!(why, UniverseIssue::NotFound { .. }) {
                    "; a parent is looked for in the namespace of the universe only"
                } else {
                    ""
                };
                return Ok(Resolution {
                    chain: vec![ConfigIssue {
                        field: format!("ToolUniverse {name} spec.extends"),
                        message: format!("{why}{hint}"),
                    }],
                    unknown: None,
                });
            }
        };
        if !accepted {
            return Ok(Resolution::default());
        }
        let api: Api<ToolProvider> = Api::namespaced(ctx.client.clone(), &ns);
        let mut providers = BTreeMap::new();
        for name in flat
            .tools
            .mcp_servers
            .values()
            .filter_map(|s| s.provider_ref.as_ref())
            .map(|r| r.name.clone())
            .filter(|n| aap_domain::is_dns_subdomain(n))
        {
            match read_referent(&api, &name).await? {
                Referent::Found(found) => {
                    providers.insert(name, found);
                }
                Referent::Absent => {}
                Referent::KindNotInstalled => break,
            }
        }
        Ok(Resolution {
            chain: Vec::new(),
            unknown: Some(unknown_includes(&flat, &providers)),
        })
    }
    fn woken_by_universe(
        universe: &ToolUniverse,
        universes: &Store<ToolUniverse>,
    ) -> Vec<ObjectRef<Self>> {
        let Some(ns) = universe.namespace() else {
            return Vec::new();
        };
        universes_above(universes, &ns, &universe.name_any())
            .into_iter()
            .map(|name| ObjectRef::new(&name).within(&ns))
            .collect()
    }
    fn woken_by_provider(
        provider: &ToolProvider,
        universes: &Store<ToolUniverse>,
    ) -> Vec<ObjectRef<Self>> {
        let Some(ns) = provider.namespace() else {
            return Vec::new();
        };
        universes_using_provider(universes, &ns, &provider.name_any())
            .into_iter()
            .map(|name| ObjectRef::new(&name).within(&ns))
            .collect()
    }
}
