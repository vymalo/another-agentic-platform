//! What `coder_pin` accepts and refuses. No cluster, no registry.

mod coder_pin;

const REPOSITORY: &str = "ghcr.io/vymalo/another-adam-rs/coder";

#[test]
fn a_build_tag_or_a_release_tag_with_a_digest_is_a_pin() {
    let digest = "a".repeat(64);
    for tag in ["sha-b6ff2ba", "0.41.0", "1.0.10", "10.200.3000"] {
        let reference = format!("{REPOSITORY}:{tag}@sha256:{digest}");
        assert_eq!(coder_pin::parse(&reference), Some((tag, digest.as_str())));
    }
}

#[test]
fn every_other_form_is_refused() {
    let digest = "a".repeat(64);
    let tags = [
        "latest",
        "0.41",
        "41",
        "v0.41.0",
        "0.41.0-rc.1",
        "0.41.0+1",
        "0.41.0.1",
        "00.41.0",
        "0.041.0",
        "0..0",
        "sha-b6ff2b",
        "sha-b6ff2bab",
        "sha-B6FF2BA",
    ];
    for tag in tags {
        let reference = format!("{REPOSITORY}:{tag}@sha256:{digest}");
        assert_eq!(coder_pin::parse(&reference), None, "{reference}");
    }
    let others = [
        format!("{REPOSITORY}@sha256:{digest}"),
        format!("{REPOSITORY}:0.41.0"),
        format!("{REPOSITORY}:sha-b6ff2ba"),
        format!("{REPOSITORY}:0.41.0@sha256:{}", "a".repeat(63)),
        format!("{REPOSITORY}:0.41.0@sha256:{}", "a".repeat(65)),
        format!("{REPOSITORY}:0.41.0@sha256:{}", "A".repeat(64)),
        format!("x{REPOSITORY}:0.41.0@sha256:{digest}"),
        format!("ghcr.io/other/coder:0.41.0@sha256:{digest}"),
    ];
    for reference in others {
        assert_eq!(coder_pin::parse(&reference), None, "{reference}");
    }
}
