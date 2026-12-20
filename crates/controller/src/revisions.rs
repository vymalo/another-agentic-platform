//! The workloads of a service's release channels (AD-059, §10a, slice R3b).
//!
//! `aap_domain::resolve_release` says which revisions are live and gives each one a `workload`, the config
//! resolved as the service `<service>-r<n>`. This module reads what that needs from the API server, and turns
//! the plan into the calls the controller makes: one [`RuntimeProvider::ensure`] per live revision, under the
//! id `<service>-r<n>`. The provider applies them with the same server-side apply, and owns them by the same owner.
//! A released service has no workload of its own: the default channel's revision is its workload and fronts its name.
//!
//! **A revision's workload is deleted in two cases only.** The service is deleted ([`crate::service`]'s cleanup), or
//! [`retire_drained`] (R4b, the drain controller) got a positive "drained" from the activity port for a `Draining`
//! revision. A revision that leaves the live set keeps what it has, scaled as it was, until then. No answer, an
//! error, or open runs all keep it.

use std::collections::BTreeMap;

use aap_api::RevisionPhase;
use aap_api::{AgentConfig, AgentRevision, AgentRevisionSpec, AgentService, RevisionStatus};
use aap_domain::{ReleaseIssue, ReleasePlan, name_issue, references, resolve_release_pinned};
use aap_ports::{RuntimeId, RuntimeProvider, RuntimeSpec};
use aap_trace::{Step, step};
use kube::{Api, ResourceExt};

use crate::context::Context;
use crate::derive::ConfigOutcome;
use crate::error::Error;
use crate::pass::class_of;
use crate::service::{base_externals, read_referents};

/// What reading the channels of a service found.
pub(crate) enum Release {
    /// The service has no `spec.release`: one workload, the service's own (`<service>`).
    None,
    /// The channels resolved. `held` are the names of the revision workloads the provider already holds for this
    /// service that the plan uses or had to number around.
    Planned {
        /// The live revisions.
        plan: ReleasePlan,
        /// `<service>-r<n>` names of workloads that exist.
        held: Vec<String>,
        /// What the plan was resolved with, for the check that a snapshot can be rebuilt (AD-088).
        externals: Box<aap_domain::Externals>,
    },
    /// They did not: the service is blocked like one whose config is invalid.
    Blocked(ConfigOutcome),
}

/// `status.revisions` after a pass (R4a): one entry per revision the service has numbered, newest first. A pure function
/// of what the status held and what the plan names, so a number is remembered once it is given.
///
/// * A live revision is `Current` with the digest the plan gave it. What the status already held for it (its epochs,
///   ready pods, open runs) stays: this pass did not ask the agent, so it does not overwrite what an answer set.
/// * A revision the plan no longer names is kept, `Draining`, as it was. It is never `Retired` here: that is
///   [`retire_drained`], on a positive answer.
/// * A revision already `Retired` stays `Retired`.
/// * `epochs` and `openRuns` are not written (R4b, Q75.2): per-revision activity is a record, not status (AD-016). An
///   old value is cleared; the CRD fields stay for one release.
pub(crate) fn status_after(previous: &[RevisionStatus], plan: &ReleasePlan) -> Vec<RevisionStatus> {
    let mut out: Vec<RevisionStatus> = previous
        .iter()
        .filter(|p| !plan.live.iter().any(|l| l.name == p.name))
        .cloned()
        .map(|mut p| {
            clear_deprecated(&mut p);
            if p.phase == RevisionPhase::Current {
                p.phase = RevisionPhase::Draining;
            }
            p
        })
        .collect();
    for live in &plan.live {
        let mut entry = previous
            .iter()
            .find(|p| p.name == live.name)
            .cloned()
            .unwrap_or_else(|| RevisionStatus {
                name: live.name.clone(),
                digest: live.digest.clone(),
                epochs: None,
                phase: RevisionPhase::Current,
                ready_replicas: 0,
                open_runs: BTreeMap::new(),
            });
        clear_deprecated(&mut entry);
        entry.digest.clone_from(&live.digest);
        entry.phase = RevisionPhase::Current;
        out.push(entry);
    }
    // Newest first: by the number in the name, which `resolve_release` only ever raises.
    out.sort_by_key(|r| std::cmp::Reverse(number_of(&r.name)));
    out
}

