//! The workloads of a service's release channels (AD-059, §10a, slice R3b).
//!
//! `aap_domain::resolve_release` says which revisions are live and gives each one a `workload`, the config
//! resolved as the service `<service>-r<n>`. This module reads what that needs from the API server, and turns
//! the plan into the calls the controller makes: one [`RuntimeProvider::ensure`] per live revision, under the
//! id `<service>-r<n>`. The provider applies them with the same server-side apply as the service's own
//! workload, and owns them by the same owner.
//!
//! **Nothing here deletes a revision's workload while its service lives.** A revision that leaves the live set
//! (its channel moved on) keeps what it has, scaled as it was: retiring it is R4, the drain controller, which
//! alone knows that no run still needs it. The one deletion is the service's own, in
//! [`crate::service`]'s cleanup.

use std::collections::BTreeMap;

use aap_api::{AgentConfig, AgentService, RevisionStatus};
use aap_domain::{ReleaseIssue, ReleasePlan, name_issue, references, resolve_release};
use aap_ports::{RuntimeId, RuntimeSpec};
use kube::{Api, ResourceExt};

use crate::context::Context;
use crate::derive::ConfigOutcome;
use crate::error::Error;
use crate::service::{base_externals, read_referents};

/// What reading the channels of a service found.
pub(crate) enum Release {
    /// The service has no `spec.release`: one workload, the service's own.
    None,
    /// The channels resolved.
    Planned(ReleasePlan),
    /// They did not: the service is blocked like one whose config is invalid.
    Blocked(ConfigOutcome),
}

/// The ids and specs a plan asks the provider to ensure, in revision order. A pure function of the plan, so the
/// decision is tested without a cluster: one entry per live revision, none for a revision that is not live.
///
/// `suspend` is the service's own: a suspended or sleeping service holds every revision at zero.
pub(crate) fn workloads(
    plan: &ReleasePlan,
    namespace: &str,
    suspend: bool,
) -> Vec<(RuntimeId, RuntimeSpec)> {
    plan.live
        .iter()
        .map(|revision| {
            let mut spec = revision.workload.runtime.clone();
            spec.suspend = suspend;
            (RuntimeId::new(namespace, &revision.name), spec)
        })
        .collect()
}

/// The ids to remove when the service is deleted: every revision it has numbered (`status.revisions`) and every one
/// the plan names now. Sorted and without repeats.
pub(crate) fn ids_to_remove(
    namespace: &str,
    previous: &[RevisionStatus],
    plan: Option<&ReleasePlan>,
) -> Vec<RuntimeId> {
    let mut names: Vec<&str> = previous.iter().map(|r| r.name.as_str()).collect();
    if let Some(plan) = plan {
        names.extend(plan.live.iter().map(|r| r.name.as_str()));
    }
    names.sort_unstable();
    names.dedup();
    names
        .into_iter()
        .map(|n| RuntimeId::new(namespace, n))
        .collect()
}

