//! `resolve_release`: the release channels of a service (AD-059, §10a, slice R2) into the revisions they
//! name.
//!
//! A channel points at an `AgentConfig`, or at an `AgentRevision` snapshot (AD-088), which is rebuilt from its record with no
//! config. This module resolves each pointer with the same [`resolve`] a service
//! without channels goes through, takes the digest of what comes out, and gives each distinct digest the
//! name `<service>-r<n>`. Two channels that resolve to one digest are one revision. A digest the service has
//! run before keeps its number, and a new digest takes the number after the highest the service has used, so a
//! number is never given twice.
//!
//! It is pure, like the rest of the crate: nothing is fetched, the caller hands in the configs the channels
//! name. It writes no status. R3 gives each [`LiveRevision`] its `workload`, the config resolved under the
//! revision's name; the controller applying them is the rest of R3, and R4's drain controller computes
//! `status.revisions` (phase, epochs, open runs).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use aap_api::{AgentConfig, AgentRevisionSpec, AgentService, NameRef, RevisionStatus};
use aap_ports::OwnerHandle;

use crate::resolve::{resolve, resolve_as};
use crate::snapshot::{Cut, resolve_revision_as, snapshot_of};
use crate::validate::{ConfigIssue, MAX_RELEASE_NAME, release_name_message};
use crate::{Externals, ResolvedAgent};

/// The revisions the channels of a service name, and which channel names which.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleasePlan {
    /// `spec.release.defaultChannel`.
    pub default_channel: String,
    /// The live revisions, oldest number first. One per distinct digest of the channels.
    pub live: Vec<LiveRevision>,
}

impl ReleasePlan {
    /// The live revision a channel names, `None` for a name that is no channel.
    #[must_use]
    pub fn revision_of(&self, channel: &str) -> Option<&LiveRevision> {
        self.live
            .iter()
            .find(|r| r.channels.iter().any(|c| c == channel))
    }

    /// The live revision a request that names no channel gets.
    #[must_use]
    pub fn default_revision(&self) -> Option<&LiveRevision> {
        self.revision_of(&self.default_channel)
    }
}

/// One revision a channel points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveRevision {
    /// `<service>-r<n>`.
    pub name: String,
    /// `n`.
    pub number: u32,
    /// `sha256:<hex>`, the digest `resolve` gave the channel's config.
    pub digest: String,
    /// The channels that point at it, by name.
    pub channels: Vec<String>,
    /// What the revision runs, as `resolve` made it for the service's own name: its `digest` is the revision's.
    pub agent: Box<ResolvedAgent>,
    /// The revision's workload (R3): the same config resolved as `<service>-r<n>`, so its pods, files, volumes
    /// and Service are named by the revision and no two revisions share an object. Its `store_id` and `store`
    /// are the service's: every revision reads and writes one run ledger. Its `digest` stamps this revision's
    /// pods and differs from [`digest`](Self::digest), because the names are part of what the pods run.
    pub workload: Box<ResolvedAgent>,
    /// What an `AgentRevision` of this revision records (AD-088): the config of the first channel that names it, its
    /// references read, and the digests. `None` when the references cannot be read, which `resolve` refuses first.
    pub snapshot: Option<Box<aap_api::AgentRevisionSpec>>,
}