/// Write the ready pods of each live revision that the pass ensured (`ready` is by revision name). A revision the pass did not
/// ensure keeps what it had.
pub(crate) fn write_ready(
    revisions: &mut [RevisionStatus],
    plan: &ReleasePlan,
    ready: &BTreeMap<String, u32>,
) {
    for revision in revisions.iter_mut() {
        if plan.live.iter().any(|l| l.name == revision.name)
            && let Some(n) = ready.get(&revision.name)
        {
            revision.ready_replicas = i32::try_from(*n).unwrap_or(i32::MAX);
        }
    }
}

/// `epochs` and `openRuns` are deprecated (R4b): never written, and an old value is dropped.
fn clear_deprecated(entry: &mut RevisionStatus) {
    entry.epochs = None;
    entry.open_runs.clear();
}

/// The drain controller (R4b): move each `Draining` revision of `revisions` to `Retired` and delete its workload, **only**
/// when the activity port says `Drained`. Open runs, no answer and an error keep the revision, as does a failed
/// delete (the pass fails, and the next one asks again). A revision the plan names is never touched. Idempotent: a
/// `Retired` revision is not asked, and a second delete of a workload that is gone is a no-op.
///
/// # Errors
///
/// The runtime provider could not delete a drained revision's workload.
pub(crate) async fn retire_drained<R: RuntimeProvider, S>(
    ctx: &Context<R, S>,
    ns: &str,
    plan: &ReleasePlan,
    revisions: &mut [RevisionStatus],
) -> Result<(), Error> {
    for revision in revisions.iter_mut() {
        if revision.phase != RevisionPhase::Draining
            || plan.live.iter().any(|l| l.name == revision.name)
        {
            continue;
        }
        let id = RuntimeId::new(ns, &revision.name);
        match ctx.revision_activity.drain_of(&id).await {
            Ok(drain) if drain.is_drained() => {
                step(Step::RuntimeDelete, ctx.runtime.delete(&id), class_of).await?;
                revision.phase = RevisionPhase::Retired;
                tracing::info!(revision = %revision.name, "revision drained: workload deleted, retired");
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(revision = %revision.name, "revision activity unavailable, revision kept: {e}");
            }
        }
    }
    Ok(())
}

/// The drain keeps a revision that is `Draining` able to answer: at least one ready replica until it is drained. A
/// revision that left its release keeps the scale of its last apply, and that was zero when the service was asleep or
/// suspended then. A revision at zero refuses the drain controller's question, so it would never drain.
///
/// Only with the drain on ([`Context::with_revision_activity`]). A revision at zero is raised to one replica per workload
/// with [`RuntimeProvider::resume`], which needs no spec. **A person's `suspend` wins**: a suspended service holds every
/// revision at zero, and its draining ones wait for it to resume. For each draining revision the ready replicas it has are
/// written to `status.revisions[].readyReplicas`.
///
/// # Errors
///
/// The runtime provider could not say how a draining revision is, or could not be reached.
pub(crate) async fn keep_draining_up<R: RuntimeProvider, S>(
    ctx: &Context<R, S>,
    ns: &str,
    plan: &ReleasePlan,
    revisions: &mut [RevisionStatus],
    person_suspended: bool,
) -> Result<(), Error> {
    if !ctx.drain {
        return Ok(());
    }
    for revision in revisions.iter_mut() {
        if revision.phase != RevisionPhase::Draining
            || plan.live.iter().any(|l| l.name == revision.name)
        {
            continue;
        }
        let id = RuntimeId::new(ns, &revision.name);
        let mut status = step(Step::RuntimeStatus, ctx.runtime.status(&id), class_of).await?;
        if status.phase == aap_ports::Phase::Suspended && !person_suspended {
            match step(Step::RuntimeEnsure, ctx.runtime.resume(&id), class_of).await {
                Ok(woken) => {
                    tracing::info!(revision = %revision.name, "draining revision was at zero: raised to one replica");
                    status = woken;
                }
                Err(
                    e @ (aap_ports::RuntimeError::NotFound(_)
                    | aap_ports::RuntimeError::Unsupported(_)),
                ) => {
                    tracing::warn!(revision = %revision.name, "draining revision could not be raised, kept as it is: {e}");
                }
                Err(e) => return Err(e.into()),
            }
        }
        revision.ready_replicas = i32::try_from(status.replicas).unwrap_or(i32::MAX);
    }
    Ok(())
}

