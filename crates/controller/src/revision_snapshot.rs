//! The `AgentRevision` writer (AD-088): one immutable snapshot for each revision of a released service.
//!
//! After a pass has numbered the revisions of a service that has `spec.release`, [`sync`] makes the objects that record them:
//!
//! 1. **Create, never patch.** A live revision with no object gets one, made from the plan (`LiveRevision::snapshot`). An object
//!    that exists already is left as it is, whatever it says: the spec is immutable, and the first writer wins.
//! 2. **Retention.** The newest `revisions.keep` objects stay, and so does every revision a channel names, one that is live and
//!    one that is `Draining` (it still serves open runs). The rest are deleted.
//! 3. **`Reproducible`.** For each object, the recorded config is resolved again with what the operator knows now; the condition
//!    says whether the digest is still the recorded one. `False` is a fact, never a refusal.
//!
//! The pass is best effort: a snapshot is a record, so an API error or a cluster that does not serve the kind (an older CRDs chart)
//! is a warning, and the service is not blocked.

use std::collections::{BTreeMap, BTreeSet};

use aap_api::{
    AgentRevision, AgentRevisionStatus, AgentService, RevisionPhase, RevisionStatus,
    condition_type, reason,
};
use aap_domain::{Externals, ReleasePlan, Reproduced, reproduces};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{Condition, Time};
use kube::api::{DeleteParams, Patch, PatchParams, PostParams};
use kube::{Api, Resource, ResourceExt};
use serde_json::json;

use crate::context::{Context, FIELD_MANAGER};

/// The names to delete: of `existing` (name and number), all but the newest `keep` and those in `protected`.
pub(crate) fn names_to_delete(
    existing: &[(String, u32)],
    keep: usize,
    protected: &BTreeSet<String>,
) -> Vec<String> {
    let mut by_number: Vec<&(String, u32)> = existing.iter().collect();
    by_number.sort_by_key(|(name, number)| (std::cmp::Reverse(*number), name.clone()));
    by_number
        .into_iter()
        .skip(keep)
        .filter(|(name, _)| !protected.contains(name))
        .map(|(name, _)| name.clone())
        .collect()
}

/// The revisions that must not be deleted whatever their age: the live ones, the ones a channel names, the ones a channel's
/// `revisionRef` pins in the service's spec, and the draining ones.
///
/// The pins come from the spec, not from the plan: a pinned record whose digest no longer reproduces is served under a new
/// number, so the plan names that number while the channel still names the record (`pinned`).
pub(crate) fn protected(
    plan: &ReleasePlan,
    revisions: &[RevisionStatus],
    channels: &BTreeMap<String, String>,
    pinned: &BTreeSet<String>,
) -> BTreeSet<String> {
    plan.live
        .iter()
        .map(|r| r.name.clone())
        .chain(channels.values().cloned())
        .chain(pinned.iter().cloned())
        .chain(
            revisions
                .iter()
                .filter(|r| r.phase == RevisionPhase::Draining)
                .map(|r| r.name.clone()),
        )
        .collect()
}

/// The `AgentRevision`s the service's channels pin by `revisionRef`.
pub(crate) fn pinned_by(svc: &AgentService) -> BTreeSet<String> {
    svc.spec
        .release
        .iter()
        .flat_map(|r| r.channels.values())
        .filter_map(|t| t.revision_ref.as_ref().map(|r| r.name.clone()))
        .collect()
}

/// The `Reproducible` condition for what [`reproduces`] said. `previous` is the one the object had: a condition whose status did not
/// change keeps its transition time.
pub(crate) fn condition_of(
    said: &Reproduced,
    recorded: &str,
    previous: Option<&Condition>,
    generation: Option<i64>,
    now: &Time,
) -> Condition {
    let (status, why, message) = match said {
        Reproduced::Same => (
            "True",
            reason::REPRODUCED,
            "resolving the recorded config now gives the recorded digest".to_owned(),
        ),
        Reproduced::Differs { now } => (
            "False",
            reason::DIGEST_DIFFERS,
            format!(
                "resolving the recorded config now gives {now}, not the recorded {recorded}: the service or the deployment's own settings changed since the revision was made, so a rebuild runs the recorded config under them"
            ),
        ),
        Reproduced::NotResolvable(why) => (
            "False",
            reason::NOT_RESOLVABLE,
            format!("the recorded config does not resolve now: {why}"),
        ),
    };
    let since = previous
        .filter(|c| c.status == status)
        .map_or_else(|| now.clone(), |c| c.last_transition_time.clone());
    Condition {
        type_: condition_type::REPRODUCIBLE.to_owned(),
        status: status.to_owned(),
        reason: why.to_owned(),
        message,
        observed_generation: generation,
        last_transition_time: since,
    }
}