/// Why the channels of a service cannot be resolved. The controller reports them as `ConfigResolved: False`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReleaseIssue {
    /// `defaultChannel` is not one of `channels` (the CRD refuses it too; this is the second line).
    DefaultChannelMissing {
        /// The name `defaultChannel` gave.
        channel: String,
    },
    /// A channel points at a config the caller did not hand in.
    ConfigMissing {
        /// The channel.
        channel: String,
        /// The `AgentConfig` it names.
        config: String,
    },
    /// A channel names no config and no revision, or both. The CRD refuses it too; this is the second line.
    TargetNotOne {
        /// The channel.
        channel: String,
    },
    /// A channel pins an `AgentRevision` the caller did not hand in.
    RevisionMissing {
        /// The channel.
        channel: String,
        /// The `AgentRevision` it names.
        revision: String,
    },
    /// A channel pins an `AgentRevision` that is not a snapshot of this service.
    RevisionOfAnother {
        /// The channel.
        channel: String,
        /// The `AgentRevision` it names.
        revision: String,
    },
    /// A channel's config does not resolve. The issues are those of `resolve`.
    Unresolvable {
        /// The channel.
        channel: String,
        /// The issues, in `resolve`'s order.
        issues: Vec<ConfigIssue>,
    },
    /// A previous revision's name is not `<service>-r<n>`: its number cannot be kept, and a number given twice
    /// would name two workloads alike, so the service is blocked instead.
    PreviousNameMalformed {
        /// The name as it was in `status.revisions`.
        name: String,
    },
    /// The service's name leaves no room for `-r<n>`: each revision is resolved as the service `<name>-r<n>`,
    /// which must fit the longest service name, and a revision number can grow to ten digits.
    NameTooLong {
        /// The service's name.
        name: String,
    },
    /// The number after the highest the service has used does not fit.
    NumbersExhausted,
}

impl fmt::Display for ReleaseIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DefaultChannelMissing { channel } => write!(
                f,
                "AgentService spec.release.defaultChannel: `{channel}` is not one of the channels"
            ),
            Self::ConfigMissing { channel, config } => write!(
                f,
                "AgentService spec.release.channels[{channel}].configRef.name: no AgentConfig `{config}`"
            ),
            Self::TargetNotOne { channel } => write!(
                f,
                "AgentService spec.release.channels[{channel}]: name exactly one of configRef and revisionRef"
            ),
            Self::RevisionMissing { channel, revision } => write!(
                f,
                "AgentService spec.release.channels[{channel}].revisionRef.name: no AgentRevision `{revision}`"
            ),
            Self::RevisionOfAnother { channel, revision } => write!(
                f,
                "AgentService spec.release.channels[{channel}].revisionRef.name: `{revision}` is not a revision of this service"
            ),
            Self::Unresolvable { channel, issues } => {
                write!(f, "release channel `{channel}`: ")?;
                for (i, issue) in issues.iter().enumerate() {
                    if i > 0 {
                        f.write_str("; ")?;
                    }
                    write!(f, "{issue}")?;
                }
                Ok(())
            }
            Self::PreviousNameMalformed { name } => write!(
                f,
                "AgentService status.revisions: `{name}` is not `<service>-r<n>`"
            ),
            Self::NameTooLong { name } => write!(
                f,
                "AgentService metadata.name: {}",
                release_name_message(name)
            ),
            Self::NumbersExhausted => {
                f.write_str("AgentService status.revisions: no revision number is left")
            }
        }
    }
}

/// The number in `<service>-r<n>`.
fn number_of(service: &str, name: &str) -> Option<u32> {
    let n = name.strip_prefix(service)?.strip_prefix("-r")?;
    // `r07` and `r+7` are not what the operator writes.
    if n.is_empty() || n.starts_with('0') || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    n.parse().ok()
}

/// Resolve the release channels of `service`.
///
/// `configs` holds the `AgentConfig`s of the service's namespace that the channels name, by name. `previous` is
/// `status.revisions` as it was, which is where numbers are remembered. `Ok(None)`: the service has no
/// `spec.release`, so it has one revision and `resolve` is all it needs.
///
/// # Errors
///
/// Every issue of every channel, in channel order, so one pass tells the whole story. Nothing is planned from
/// a release with an issue: a channel that did not resolve must not leave the others to run alone.
pub fn resolve_release(
    service: &AgentService,
    configs: &BTreeMap<String, AgentConfig>,
    externals: &Externals,
    owner: &OwnerHandle,
    previous: &[RevisionStatus],
) -> Result<Option<ReleasePlan>, Vec<ReleaseIssue>> {
    resolve_release_pinned(
        service,
        configs,
        &BTreeMap::new(),
        externals,
        owner,
        previous,
    )
}