/// `status.channels` after a pass (R5b): every channel of the plan, to the name of the live revision that serves it. A pure
/// function of the plan, so a channel that moves is rewritten and one that is removed from the spec is dropped.
pub(crate) fn channels_of(plan: &ReleasePlan) -> BTreeMap<String, String> {
    plan.live
        .iter()
        .flat_map(|r| r.channels.iter().map(|c| (c.clone(), r.name.clone())))
        .collect()
}

/// `n` of `<service>-r<n>`; `0` for a name that has none (it sorts last).
fn number_of(name: &str) -> u64 {
    name.rsplit_once("-r")
        .and_then(|(_, n)| n.parse().ok())
        .unwrap_or(0)
}

/// What the service as a whole asks of each workload it runs: the parts of the spec that the sleep and the activator set
/// on the service's workload, and that every revision's workload follows.
#[derive(Clone, Debug, Default)]
pub(crate) struct Overlay {
    /// A suspended or sleeping service holds every revision at zero.
    pub suspend: bool,
    /// Render `<id>-direct`, which the activator forwards to (`Route::Revision`).
    pub direct: bool,
    /// The activator's pods, which each revision's policy admits.
    pub activator: Option<aap_ports::Selector>,
    /// Where the service's public name sends while the agent sleeps: the default revision's front only.
    pub route_to: Option<aap_ports::Selector>,
}

impl Overlay {
    /// What the sleep and the activator set on the service's resolved spec.
    pub(crate) fn of(spec: &RuntimeSpec) -> Self {
        Self {
            suspend: spec.suspend,
            direct: spec.network.direct,
            activator: spec.network.activator.clone(),
            route_to: spec.network.route_to.clone(),
        }
    }
}

/// The ids and specs a plan asks the provider to ensure, in revision order. A pure function of the plan, so the
/// decision is tested without a cluster: one entry per live revision, none for a revision that is not live. A released
/// service has **no workload of its own**: the default channel's revision is its workload, and its spec names `service` as the
/// `front`, so the Service `<service>` reaches its pods (and the activator while the agent sleeps).
pub(crate) fn workloads(
    plan: &ReleasePlan,
    namespace: &str,
    service: &str,
    overlay: &Overlay,
) -> Vec<(RuntimeId, RuntimeSpec)> {
    let default = plan.default_revision().map(|r| r.name.as_str());
    plan.live
        .iter()
        .map(|revision| {
            let mut spec = revision.workload.runtime.clone();
            spec.suspend = overlay.suspend;
            spec.network.direct = overlay.direct;
            spec.network.activator.clone_from(&overlay.activator);
            if default == Some(revision.name.as_str()) {
                spec.network.front = Some(service.to_owned());
                spec.network.route_to.clone_from(&overlay.route_to);
            }
            (RuntimeId::new(namespace, &revision.name), spec)
        })
        .collect()
}

/// The revision that serves the service's name: the one the default channel names. `None` for a service without a release.
pub(crate) fn serving_name(svc: &AgentService) -> Option<String> {
    let release = svc.spec.release.as_ref()?;
    svc.status
        .as_ref()?
        .channels
        .get(&release.default_channel)
        .cloned()
}

