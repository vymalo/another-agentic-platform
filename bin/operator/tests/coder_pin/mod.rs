//! The one form of a coder pin the tests accept: a tag AND a digest. The tag is `sha-<7 hex>` (a build of adam-rs main) or
//! `X.Y.Z` (a release). The same rule is in `tools/xtask/src/cluster/e2e/adam.rs`.

/// `(tag, digest)` of a coder reference pinned this way.
pub fn parse(reference: &str) -> Option<(&str, &str)> {
    let (tag, digest) = reference
        .strip_prefix("ghcr.io/vymalo/another-adam-rs/coder:")?
        .split_once("@sha256:")?;
    let hex = |s: &str, len: usize| {
        s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    };
    let build = tag.strip_prefix("sha-").is_some_and(|sha| hex(sha, 7));
    let number = |n: &str| {
        !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && (n == "0" || !n.starts_with('0'))
    };
    let release = tag.split('.').count() == 3 && tag.split('.').all(number);
    ((build || release) && hex(digest, 64)).then_some((tag, digest))
}