/// [`resolve_release`] for a release whose channels may pin a revision (`revisionRef`).
///
/// `snapshots` holds the `spec` of the `AgentRevision`s the channels name, by object name. A pinned revision is resolved from
/// its record with [`resolve_revision_as`], so no `AgentConfig` is needed and the config it came from may be gone or changed.
///
/// # Errors
///
/// As [`resolve_release`], and a channel that names no revision object, or one of another service.
pub fn resolve_release_pinned(
    service: &AgentService,
    configs: &BTreeMap<String, AgentConfig>,
    snapshots: &BTreeMap<String, AgentRevisionSpec>,
    externals: &Externals,
    owner: &OwnerHandle,
    previous: &[RevisionStatus],
) -> Result<Option<ReleasePlan>, Vec<ReleaseIssue>> {
    let Some(release) = &service.spec.release else {
        return Ok(None);
    };
    let service_name = service.metadata.name.clone().unwrap_or_default();
    let mut issues = Vec::new();
    if service_name.len() > MAX_RELEASE_NAME {
        issues.push(ReleaseIssue::NameTooLong {
            name: service_name.clone(),
        });
    }
    if !release.channels.contains_key(&release.default_channel) {
        issues.push(ReleaseIssue::DefaultChannelMissing {
            channel: release.default_channel.clone(),
        });
    }

    // The numbers the service has used: kept per digest, and the highest, which only goes up.
    let mut kept: BTreeMap<&str, u32> = BTreeMap::new();
    let mut highest = 0_u32;
    for revision in previous {
        match number_of(&service_name, &revision.name) {
            Some(n) => {
                kept.entry(revision.digest.as_str()).or_insert(n);
                highest = highest.max(n);
            }
            None => issues.push(ReleaseIssue::PreviousNameMalformed {
                name: revision.name.clone(),
            }),
        }
    }

    // Each channel, resolved as a service of its own config, or of the snapshot it pins.
    let mut resolved: Vec<(&str, Source<'_>, ResolvedAgent)> = Vec::new();
    for (channel, target) in &release.channels {
        let source = match (&target.config_ref, &target.revision_ref) {
            (Some(config_ref), None) => match configs.get(&config_ref.name) {
                Some(config) => Source::Config(config),
                None => {
                    issues.push(ReleaseIssue::ConfigMissing {
                        channel: channel.clone(),
                        config: config_ref.name.clone(),
                    });
                    continue;
                }
            },
            (None, Some(revision_ref)) => {
                let name = revision_ref.name.as_str();
                if !aap_ports::is_revision_of(&service_name, name) {
                    issues.push(ReleaseIssue::RevisionOfAnother {
                        channel: channel.clone(),
                        revision: name.to_owned(),
                    });
                    continue;
                }
                match snapshots.get(name) {
                    Some(spec) if spec.service_ref.name == service_name => {
                        Source::Snapshot { spec }
                    }
                    Some(_) => {
                        issues.push(ReleaseIssue::RevisionOfAnother {
                            channel: channel.clone(),
                            revision: name.to_owned(),
                        });
                        continue;
                    }
                    None => {
                        issues.push(ReleaseIssue::RevisionMissing {
                            channel: channel.clone(),
                            revision: name.to_owned(),
                        });
                        continue;
                    }
                }
            }
            _ => {
                issues.push(ReleaseIssue::TargetNotOne {
                    channel: channel.clone(),
                });
                continue;
            }
        };
        let found = match source {
            Source::Config(config) => {
                let mut as_service = service.clone();
                as_service.spec.config_ref = NameRef {
                    name: config.metadata.name.clone().unwrap_or_default(),
                };
                as_service.spec.release = None;
                resolve(&as_service, config, externals, owner.clone())
            }
            Source::Snapshot { spec, .. } => {
                resolve_revision_as(service, spec, externals, owner, &service_name)
            }
        };
        match found {
            Ok(agent) => resolved.push((channel.as_str(), source, agent)),
            Err(found) => issues.push(ReleaseIssue::Unresolvable {
                channel: channel.clone(),
                issues: found,
            }),
        }
    }
    if !issues.is_empty() {
        return Err(issues);
    }

    // Group by digest. A digest keeps its number; a new one takes the next, in the order of its first channel's
    // name (channels come in name order), so the same input always gives the same numbers and they follow the
    // channel names, not the digests.
    let mut by_digest: BTreeMap<String, Group<'_>> = BTreeMap::new();
    for (channel, source, agent) in resolved {
        by_digest
            .entry(agent.digest.clone())
            .or_insert_with(|| Group {
                channels: Vec::new(),
                source,
                agent,
            })
            .channels
            .push(channel.to_owned());
    }
    let mut live = Vec::new();
    let mut used: BTreeSet<u32> = BTreeSet::new();
    let mut fresh = Vec::new();
    for (digest, group) in by_digest {
        match kept.get(digest.as_str()) {
            Some(&number) if used.insert(number) => {
                live.push(revision(service, number, digest, group, externals, owner)?);
            }
            _ => fresh.push((digest, group)),
        }
    }
    fresh.sort_by(|a, b| a.1.channels.cmp(&b.1.channels));
    for (digest, group) in fresh {
        highest = highest
            .checked_add(1)
            .ok_or_else(|| vec![ReleaseIssue::NumbersExhausted])?;
        live.push(revision(service, highest, digest, group, externals, owner)?);
    }
    live.sort_by_key(|r| r.number);
    Ok(Some(ReleasePlan {
        default_channel: release.default_channel.clone(),
        live,
    }))
}

/// The channels that resolved to one digest, the config of the first, and what `resolve` made of it.
struct Group<'a> {
    channels: Vec<String>,
    source: Source<'a>,
    agent: ResolvedAgent,
}