/// The ids to remove when the service is deleted: every revision it has numbered (`status.revisions`) and every one
/// the plan names now. Sorted and without repeats.
pub(crate) fn ids_to_remove(
    namespace: &str,
    previous: &[RevisionStatus],
    plan: Option<&ReleasePlan>,
    held: &[String],
) -> Vec<RuntimeId> {
    let mut names: Vec<&str> = previous.iter().map(|r| r.name.as_str()).collect();
    names.extend(held.iter().map(String::as_str));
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

/// The names `<service>-r<n>` the provider holds for this service, without those that belong to another service of
/// the namespace: a service called `chat-r9` is not a revision of `chat`, and neither is a revision of `chat-r9`.
///
/// # Errors
///
/// A provider or an API server that could not be reached.
pub(crate) async fn held_by_this_service<R: RuntimeProvider, S>(
    svc: &AgentService,
    ctx: &Context<R, S>,
    ns: &str,
) -> Result<Vec<String>, Error> {
    let own = svc.name_any();
    let candidates = ctx.runtime.revision_ids(ns, &own).await?;
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let api: Api<AgentService> = Api::namespaced(ctx.client.clone(), ns);
    let others: Vec<String> = api
        .list(&kube::api::ListParams::default())
        .await?
        .items
        .iter()
        .map(ResourceExt::name_any)
        .filter(|n| *n != own)
        .collect();
    Ok(candidates
        .into_iter()
        .map(|id| id.name().to_owned())
        .filter(|name| {
            !others
                .iter()
                .any(|o| o == name || aap_ports::is_revision_of(o, name))
        })
        .collect())
}

/// Read the configs the channels name and the objects they reference, and resolve the release.
///
/// # Errors
///
/// An API server that could not be reached. What the channels *are* (a config that is missing, one that does not
/// resolve) is a [`Release::Blocked`], not an error.
pub(crate) async fn read_release<R: RuntimeProvider, S>(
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
    let revision_api: Api<AgentRevision> = Api::namespaced(ctx.client.clone(), &ns);
    let mut configs: BTreeMap<String, AgentConfig> = BTreeMap::new();
    let mut snapshots: BTreeMap<String, AgentRevisionSpec> = BTreeMap::new();
    let mut externals = base_externals(ctx);
    let mut missing: Vec<String> = Vec::new();
    for (channel, target) in &release.channels {
        let (kind, wanted) = match (&target.config_ref, &target.revision_ref) {
            (Some(c), None) => ("configRef", &c.name),
            (None, Some(r)) => ("revisionRef", &r.name),
            // The CRD refuses it; the plan reports it.
            _ => continue,
        };
        let field = format!("AgentService spec.release.channels[{channel}].{kind}.name");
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
        if target.revision_ref.is_some() {
            if snapshots.contains_key(wanted) {
                continue;
            }
            let Some(revision) = revision_api.get_opt(wanted).await? else {
                missing.push(format!("{field}: no AgentRevision `{wanted}`"));
                continue;
            };
            // The record carries its references; only the service's GitHub App is read, from the config it records.
            if externals.github_app.is_none()
                && let Ok(spec) = revision.spec.config_spec()
            {
                let config = AgentConfig::new(&revision.spec.source.config_ref.name, spec);
                externals.github_app = crate::service::read_github_app(svc, &config, ctx).await?;
            }
            snapshots.insert(wanted.clone(), revision.spec);
            continue;
        }
        if configs.contains_key(wanted) {
            continue;
        }
        let Some(config) = api.get_opt(wanted).await? else {
            missing.push(format!("{field}: no AgentConfig `{wanted}`"));
            continue;
        };
        read_referents(&config, &ns, ctx, &mut externals).await?;
        // One App for the service: every channel that asks for an identity gets the same one.
        if externals.github_app.is_none() {
            externals.github_app = crate::service::read_github_app(svc, &config, ctx).await?;
        }
        configs.insert(wanted.clone(), config);
    }
    if !missing.is_empty() {
        // An object a person or a tool applies in its own request: look again soon.
        return Ok(Release::Blocked(ConfigOutcome::ReferentMissing {
            message: missing.join("; "),
        }));
    }
    // What the provider already holds decides the numbers (R3b). `status.revisions` is R4's, and until it is written
    // a number would be given again to a digest that is not the one running under it: the workload would be
    // replaced in place, and a revision is never overwritten. So a number whose workload runs another digest is
    // taken, and the revision gets one above the highest in use; a workload that runs the digest keeps its number.
    let mut previous: Vec<RevisionStatus> = svc
        .status
        .as_ref()
        .map(|s| s.revisions.clone())
        .unwrap_or_default();
    let mut held: Vec<String> = Vec::new();
    for _ in 0..=MAX_ROUNDS {
        let plan = match resolve_release_pinned(
            svc,
            &configs,
            &snapshots,
            &externals,
            &(ctx.owner)(svc),
            &previous,
        ) {
            Ok(Some(plan)) => plan,
            Ok(None) => return Ok(Release::None),
            Err(issues) => {
                return Ok(Release::Blocked(blocked(
                    release, &configs, &externals, &issues,
                )));
            }
        };
        let mut learned = false;
        for revision in &plan.live {
            let id = RuntimeId::new(&ns, &revision.name);
            let Some(applied) = ctx.runtime.applied_digest(&id).await? else {
                continue;
            };
            if !held.contains(&revision.name) {
                held.push(revision.name.clone());
            }
            if previous.iter().any(|p| p.name == revision.name) {
                continue;
            }
            // The digest is not a real one when another revision holds the number: it matches no digest.
            let digest = if applied == revision.workload.digest {
                revision.digest.clone()
            } else {
                format!("held:{}", revision.name)
            };
            previous.push(RevisionStatus {
                name: revision.name.clone(),
                digest,
                epochs: None,
                phase: RevisionPhase::Current,
                ready_replicas: 0,
                open_runs: BTreeMap::new(),
            });
            learned = true;
        }
        if !learned {
            return Ok(Release::Planned {
                plan,
                held,
                externals: Box::new(externals),
            });
        }
    }
    Ok(Release::Blocked(ConfigOutcome::Invalid {
        message: "AgentService status.revisions: no free revision number was found".to_owned(),
    }))
}

/// How many times the numbers are tried again after a workload shows that one is held. Each round takes at least one
/// number, and a service has at most 8 channels.
const MAX_ROUNDS: usize = 16;

/// A release that does not resolve, as a blocked config.
fn blocked(
    release: &aap_api::Release,
    configs: &BTreeMap<String, AgentConfig>,
    externals: &aap_domain::Externals,
    issues: &[ReleaseIssue],
) -> ConfigOutcome {
    let message = issues
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ");
    let referent_missing = issues.iter().any(|i| match i {
        ReleaseIssue::Unresolvable { channel, .. } => release
            .channels
            .get(channel)
            .and_then(|t| t.config_ref.as_ref())
            .and_then(|r| configs.get(&r.name))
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
    if referent_missing {
        ConfigOutcome::ReferentMissing { message }
    } else {
        ConfigOutcome::Invalid { message }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aap_api::{Epochs, RevisionPhase};
    use aap_domain::{Externals, resolve_release};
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
            epochs: Some(Epochs { min: 1, max: 1 }),
            phase: RevisionPhase::Draining,
            ready_replicas: 0,
            open_runs: BTreeMap::new(),
        }
    }

    #[test]
    fn one_workload_is_asked_for_per_live_revision_under_its_own_id() {
        let plan = plan(&[]);
        let asked = workloads(&plan, "team", "chat", &Overlay::default());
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
        let names: Vec<_> = workloads(&plan, "team", "chat", &Overlay::default())
            .iter()
            .map(|(id, _)| id.name().to_owned())
            .collect();
        assert_eq!(names, ["chat-r4", "chat-r5"], "numbers are never reused");
    }

    #[test]
    fn status_names_each_live_revision_newest_first_and_keeps_the_rest_draining() {
        let before = [was("chat-r1"), was("chat-r9")];
        let plan = plan(&before);
        let out = status_after(&before, &plan);
        let seen: Vec<_> = out.iter().map(|r| (r.name.as_str(), r.phase)).collect();
        assert_eq!(
            seen,
            [
                ("chat-r11", RevisionPhase::Current),
                ("chat-r10", RevisionPhase::Current),
                ("chat-r9", RevisionPhase::Draining),
                ("chat-r1", RevisionPhase::Draining),
            ]
        );
    }

    #[test]
    fn status_keeps_ready_pods_drops_deprecated_fields_and_never_retires_on_its_own() {
        let plan = plan(&[]);
        let mut kept = was("chat-r1");
        kept.digest = plan.live[0].digest.clone();
        kept.ready_replicas = 2;
        kept.open_runs.insert("1".to_owned(), 3);
        let mut gone = was("chat-r5");
        gone.phase = RevisionPhase::Retired;
        let out = status_after(&[kept, gone], &plan);
        let r1 = out.iter().find(|r| r.name == "chat-r1").unwrap();
        assert_eq!(r1.epochs, None, "deprecated: not written");
        assert!(r1.open_runs.is_empty(), "deprecated: not written");
        assert_eq!(r1.ready_replicas, 2);
        assert_eq!(r1.phase, RevisionPhase::Current);
        let r5 = out.iter().find(|r| r.name == "chat-r5").unwrap();
        assert_eq!(r5.phase, RevisionPhase::Retired, "stays as it was");
    }

    #[test]
    fn suspend_is_the_services_for_every_revision() {
        let plan = plan(&[]);
        assert!(
            workloads(
                &plan,
                "team",
                "chat",
                &Overlay {
                    suspend: true,
                    ..Overlay::default()
                }
            )
            .iter()
            .all(|(_, s)| s.suspend)
        );
        assert!(
            workloads(&plan, "team", "chat", &Overlay::default())
                .iter()
                .all(|(_, s)| !s.suspend)
        );
    }

    #[test]
    fn the_default_revision_fronts_the_service_name_and_no_workload_has_the_services_own_id() {
        let plan = plan(&[]);
        let asked = workloads(&plan, "team", "chat", &Overlay::default());
        let default = plan.default_revision().unwrap().name.clone();
        for (id, spec) in &asked {
            assert_ne!(id.name(), "chat", "the service has no workload of its own");
            assert_eq!(
                spec.network.front.as_deref(),
                (id.name() == default).then_some("chat"),
                "{}",
                id.name()
            );
        }
    }

    #[test]
    fn the_sleep_switch_follows_every_revision_and_the_route_only_the_front() {
        let plan = plan(&[]);
        let activator = aap_ports::Selector {
            match_labels: BTreeMap::from([("app".to_owned(), "activator".to_owned())]),
            match_expressions: Vec::new(),
        };
        let overlay = Overlay {
            suspend: true,
            direct: true,
            activator: Some(activator.clone()),
            route_to: Some(activator.clone()),
        };
        let default = plan.default_revision().unwrap().name.clone();
        for (id, spec) in workloads(&plan, "team", "chat", &overlay) {
            assert!(spec.suspend && spec.network.direct, "{}", id.name());
            assert_eq!(spec.network.activator, Some(activator.clone()));
            assert_eq!(
                spec.network.route_to.is_some(),
                id.name() == default,
                "{}: the name goes to the activator, a revision's own Service does not",
                id.name()
            );
        }
    }

    #[test]
    fn a_revision_workload_digest_does_not_move_with_the_front() {
        let plan = plan(&[]);
        let plain = workloads(&plan, "team", "chat", &Overlay::default());
        for ((_, spec), revision) in plain.iter().zip(&plan.live) {
            assert_eq!(spec.digest, revision.workload.digest);
            assert_eq!(aap_domain::spec_digest(spec), revision.workload.digest);
        }
    }

    #[test]
    fn a_deleted_service_removes_every_revision_it_numbered_and_every_live_one_once() {
        let plan = plan(&[was("chat-r1"), was("chat-r9")]);
        let ids = ids_to_remove(
            "team",
            &[was("chat-r1"), was("chat-r9")],
            Some(&plan),
            &["chat-r7".to_owned()],
        );
        let names: Vec<_> = ids.iter().map(|i| i.name().to_owned()).collect();
        assert_eq!(
            names,
            ["chat-r1", "chat-r10", "chat-r11", "chat-r7", "chat-r9"]
        );
        assert!(ids_to_remove("team", &[], None, &[]).is_empty());
    }
}
