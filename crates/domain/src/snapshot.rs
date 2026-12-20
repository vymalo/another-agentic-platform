//! The snapshot of a revision (AD-088): what an `AgentRevision` records, and the question whether it can be rebuilt.
//!
//! Both are pure, like the rest of the crate. [`snapshot_of`] reads the references of the config a channel named, the way
//! `resolve` does, and writes the result down with the digest the revision has. [`reproduces`] resolves a recorded config again
//! under the objects and settings of now, and says whether the digest is still the recorded one.

use aap_api::{
    AgentConfig, AgentRevisionSpec, AgentService, NameRef, RevisionHarness, RevisionResolved,
    RevisionSource,
};
use aap_ports::OwnerHandle;
use serde::Serialize;

use crate::digest::digest_json;
use crate::externals::Externals;
use crate::refs::{Materialized, Origins, ProviderOrigin, materialize};
use crate::resolve::{ResolvedAgent, resolve_read};
use crate::validate::ConfigIssue;

/// What the snapshot of a revision needs besides the config.
pub(crate) struct Cut<'a> {
    /// The service's name.
    pub service: &'a str,
    /// The revision's number.
    pub number: u32,
    /// The revision's digest, as `resolve` gave it.
    pub digest: &'a str,
}

/// The `spec` of the `AgentRevision` of `config`, read with `externals`.
///
/// # Errors
///
/// The references of the config cannot be read. `resolve` refuses such a config first, so a revision that exists never gets here.
pub(crate) fn snapshot_of(
    cut: &Cut<'_>,
    config: &AgentConfig,
    externals: &Externals,
) -> Result<AgentRevisionSpec, Vec<ConfigIssue>> {
    let read = materialize(config, externals);
    if !read.issues.is_empty() {
        return Err(read.issues);
    }
    let spec = &read.config.spec;
    let image = crate::plan::a2a(&read.config)
        .map(|a| a.image.reference.clone())
        .or_else(|| spec.environment.image.as_ref().map(|i| i.reference.clone()));
    let value = serde_json::to_value(spec).map_err(|e| {
        vec![ConfigIssue {
            field: "AgentConfig spec".to_owned(),
            message: format!("the config cannot be written down: {e}"),
        }]
    })?;
    Ok(AgentRevisionSpec {
        service_ref: NameRef {
            name: cut.service.to_owned(),
        },
        number: cut.number,
        source: RevisionSource {
            config_ref: NameRef {
                name: config.metadata.name.clone().unwrap_or_default(),
            },
            generation: config.metadata.generation,
        },
        resolved: RevisionResolved {
            digest: cut.digest.to_owned(),
            harness: RevisionHarness {
                kind: spec.harness.kind,
                binary: spec.harness.adam.as_ref().map(|a| a.binary),
            },
            image,
            model_profiles: crate::resolve::model_profiles(&read.config, &read.origins, externals),
            provider_tools: read
                .origins
                .servers
                .iter()
                .filter(|(_, o)| !o.tools.is_empty())
                .map(|(id, o)| (id.clone(), o.tools.clone()))
                .collect(),
            environment_digest: part(&spec.environment),
            tools_digest: part(&spec.tools),
            security_digest: part(&spec.security),
        },
        config: value,
    })
}

/// `sha256:<hex>` of one part of the config, canonically written.
fn part<T: Serialize>(part: &T) -> String {
    digest_json(&serde_json::to_value(part).unwrap_or(serde_json::Value::Null))
}

/// Whether a recorded revision can be rebuilt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reproduced {
    /// The recorded config resolves to the recorded digest.
    Same,
    /// It resolves, to another digest: what the deployment adds to a config (the run pod classes, say) changed since.
    Differs {
        /// The digest it resolves to now.
        now: String,
    },
    /// It does not resolve now, or it is not the spec of an `AgentConfig`. The message says why.
    NotResolvable(String),
}

/// Resolve the config a revision recorded, as the service that cut it, under the objects and settings of now.
///
/// This is what rebuilding a revision from its snapshot is: the recorded config is read as it is (its references were read when
/// the revision was made, and what they gave travels beside it), so no referent is needed.
///
/// # Errors
///
/// The recorded config is not an `AgentConfig` spec, or it does not resolve now.
pub fn resolve_revision(
    service: &AgentService,
    revision: &AgentRevisionSpec,
    externals: &Externals,
    owner: &OwnerHandle,
) -> Result<ResolvedAgent, Vec<ConfigIssue>> {
    let store_name = service.metadata.name.clone().unwrap_or_default();
    resolve_revision_as(service, revision, externals, owner, &store_name)
}

/// [`resolve_revision`] for `service` under its own name, which may be a revision's (`<service>-r<n>`): `store_name` is the
/// service whose run ledger the workload reads and writes. A release channel that pins a revision resolves it this way.
pub(crate) fn resolve_revision_as(
    service: &AgentService,
    revision: &AgentRevisionSpec,
    externals: &Externals,
    owner: &OwnerHandle,
    store_name: &str,
) -> Result<ResolvedAgent, Vec<ConfigIssue>> {
    let spec = revision.config_spec().map_err(|e| {
        vec![ConfigIssue {
            field: "AgentRevision spec.config".to_owned(),
            message: format!("it is not an AgentConfig spec: {e}"),
        }]
    })?;
    let mut config = AgentConfig::new(&revision.source.config_ref.name, spec);
    config
        .metadata
        .namespace
        .clone_from(&service.metadata.namespace);
    let mut as_service = service.clone();
    as_service.spec.config_ref = NameRef {
        name: revision.source.config_ref.name.clone(),
    };
    as_service.spec.release = None;
    // The references are read already; what they gave beside the config is put back where `resolve` looks for it.
    let read = Materialized {
        config,
        origins: Origins {
            endpoint: None,
            servers: revision
                .resolved
                .provider_tools
                .iter()
                .map(|(id, tools)| {
                    (
                        id.clone(),
                        ProviderOrigin {
                            provider: String::new(),
                            tools: tools.clone(),
                            when_is_providers: false,
                        },
                    )
                })
                .collect(),
            recorded_profiles: revision.resolved.model_profiles.clone(),
            ..Origins::default()
        },
        issues: Vec::new(),
    };
    resolve_read(&as_service, &read, externals, owner.clone(), store_name)
}

/// Resolve the config a revision recorded again and compare the digest ([`resolve_revision`]).
///
/// Nothing is applied and nothing is refused: a config that does not resolve now is a fact about the revision, not a reason to
/// stop.
#[must_use]
pub fn reproduces(
    service: &AgentService,
    revision: &AgentRevisionSpec,
    externals: &Externals,
    owner: &OwnerHandle,
) -> Reproduced {
    match resolve_revision(service, revision, externals, owner) {
        Ok(agent) if agent.digest == revision.resolved.digest => Reproduced::Same,
        Ok(agent) => Reproduced::Differs { now: agent.digest },
        Err(issues) => Reproduced::NotResolvable(
            issues
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; "),
        ),
    }
}
