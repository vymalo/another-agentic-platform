//! `resolve_security` and `check_images` (AD-089): a profile gives the numbers the inline form gives, the
//! invariants are checked again, and `images.requireDigest` refuses an image with no digest.

#![allow(clippy::expect_used, clippy::unwrap_used)] // tests may

use aap_api::{
    DefaultEgress, FsGroupChangePolicy, ProfileCapabilities, ProfileFilesystem, ProfileImages,
    ProfileNetworking, Security, SecurityProfile, SecurityProfileSpec,
};
use aap_domain::{SecurityIssue, check_images, resolve_security};

const PINNED: &str = "ghcr.io/example/agent:1.2.3@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn spec() -> SecurityProfileSpec {
    SecurityProfileSpec {
        title: "Strict".into(),
        run_as_user: Some(20001),
        run_as_group: Some(20002),
        fs_group: Some(20003),
        fs_group_change_policy: Some(FsGroupChangePolicy::OnRootMismatch),
        run_as_non_root: None,
        capabilities: None,
        privileged: None,
        host_network: None,
        host_pid: None,
        filesystem: None,
        networking: None,
        images: None,
    }
}

fn profile(spec: SecurityProfileSpec) -> SecurityProfile {
    SecurityProfile::new("strict", spec)
}

#[test]
fn a_profile_gives_the_security_the_same_numbers_give_inline() {
    let inline = Security {
        run_as_user: Some(20001),
        run_as_group: Some(20002),
        fs_group: Some(20003),
        fs_group_change_policy: Some(FsGroupChangePolicy::OnRootMismatch),
    };
    let from_inline = resolve_security(Some(&inline), None, None).unwrap();
    let from_profile = resolve_security(None, Some("strict"), Some(&profile(spec()))).unwrap();
    assert_eq!(from_inline.security, from_profile.security);
    assert_eq!(from_profile.profile.as_deref(), Some("strict"));
    assert!(!from_inline.require_digest && !from_profile.require_digest);
}

#[test]
fn neither_form_gives_the_defaults() {
    let got = resolve_security(None, None, None).unwrap();
    assert_eq!(got.security, Security::default());
    assert_eq!(got.profile, None);
}

#[test]
fn a_missing_profile_and_both_forms_are_refused() {
    assert_eq!(
        resolve_security(None, Some("gone"), None),
        Err(SecurityIssue::NotFound {
            name: "gone".into()
        })
    );
    assert_eq!(
        resolve_security(Some(&Security::default()), Some("strict"), None),
        Err(SecurityIssue::BothForms)
    );
}

#[test]
fn a_profile_that_restates_the_safe_values_is_read() {
    let mut s = spec();
    s.run_as_non_root = Some(true);
    s.privileged = Some(false);
    s.host_network = Some(false);
    s.host_pid = Some(false);
    s.capabilities = Some(ProfileCapabilities {
        drop: vec!["ALL".into()],
        add: vec![],
    });
    s.filesystem = Some(ProfileFilesystem {
        allow_host_path: false,
    });
    s.networking = Some(ProfileNetworking {
        default_egress: DefaultEgress::Allow,
    });
    assert!(resolve_security(None, Some("strict"), Some(&profile(s))).is_ok());
}

#[test]
fn every_loosened_invariant_is_refused_and_named() {
    type Loosen = fn(&mut SecurityProfileSpec);
    let cases: [(&str, Loosen); 8] = [
        ("runAsNonRoot", |s| s.run_as_non_root = Some(false)),
        ("privileged", |s| s.privileged = Some(true)),
        ("hostNetwork", |s| s.host_network = Some(true)),
        ("hostPID", |s| s.host_pid = Some(true)),
        ("capabilities.drop", |s| {
            s.capabilities = Some(ProfileCapabilities {
                drop: vec!["NET_RAW".into()],
                add: vec![],
            });
        }),
        ("capabilities.add", |s| {
            s.capabilities = Some(ProfileCapabilities {
                drop: vec!["ALL".into()],
                add: vec!["NET_ADMIN".into()],
            });
        }),
        ("filesystem.allowHostPath", |s| {
            s.filesystem = Some(ProfileFilesystem {
                allow_host_path: true,
            });
        }),
        ("networking.defaultEgress", |s| {
            s.networking = Some(ProfileNetworking {
                default_egress: DefaultEgress::Deny,
            });
        }),
    ];
    for (field, loosen) in cases {
        let mut s = spec();
        loosen(&mut s);
        let err = resolve_security(None, Some("strict"), Some(&profile(s))).unwrap_err();
        assert!(
            matches!(&err, SecurityIssue::Loosened { field: f, .. } if *f == field),
            "{field}: {err:?}"
        );
        assert!(err.to_string().contains("\"strict\""));
    }
}

fn with_digest_required() -> aap_domain::ResolvedSecurity {
    let mut s = spec();
    s.images = Some(ProfileImages {
        require_digest: true,
    });
    resolve_security(None, Some("strict"), Some(&profile(s))).unwrap()
}

#[test]
fn require_digest_refuses_a_tag_only_image_and_names_the_profile_and_the_image() {
    let resolved = with_digest_required();
    assert!(resolved.require_digest);
    let issues = check_images(
        &resolved,
        &[
            ("agent", "ghcr.io/example/agent:1.2.3"),
            ("sidecar", PINNED),
        ],
    );
    assert_eq!(issues.len(), 1);
    let text = issues[0].to_string();
    assert!(
        text.contains("\"strict\"") && text.contains("agent:1.2.3"),
        "{text}"
    );
}

#[test]
fn require_digest_accepts_a_digest() {
    assert!(check_images(&with_digest_required(), &[("agent", PINNED)]).is_empty());
}

#[test]
fn a_malformed_digest_is_not_a_digest() {
    let resolved = with_digest_required();
    for bad in [
        "ghcr.io/example/agent@sha256:abc",
        "ghcr.io/example/agent@sha256:0123456789ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef",
        "ghcr.io/example/agent@sha512:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        "@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        "ghcr.io/example/agent",
    ] {
        assert_eq!(check_images(&resolved, &[("agent", bad)]).len(), 1, "{bad}");
    }
}

#[test]
fn without_require_digest_nothing_is_checked() {
    let off = resolve_security(None, Some("strict"), Some(&profile(spec()))).unwrap();
    assert!(check_images(&off, &[("agent", "example/agent:latest")]).is_empty());
    let inline = resolve_security(Some(&Security::default()), None, None).unwrap();
    assert!(check_images(&inline, &[("agent", "example/agent:latest")]).is_empty());
}