/// Read the configs the channels name and the objects they reference, and resolve the release.
///
/// # Errors
///
/// An API server that could not be reached. What the channels *are* (a config that is missing, one that does not
/// resolve) is a [`Release::Blocked`], not an error.
pub(crate) async fn read_release<R, S>(
    svc: &AgentService,
    ctx: &Context<R, S>,
) -> Result<Release, Error> {
    let Some(release) = &svc.spec.release else {
        return Ok(Release::None);
    };
    let ns = svc
        .namespace()
        .ok_or(Error::Malformed("an AgentService has no namespace"))?;
    let api: Api<AgentConfig> = Api::namespaced(ctx.client.clone(), &ns);
    let mut configs: BTreeMap<String, AgentConfig> = BTreeMap::new();
    let mut externals = base_externals(ctx);
    let mut missing: Vec<String> = Vec::new();
    for (channel, target) in &release.channels {
        let wanted = &target.config_ref.name;
        let field = format!("AgentService spec.release.channels[{channel}].configRef.name");
        // The name goes into the path of a request: one that is not an object's name is never sent.
        if wanted.trim().is_empty() {
            return Ok(Release::Blocked(ConfigOutcome::Invalid {
                message: format!("{field}: the name is empty"),
            }));
        }
        if let Some(issue) = name_issue(&field, wanted) {
            return Ok(Release::Blocked(ConfigOutcome::Invalid {
                message: issue.to_string(),
            }));
        }
        if configs.contains_key(wanted) {
            continue;
        }
        let Some(config) = api.get_opt(wanted).await? else {
            missing.push(format!("{field}: no AgentConfig `{wanted}`"));
            continue;
        };
        read_referents(&config, &ns, ctx, &mut externals).await?;
        configs.insert(wanted.clone(), config);
    }
    if !missing.is_empty() {
        // An object a person or a tool applies in its own request: look again soon.
        return Ok(Release::Blocked(ConfigOutcome::ReferentMissing {
            message: missing.join("; "),
        }));
    }
    let previous = svc.status.as_ref().map(|s| s.revisions.as_slice());
    match resolve_release(
        svc,
        &configs,
        &externals,
        &(ctx.owner)(svc),
        previous.unwrap_or_default(),
    ) {
        Ok(Some(plan)) => Ok(Release::Planned(plan)),
        Ok(None) => Ok(Release::None),
        Err(issues) => {
            let message = issues
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ");
            let referent_missing = issues.iter().any(|i| match i {
                ReleaseIssue::Unresolvable { channel, .. } => release
                    .channels
                    .get(channel)
                    .and_then(|t| configs.get(&t.config_ref.name))
                    .is_some_and(|c| {
                        let wanted = references(c);
                        wanted
                            .model_endpoint
                            .as_ref()
                            .is_some_and(|n| !externals.model_endpoints.contains_key(n))
                            || wanted
                                .tool_providers
                                .iter()
                                .any(|n| !externals.tool_providers.contains_key(n))
                    }),
                _ => false,
            });
            Ok(Release::Blocked(if referent_missing {
                ConfigOutcome::ReferentMissing { message }
            } else {
                ConfigOutcome::Invalid { message }
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aap_api::{Epochs, RevisionPhase};
    use aap_domain::Externals;
    use aap_ports::OwnerHandle;

    /// The plan of `examples/release.yaml`.
    fn plan(previous: &[RevisionStatus]) -> ReleasePlan {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/release.yaml");
        let text = std::fs::read_to_string(path).unwrap();
        let mut service: Option<AgentService> = None;
        let mut configs = BTreeMap::new();
        for doc in serde_yaml::Deserializer::from_str(&text) {
            let value: serde_json::Value = serde::Deserialize::deserialize(doc).unwrap();
            match value["kind"].as_str() {
                Some("AgentService") => service = serde_json::from_value(value).ok(),
                _ => {
                    let c: AgentConfig = serde_json::from_value(value).unwrap();
                    configs.insert(c.name_any(), c);
                }
            }
        }
        resolve_release(
            &service.unwrap(),
            &configs,
            &Externals::default(),
            &OwnerHandle::new("owner"),
            previous,
        )
        .unwrap()
        .unwrap()
    }

    fn was(name: &str) -> RevisionStatus {
        RevisionStatus {
            name: name.to_owned(),
            digest: format!("sha256:{name}"),
            epochs: Epochs { min: 1, max: 1 },
            phase: RevisionPhase::Draining,
            ready_replicas: 0,
            open_runs: BTreeMap::new(),
        }
    }

    #[test]
    fn one_workload_is_asked_for_per_live_revision_under_its_own_id() {
        let plan = plan(&[]);
        let asked = workloads(&plan, "team", false);
        let names: Vec<_> = asked.iter().map(|(id, _)| id.name().to_owned()).collect();
        assert_eq!(names, ["chat-r1", "chat-r2"]);
        for ((id, spec), revision) in asked.iter().zip(&plan.live) {
            assert_eq!(id.scope(), "team");
            assert_eq!(
                spec.digest, revision.workload.digest,
                "the revision's own digest"
            );
            assert_ne!(spec.digest, revision.digest);
        }
    }

    #[test]
    fn a_revision_that_is_not_live_is_not_asked_for() {
        // r3 was numbered before and its digest is no channel's any more: the plan has two revisions and the
        // decision names two. Nothing says "delete r3" here.
        let plan = plan(&[was("chat-r3")]);
        let names: Vec<_> = workloads(&plan, "team", false)
            .iter()
            .map(|(id, _)| id.name().to_owned())
            .collect();
        assert_eq!(names, ["chat-r4", "chat-r5"], "numbers are never reused");
    }

    #[test]
    fn suspend_is_the_services_for_every_revision() {
        let plan = plan(&[]);
        assert!(
            workloads(&plan, "team", true)
                .iter()
                .all(|(_, s)| s.suspend)
        );
        assert!(
            workloads(&plan, "team", false)
                .iter()
                .all(|(_, s)| !s.suspend)
        );
    }

    #[test]
    fn a_deleted_service_removes_every_revision_it_numbered_and_every_live_one_once() {
        let plan = plan(&[was("chat-r1"), was("chat-r9")]);
        let ids = ids_to_remove("team", &[was("chat-r1"), was("chat-r9")], Some(&plan));
        let names: Vec<_> = ids.iter().map(|i| i.name().to_owned()).collect();
        assert_eq!(names, ["chat-r1", "chat-r10", "chat-r11", "chat-r9"]);
        assert!(ids_to_remove("team", &[], None).is_empty());
    }
}
