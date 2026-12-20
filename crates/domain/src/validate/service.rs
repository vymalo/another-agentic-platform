//! The `AgentService` rules.

use aap_api::{AgentConfig, AgentService, Topology};

use super::adam::check_a2a_server;
use super::{Issues, MAX_NAME, MAX_RELEASE_NAME, name_issue, secret_ref};
use crate::externals::Externals;
use crate::refs::find;
use crate::syntax::{is_dns_label, is_size, parse_http_url, shown_url};
use crate::{convert, plan};

/// Why a service with release channels needs a shorter name than one without.
pub(crate) fn release_name_message(name: &str) -> String {
    format!(
        "{name:?} is {} characters, and a service with spec.release is at most {MAX_RELEASE_NAME}: each revision is the service `<name>-r<n>`, up to {} characters more, and that must fit the {MAX_NAME} of a service name. Shorten the name or drop spec.release",
        name.len(),
        super::REVISION_SUFFIX_MAX,
    )
}

pub(super) fn check_service(
    v: &mut Issues,
    svc: &AgentService,
    cfg: &AgentConfig,
    externals: &Externals,
) {
    let me = "AgentService";
    let name = svc.metadata.name.as_deref().unwrap_or_default();
    if !is_dns_label(name) || name.len() > MAX_NAME {
        v.add(
            format!("{me} metadata.name"),
            format!("{name:?} is not a DNS label of at most {MAX_NAME} characters: the operator derives `<name>-front`, `<name>-agent-<hash>` and `<name>-db-app` from it"),
        );
    }
    if svc.spec.release.is_some() && name.len() > MAX_RELEASE_NAME {
        v.add(format!("{me} metadata.name"), release_name_message(name));
    }
    if let Some(owner) = &svc.spec.owner
        && !aap_api::is_owner_name(owner)
    {
        v.add(
            format!("{me} spec.owner"),
            "is not 1 to 63 characters of lower-case letters, digits, `-` and `_`, starting with a letter or a digit",
        );
    }
    if let Some(authorization) = &svc.spec.authorization {
        let at = format!("{me} spec.authorization.policyRef");
        let policy = &authorization.policy_ref.name;
        if svc.spec.access.audience.is_some() {
            v.add(
                &at,
                "authorization.policyRef is exclusive with access.audience",
            );
        } else if policy.trim().is_empty() {
            v.add(format!("{at}.name"), "the name is empty");
        } else if let Some(issue) = name_issue(format!("{at}.name"), policy) {
            v.0.push(issue);
        } else if let Err(message) = find(
            &externals.access_policies,
            "AccessPolicy",
            &externals.kinds_not_installed,
            policy,
            svc.metadata.namespace.as_deref(),
            |p| &p.metadata,
            "set spec.access.audience inline",
        ) {
            v.add(&at, message);
        }
    }
    let ns = svc.metadata.namespace.as_deref().unwrap_or_default();
    if ns.is_empty() {
        v.add(
            format!("{me} metadata.namespace"),
            "the object has no namespace",
        );
    }
    if svc.spec.config_ref.name != cfg.metadata.name.clone().unwrap_or_default() {
        v.add(
            format!("{me} spec.configRef.name"),
            format!(
                "names {:?}, and the AgentConfig given is {:?}",
                svc.spec.config_ref.name,
                cfg.metadata.name.clone().unwrap_or_default()
            ),
        );
    }
    if let (Some(a), Some(b)) = (&svc.metadata.namespace, &cfg.metadata.namespace)
        && a != b
    {
        v.add(
            format!("{me} spec.configRef"),
            format!("the AgentConfig is in namespace {b:?}, the service in {a:?}: a reference is to the same namespace"),
        );
    }

    let a2a = &svc.spec.interfaces.a2a;
    if !a2a.enabled {
        v.add(
            format!("{me} spec.interfaces.a2a.enabled"),
            "false: v0 serves A2A and nothing else, so a service with A2A off is not served at all (an adam agent would also fail closed without a token, exit 78)",
        );
    }
    match &a2a.bearer_tokens_secret_ref {
        Some(r) => secret_ref(v, &format!("{me} spec.interfaces.a2a.bearerTokensSecretRef"), r),
        // The platform's registry contract is that a listed agent accepts the orchestrator's token
        // (`AGENT_REGISTRY_AGENT_TOKEN`), which the operator passes to either harness as A2A_BEARER_TOKENS.
        None => v.add(
            format!("{me} spec.interfaces.a2a.bearerTokensSecretRef"),
            "no token, no server: a listed agent accepts the orchestrator's token, so the Secret key that holds A2A_BEARER_TOKENS is required",
        ),
    }
    if let Some(url) = a2a.public_url.as_deref().filter(|u| !u.is_empty())
        && let Err(why) = parse_http_url(url, false)
    {
        v.add(
            format!("{me} spec.interfaces.a2a.publicUrl"),
            format!("{:?}: {why}", shown_url(url)),
        );
    }
    check_a2a_server(v, a2a, plan::a2a(cfg).is_some());
    if svc.spec.interfaces.responses.enabled || svc.spec.interfaces.mcp.enabled {
        v.add(
            format!("{me} spec.interfaces"),
            "responses and mcp cannot be enabled: v0 serves A2A only",
        );
    }

    let scaling = &svc.spec.scaling;
    if scaling.workers < 1 {
        v.add(format!("{me} spec.scaling.workers"), "at least one worker");
    }
    if scaling.front.is_some() && scaling.topology != Topology::Split {
        v.add(
            format!("{me} spec.scaling.front"),
            "only allowed with topology: split",
        );
    }
    if scaling.front.as_ref().is_some_and(|f| f.replicas < 1) {
        v.add(
            format!("{me} spec.scaling.front.replicas"),
            "at least one replica",
        );
    }
    // A bring-your-own A2A image is one server (AD-054): a front and workers is adam's topology.
    if plan::a2a(cfg).is_some() && scaling.topology != Topology::Combined {
        v.add(
            format!("{me} spec.scaling.topology"),
            "an a2a image is one server: only topology combined is built for it",
        );
    }
    // The chart's rule: more than one worker needs a placement, or a run that lands on a worker
    // without its worktree forks into a second pull request. Only the coder has a worktree.
    if plan::is_coder(cfg) && scaling.workers > 1 && plan::placement(cfg).is_empty() {
        v.add(
            format!("{me} spec.scaling.workers"),
            format!(
                "{} workers need AgentConfig spec.harness.adam.coder.workspacePlacement (shared, affinity or isolated): runs move between workers at every step, and a run that lands on a worker without its worktree would fork into a second pull request",
                scaling.workers
            ),
        );
    }

    // The chart's rule for run pods: a run pod mounts one claim, and the per-replica claim of one worker cannot serve
    // the runs of the others.
    if plan::run_pods(cfg).is_some()
        && scaling.workers > 1
        && plan::work_volume(cfg).is_some_and(|w| w.source.persistent.per_replica)
    {
        v.add(
            format!("{me} spec.scaling.workers"),
            format!(
                "{} workers with run pods need the work volume to be one ReadWriteMany claim (perReplica: false, with workspacePlacement shared or affinity): a run pod mounts one claim, and the claim of one worker cannot serve the runs of the others",
                scaling.workers
            ),
        );
    }

    let store = &svc.spec.store.postgres;
    match (
        &store.secret_ref,
        &store.cnpg,
        &store.shared,
        &store.cnpg_ref,
    ) {
        (Some(r), None, None, None) => {
            secret_ref(v, &format!("{me} spec.store.postgres.secretRef"), r)
        }
        (None, None, Some(_), None) => {}
        (None, None, None, Some(r)) => {
            if r.cluster.is_empty() {
                v.add(
                    format!("{me} spec.store.postgres.cnpgRef.cluster"),
                    "a cluster name",
                );
            }
            if r.database.as_ref().is_some_and(String::is_empty) {
                v.add(
                    format!("{me} spec.store.postgres.cnpgRef.database"),
                    "a database name, or none",
                );
            }
            if r.database.is_some() != r.secret_ref.is_some() {
                v.add(
                    format!("{me} spec.store.postgres.cnpgRef"),
                    "secretRef is required with database, and only then",
                );
            }
            if let Some(s) = &r.secret_ref {
                secret_ref(v, &format!("{me} spec.store.postgres.cnpgRef.secretRef"), s);
            }
        }
        (None, Some(c), None, None) => {
            if c.instances < 1 {
                v.add(
                    format!("{me} spec.store.postgres.cnpg.instances"),
                    "at least one instance",
                );
            }
            if !is_size(&c.storage.size.0) {
                v.add(
                    format!("{me} spec.store.postgres.cnpg.storage.size"),
                    format!("{:?} is not a size such as 5Gi", c.storage.size.0),
                );
            }
            if let Some(w) = &c.wal_storage
                && !is_size(&w.size.0)
            {
                v.add(
                    format!("{me} spec.store.postgres.cnpg.walStorage.size"),
                    format!("{:?} is not a size such as 5Gi", w.size.0),
                );
            }
            if let Some(pg) = &c.postgresql {
                for key in pg.parameters.keys() {
                    if !aap_api::CNPG_PARAMETERS.contains(&key.as_str()) {
                        v.add(
                            format!("{me} spec.store.postgres.cnpg.postgresql.parameters"),
                            format!(
                                "{key:?} is not allowed; the parameters are {}",
                                aap_api::CNPG_PARAMETERS.join(", ")
                            ),
                        );
                    }
                }
            }
        }
        _ => v.add(
            format!("{me} spec.store.postgres"),
            "exactly one of secretRef, cnpg, shared and cnpgRef",
        ),
    }

    let (_, problems) = convert::peers(&svc.spec.access.allow_from);
    for (field, message) in problems {
        v.add(format!("{me} {field}"), message);
    }
}