/// What a channel's revision is made from.
#[derive(Clone, Copy)]
enum Source<'a> {
    /// An `AgentConfig`, read with its references.
    Config(&'a AgentConfig),
    /// The record of an `AgentRevision`.
    Snapshot { spec: &'a AgentRevisionSpec },
}

/// One revision: the number and the workload resolved under its name.
fn revision(
    service: &AgentService,
    number: u32,
    digest: String,
    group: Group<'_>,
    externals: &Externals,
    owner: &OwnerHandle,
) -> Result<LiveRevision, Vec<ReleaseIssue>> {
    let service_name = service.metadata.name.clone().unwrap_or_default();
    let name = format!("{service_name}-r{number}");
    let mut as_revision = service.clone();
    as_revision.metadata.name = Some(name.clone());
    as_revision.spec.release = None;
    let workload = match group.source {
        Source::Config(config) => {
            as_revision.spec.config_ref = NameRef {
                name: config.metadata.name.clone().unwrap_or_default(),
            };
            resolve_as(
                &as_revision,
                config,
                externals,
                owner.clone(),
                &service_name,
            )
        }
        Source::Snapshot { spec, .. } => {
            resolve_revision_as(&as_revision, spec, externals, owner, &service_name)
        }
    }
    .map_err(|issues| {
        vec![ReleaseIssue::Unresolvable {
            channel: group.channels.first().cloned().unwrap_or_default(),
            issues,
        }]
    })?;
    let snapshot = match group.source {
        Source::Config(config) => snapshot_of(
            &Cut {
                service: &service_name,
                number,
                digest: &digest,
            },
            config,
            externals,
        )
        .ok()
        .map(Box::new),
        // The record is the snapshot already. It is copied under this revision's number and digest only when the service
        // numbers it again (the digest moved), so the writer finds an object to make for the number it got.
        Source::Snapshot { spec, .. } => {
            let mut spec = spec.clone();
            spec.number = number;
            spec.resolved.digest.clone_from(&digest);
            Some(Box::new(spec))
        }
    };
    Ok(LiveRevision {
        name,
        number,
        digest,
        channels: group.channels,
        agent: Box::new(group.agent),
        workload: Box::new(workload),
        snapshot,
    })
}

#[cfg(test)]
mod tests {
    use super::number_of;

    #[test]
    fn a_number_is_read_only_from_the_name_the_operator_writes() {
        assert_eq!(number_of("chat", "chat-r1"), Some(1));
        assert_eq!(number_of("chat", "chat-r47"), Some(47));
        for bad in [
            "chat",
            "chat-r",
            "chat-r0x",
            "chat-r07",
            "chat-r+7",
            "other-r1",
            "chat-r-1",
            "chat-r99999999999",
        ] {
            assert_eq!(number_of("chat", bad), None, "{bad}");
        }
    }
}
