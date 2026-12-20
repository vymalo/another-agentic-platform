//! Reading a `SecurityProfile` (AD-023, AD-089): `resolve_security` gives the pod's security numbers and
//! whether images need a digest, and `check_images` applies `images.requireDigest`.
//!
//! Both are pure. The reader of a config's references calls `resolve_security` once `securityRef` exists;
//! until then nothing in `resolve` calls them. A profile that names a config's numbers gives the same
//! [`Security`] as the same numbers written inline, so the pods and the digest do not change.
//!
//! The CRD's rules already refuse a profile that loosens an invariant. `resolve_security` checks them again,
//! because a cluster may hold an object written before the rules, or by a path that skips them: a loosened
//! profile is refused here as well, and never read.

use std::fmt;

use aap_api::{DefaultEgress, Security, SecurityProfile};

/// What a config's security comes to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResolvedSecurity {
    /// The pod's numbers, in the shape of the inline `AgentConfig.spec.security`.
    pub security: Security,
    /// The name of the profile that gave them, absent for the inline form.
    pub profile: Option<String>,
    /// Refuse an image reference with no digest (see [`check_images`]). Always false for the inline form.
    pub require_digest: bool,
}

/// Why a security setting cannot be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecurityIssue {
    /// The config names a profile that is not there.
    NotFound {
        /// The profile's name.
        name: String,
    },
    /// The config sets `security` and names a profile.
    BothForms,
    /// A profile restates an invariant at an unsafe value.
    Loosened {
        /// The profile's name.
        profile: String,
        /// The field, for example `privileged`.
        field: &'static str,
    },
    /// The profile requires a digest and an image has none.
    ImageWithoutDigest {
        /// The profile's name.
        profile: String,
        /// What the image is for, for example `agent`.
        role: String,
        /// The reference.
        image: String,
    },
}

impl fmt::Display for SecurityIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound { name } => write!(
                f,
                "SecurityProfile {name:?} was not found: create it, or name another"
            ),
            Self::BothForms => f.write_str(
                "security and securityRef are both set: use one, because two would leave unclear which wins",
            ),
            Self::Loosened { profile, field } => write!(
                f,
                "SecurityProfile {profile:?} sets {field} to a value the operator never allows: remove the field, or set the safe value"
            ),
            Self::ImageWithoutDigest {
                profile,
                role,
                image,
            } => write!(
                f,
                "SecurityProfile {profile:?} requires an image digest and the {role} image {image:?} has none: pin it as repository:tag@sha256:<64 hex digits>"
            ),
        }
    }
}

impl std::error::Error for SecurityIssue {}

/// The security of one config. `inline` is its `spec.security` when it set one, `named` the profile it names, and
/// `profile` that object when it exists.
///
/// - Neither form: the default numbers (the adam image's user).
/// - `inline` alone: as written.
/// - `named` alone: the profile's four numbers, and its `images.requireDigest`.
///
/// # Errors
///
/// A missing profile, both forms, or a profile that restates an invariant at an unsafe value.
pub fn resolve_security(
    inline: Option<&Security>,
    named: Option<&str>,
    profile: Option<&SecurityProfile>,
) -> Result<ResolvedSecurity, SecurityIssue> {
    match (inline, named) {
        (Some(_), Some(_)) => Err(SecurityIssue::BothForms),
        (Some(security), None) => Ok(ResolvedSecurity {
            security: security.clone(),
            ..ResolvedSecurity::default()
        }),
        (None, None) => Ok(ResolvedSecurity::default()),
        (None, Some(name)) => {
            let profile = profile.ok_or_else(|| SecurityIssue::NotFound {
                name: name.to_owned(),
            })?;
            check_invariants(name, profile)?;
            let spec = &profile.spec;
            Ok(ResolvedSecurity {
                security: Security {
                    run_as_user: spec.run_as_user,
                    run_as_group: spec.run_as_group,
                    fs_group: spec.fs_group,
                    fs_group_change_policy: spec.fs_group_change_policy,
                },
                profile: Some(name.to_owned()),
                require_digest: spec.images.as_ref().is_some_and(|i| i.require_digest),
            })
        }
    }
}

/// Every invariant at its safe value, or the first that is not.
fn check_invariants(name: &str, profile: &SecurityProfile) -> Result<(), SecurityIssue> {
    let spec = &profile.spec;
    let loosened = |field| SecurityIssue::Loosened {
        profile: name.to_owned(),
        field,
    };
    if spec.run_as_non_root == Some(false) {
        return Err(loosened("runAsNonRoot"));
    }
    if spec.privileged == Some(true) {
        return Err(loosened("privileged"));
    }
    if spec.host_network == Some(true) {
        return Err(loosened("hostNetwork"));
    }
    if spec.host_pid == Some(true) {
        return Err(loosened("hostPID"));
    }
    if let Some(caps) = &spec.capabilities {
        if caps.drop.iter().any(|c| c != "ALL") {
            return Err(loosened("capabilities.drop"));
        }
        if !caps.add.is_empty() {
            return Err(loosened("capabilities.add"));
        }
    }
    if spec.filesystem.as_ref().is_some_and(|f| f.allow_host_path) {
        return Err(loosened("filesystem.allowHostPath"));
    }
    if spec
        .networking
        .as_ref()
        .is_some_and(|n| n.default_egress != DefaultEgress::Allow)
    {
        return Err(loosened("networking.defaultEgress"));
    }
    Ok(())
}

/// Apply `images.requireDigest`: every image of `images`, as `(role, reference)`, must end in
/// `@sha256:` and 64 lower-case hex digits. Returns one issue per image that does not. With
/// `require_digest` false it returns none.
#[must_use]
pub fn check_images(resolved: &ResolvedSecurity, images: &[(&str, &str)]) -> Vec<SecurityIssue> {
    let Some(profile) = resolved
        .profile
        .as_ref()
        .filter(|_| resolved.require_digest)
    else {
        return Vec::new();
    };
    images
        .iter()
        .filter(|(_, image)| !has_digest(image))
        .map(|(role, image)| SecurityIssue::ImageWithoutDigest {
            profile: profile.clone(),
            role: (*role).to_owned(),
            image: (*image).to_owned(),
        })
        .collect()
}

/// A reference that ends in `@sha256:<64 lower-case hex digits>`.
fn has_digest(image: &str) -> bool {
    image.rsplit_once("@sha256:").is_some_and(|(name, hex)| {
        !name.is_empty()
            && hex.len() == 64
            && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}
