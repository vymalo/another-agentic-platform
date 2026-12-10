//! `spec.environment`: image, resources, volumes and audience tokens.

use std::collections::BTreeSet;

use aap_api::{AgentConfig, VolumeScope};

use super::Issues;
use crate::contract::{self};
use crate::convert;
use crate::syntax::{is_dns_label, is_dns_subdomain, is_mount_path, is_size, paths_overlap};

/// An image reference: not empty and with no space in it.
pub(super) fn check_image_ref(v: &mut Issues, at: &str, image: &str) {
    if image.is_empty() || image.contains(char::is_whitespace) {
        v.add(at, "an image reference with no space");
    }
}

/// The pod's resources, for either harness: a quantity the API server would refuse is reported here, with
/// the field's name.
pub(super) fn check_resources(v: &mut Issues, cfg: &AgentConfig) {
    let (_, problems) = convert::resources(cfg.spec.environment.resources.as_ref());
    for (field, message) in problems {
        v.add(format!("AgentConfig {field}"), message);
    }
}

pub(super) fn check_environment(v: &mut Issues, cfg: &AgentConfig) {
    let me = "AgentConfig";
    let e = &cfg.spec.environment;
    match &e.image {
        // The operator's default, or an issue `materialize` already raised: either way not this rule's.
        None => {}
        Some(image) => check_image_ref(
            v,
            &format!("{me} spec.environment.image.ref"),
            &image.reference,
        ),
    }
    check_resources(v, cfg);

    if let Some(cache) = &e.cache
        && !is_dns_subdomain(&cache.existing_claim)
    {
        v.add(
            format!("{me} spec.environment.cache.existingClaim"),
            "the name of a PersistentVolumeClaim: lower-case letters, digits, `-` and `.`, at most 253 characters",
        );
    }
    let cache_on = e.cache.is_some();
    let mut names = BTreeSet::new();
    let mut mounts: Vec<&str> = Vec::new();
    for vol in &e.volumes {
        let at = format!("{me} spec.environment.volumes[{}]", vol.name);
        if !is_dns_label(&vol.name) {
            v.add(
                &at,
                "a volume's name is a DNS label: a claim is named after it",
            );
        } else if contract::RESERVED_VOLUMES.contains(&vol.name.as_str())
            || (cache_on && vol.name == contract::CACHE_VOLUME)
        {
            v.add(&at, "the operator uses this volume name itself");
        }
        if !names.insert(vol.name.as_str()) {
            v.add(&at, "two volumes have this name");
        }
        if vol.scope != VolumeScope::Agent {
            v.add(
                format!("{at}.scope"),
                "v0 uses `agent`: run and project scopes are not built",
            );
        }
        if !is_mount_path(&vol.mount_path) {
            v.add(
                format!("{at}.mountPath"),
                "an absolute path with no empty, `.` or `..` segment",
            );
        } else {
            let cache_dir = cache_on.then_some(contract::CACHE_DIR);
            for reserved in contract::RESERVED_MOUNTS.iter().copied().chain(cache_dir) {
                if paths_overlap(&vol.mount_path, reserved) {
                    v.add(
                        format!("{at}.mountPath"),
                        format!("overlaps {reserved}, which the operator mounts itself"),
                    );
                }
            }
            for other in &mounts {
                if paths_overlap(&vol.mount_path, other) {
                    v.add(
                        format!("{at}.mountPath"),
                        format!("overlaps the mount {other} of another volume"),
                    );
                }
            }
            mounts.push(&vol.mount_path);
        }
        if !is_size(&vol.source.persistent.size.0) {
            v.add(
                format!("{at}.source.persistent.size"),
                format!(
                    "{:?} is not a size such as 20Gi",
                    vol.source.persistent.size.0
                ),
            );
        }
    }
    for tok in &e.audience_tokens {
        let at = format!("{me} spec.environment.audienceTokens[{}]", tok.name);
        if !is_dns_label(&tok.name) {
            v.add(&at, "a token's name is a DNS label");
        } else if contract::RESERVED_VOLUMES.contains(&tok.name.as_str()) {
            v.add(&at, "the operator uses this volume name itself");
        }
        if !names.insert(tok.name.as_str()) {
            v.add(&at, "two volumes or tokens have this name");
        }
        if tok.audience.is_empty()
            || tok.audience.trim() != tok.audience
            || tok.audience.len() > 256
        {
            v.add(
                format!("{at}.audience"),
                "an audience with no white space at its ends, at most 256 bytes",
            );
        }
        if !(aap_ports::AUDIENCE_TOKEN_MIN_SECS..=aap_ports::AUDIENCE_TOKEN_MAX_SECS)
            .contains(&tok.expiration_seconds)
        {
            v.add(
                format!("{at}.expirationSeconds"),
                format!("600 to 86400, got {}", tok.expiration_seconds),
            );
        }
        if !is_mount_path(&tok.mount_path) {
            v.add(
                format!("{at}.mountPath"),
                "an absolute path with no empty, `.` or `..` segment",
            );
        } else {
            let cache_dir = cache_on.then_some(contract::CACHE_DIR);
            for reserved in contract::RESERVED_MOUNTS.iter().copied().chain(cache_dir) {
                if paths_overlap(&tok.mount_path, reserved) {
                    v.add(
                        format!("{at}.mountPath"),
                        format!("overlaps {reserved}, which the operator mounts itself"),
                    );
                }
            }
            for other in &mounts {
                if paths_overlap(&tok.mount_path, other) {
                    v.add(
                        format!("{at}.mountPath"),
                        format!("overlaps the mount {other} of another volume"),
                    );
                }
            }
            mounts.push(&tok.mount_path);
        }
    }
}