/// Whether two conditions say the same thing (the time and the generation of a pass are not what they say).
fn same_words(a: &Condition, b: &Condition) -> bool {
    a.type_ == b.type_ && a.status == b.status && a.reason == b.reason && a.message == b.message
}

/// Make, trim and judge the `AgentRevision`s of one service. Never fails: see the module's words.
pub(crate) async fn sync<R, S>(
    ctx: &Context<R, S>,
    svc: &AgentService,
    ns: &str,
    plan: &ReleasePlan,
    externals: &Externals,
    revisions: &[RevisionStatus],
    channels: &BTreeMap<String, String>,
) {
    let service = svc.name_any();
    let api: Api<AgentRevision> = Api::namespaced(ctx.client.clone(), ns);
    let mut existing: Vec<AgentRevision> = match api.list(&kube::api::ListParams::default()).await {
        Ok(list) => list
            .items
            .into_iter()
            .filter(|r| {
                r.spec.service_ref.name == service
                    && aap_ports::is_revision_of(&service, &r.name_any())
            })
            .collect(),
        Err(e) => {
            tracing::warn!(service = %service, "AgentRevisions could not be listed, no snapshot is made this pass (is the CRDs chart installed?): {e}");
            return;
        }
    };

    // 1. Create what is missing, never patch what is there.
    for live in &plan.live {
        if existing.iter().any(|r| r.name_any() == live.name) {
            continue;
        }
        let Some(snapshot) = &live.snapshot else {
            tracing::warn!(revision = %live.name, "no snapshot could be made of the revision: its config cannot be written down");
            continue;
        };
        let mut object = AgentRevision::new(&live.name, (**snapshot).clone());
        object.metadata.namespace = Some(ns.to_owned());
        object.metadata.owner_references = svc.owner_ref(&()).map(|r| vec![r]);
        match api.create(&PostParams::default(), &object).await {
            Ok(made) => {
                tracing::info!(revision = %live.name, "AgentRevision created");
                existing.push(made);
            }
            Err(kube::Error::Api(status)) if status.code == 409 => {
                // Somebody (an earlier pass of ours that lost its answer) made it first. What is there stays; a different
                // digest is said, and not repaired: the spec is immutable.
                match api.get_opt(&live.name).await {
                    Ok(Some(found)) => {
                        if found.spec.resolved.digest != live.digest {
                            tracing::warn!(revision = %live.name, recorded = %found.spec.resolved.digest, now = %live.digest, "an AgentRevision of this name records another digest: it is left as it is");
                        }
                        existing.push(found);
                    }
                    Ok(None) => {}
                    Err(e) => {
                        tracing::warn!(revision = %live.name, "AgentRevision could not be read: {e}")
                    }
                }
            }
            Err(e) => {
                tracing::warn!(revision = %live.name, "AgentRevision could not be created: {e}")
            }
        }
    }

    // 2. Retention.
    let numbered: Vec<(String, u32)> = existing
        .iter()
        .map(|r| (r.name_any(), r.spec.number))
        .collect();
    let doomed = names_to_delete(
        &numbered,
        ctx.options.revisions_keep,
        &protected(plan, revisions, channels, &pinned_by(svc)),
    );
    for name in &doomed {
        match api.delete(name, &DeleteParams::default()).await {
            Ok(_) => {
                tracing::info!(revision = %name, "AgentRevision deleted: past revisions.keep and named by no channel")
            }
            Err(kube::Error::Api(status)) if status.code == 404 => {}
            Err(e) => tracing::warn!(revision = %name, "AgentRevision could not be deleted: {e}"),
        }
    }
    existing.retain(|r| !doomed.contains(&r.name_any()));

    // 3. `Reproducible`.
    let owner = (ctx.owner)(svc);
    let now = (ctx.clock)();
    for object in &existing {
        let name = object.name_any();
        let said = reproduces(svc, &object.spec, externals, &owner);
        let previous = object.status.as_ref().and_then(|s| {
            s.conditions
                .iter()
                .find(|c| c.type_ == condition_type::REPRODUCIBLE)
        });
        let condition = condition_of(
            &said,
            &object.spec.resolved.digest,
            previous,
            object.meta().generation,
            &now,
        );
        if previous.is_some_and(|p| same_words(p, &condition)) {
            continue;
        }
        let body = json!({
            "apiVersion": AgentRevision::api_version(&()),
            "kind": AgentRevision::kind(&()),
            "metadata": { "name": name },
            "status": AgentRevisionStatus { conditions: vec![condition] },
        });
        if let Err(e) = api
            .patch_status(
                &name,
                &PatchParams::apply(FIELD_MANAGER).force(),
                &Patch::Apply(&body),
            )
            .await
        {
            tracing::warn!(revision = %name, "the Reproducible condition could not be written: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(n: u32) -> (String, u32) {
        (format!("coder-r{n}"), n)
    }

    #[test]
    fn the_newest_stay_and_the_pinned_are_never_deleted() {
        let existing: Vec<_> = (1..=6).map(at).collect();
        let none = BTreeSet::new();
        assert_eq!(
            names_to_delete(&existing, 3, &none),
            ["coder-r3", "coder-r2", "coder-r1"]
        );
        let pinned: BTreeSet<String> = ["coder-r2".to_owned()].into();
        assert_eq!(
            names_to_delete(&existing, 3, &pinned),
            ["coder-r3", "coder-r1"]
        );
        assert!(names_to_delete(&existing, 6, &none).is_empty());
        assert!(names_to_delete(&existing, 20, &none).is_empty());
    }

    #[test]
    fn a_revision_a_channel_pins_is_protected_even_when_the_plan_renumbers_it() {
        let svc: AgentService = serde_yaml::from_str(
            "apiVersion: agents.vymalo.com/v1alpha1
kind: AgentService
metadata: { name: coder, namespace: a }
spec:
  configRef: { name: coder }
  store: { postgres: { secretRef: { name: coder-db, key: uri } } }
  release:
    defaultChannel: stable
    channels:
      stable: { revisionRef: { name: coder-r3 } }
      canary: { configRef: { name: coder } }
",
        )
        .expect("a service");
        let pinned = pinned_by(&svc);
        assert_eq!(pinned, BTreeSet::from(["coder-r3".to_owned()]));
        // The plan serves the drifted record as coder-r7: the channel map names r7, the spec still names r3.
        let plan = ReleasePlan {
            default_channel: "stable".to_owned(),
            live: Vec::new(),
        };
        let channels = BTreeMap::from([("stable".to_owned(), "coder-r7".to_owned())]);
        let keep = protected(&plan, &[], &channels, &pinned);
        assert!(keep.contains("coder-r3") && keep.contains("coder-r7"));
        let existing: Vec<_> = (1..=8).map(at).collect();
        assert!(!names_to_delete(&existing, 1, &keep).contains(&"coder-r3".to_owned()));
    }

    #[test]
    fn keep_zero_deletes_all_but_the_protected() {
        let existing: Vec<_> = (1..=3).map(at).collect();
        let pinned: BTreeSet<String> = ["coder-r3".to_owned()].into();
        assert_eq!(
            names_to_delete(&existing, 0, &pinned),
            ["coder-r2", "coder-r1"]
        );
    }

    #[test]
    fn numbers_sort_as_numbers_not_as_text() {
        let existing = vec![at(9), at(10), at(2)];
        assert_eq!(
            names_to_delete(&existing, 2, &BTreeSet::new()),
            ["coder-r2"]
        );
    }

    #[test]
    fn a_condition_keeps_its_time_while_its_status_holds() {
        let early = Time(k8s_openapi::jiff::Timestamp::UNIX_EPOCH);
        let late = Time(k8s_openapi::jiff::Timestamp::now());
        let first = condition_of(&Reproduced::Same, "sha256:a", None, Some(1), &early);
        assert_eq!(
            (first.status.as_str(), first.reason.as_str()),
            ("True", "Reproduced")
        );
        let again = condition_of(&Reproduced::Same, "sha256:a", Some(&first), Some(1), &late);
        assert_eq!(again.last_transition_time, early);
        let differs = condition_of(
            &Reproduced::Differs {
                now: "sha256:b".to_owned(),
            },
            "sha256:a",
            Some(&first),
            Some(1),
            &late,
        );
        assert_eq!(
            (differs.status.as_str(), differs.reason.as_str()),
            ("False", "DigestDiffers")
        );
        assert_eq!(differs.last_transition_time, late);
        assert!(differs.message.contains("sha256:b") && differs.message.contains("sha256:a"));
        assert!(!same_words(&first, &differs));
    }
}
