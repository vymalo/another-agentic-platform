//! Finds a key of the chart's values file by its line, so a job can change that line and keep every other byte. It reads the
//! two shapes the image pins have: `image:` at the left margin with `  tag:` below it, and `api:`, `  image:`, `    tag:`.

/// The key of a mapping line, `key: value` or `key:`.
fn key(line: &str) -> &str {
    line.split(':').next().unwrap_or_default().trim_end()
}

/// A line that opens a key at this indentation: a comment and a blank line do not.
fn opens<'a>(line: &'a str, indent: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(indent)?;
    (!rest.starts_with([' ', '#', '\n', '\r']) && !rest.is_empty()).then_some(rest)
}

/// The index of every line that holds the key `path` (`["image", "tag"]`, `["api", "image", "tag"]`).
pub fn find(lines: &[&str], path: &[&str]) -> Vec<usize> {
    let mut open: Vec<&str> = Vec::new();
    let mut found = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        for depth in 0..path.len() {
            if let Some(rest) = opens(line, &"  ".repeat(depth)) {
                open.truncate(depth);
                // A line below a level that was skipped belongs to no path.
                if open.len() == depth {
                    open.push(key(rest));
                }
                if open == path && rest.contains(':') {
                    found.push(i);
                }
                break;
            }
        }
    }
    found
}

/// The lines of a file, each with its line end, so that joining them gives the file back.
pub fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// The value on a line, without its quotes and its comment.
pub fn value(line: &str) -> String {
    let after = line.split_once(':').map_or("", |(_, v)| v);
    let bare = after.split('#').next().unwrap_or_default();
    bare.trim().replace('"', "")
}

/// The files the tests of both jobs edit: decoys around the two pins, and the chart's own values.
#[cfg(test)]
pub mod fixture {
    pub const DECOYS: &str = "\
# A comment mentioning image: and tag: must not confuse the edit.
# image:
#   tag: sha-9999999
replicaCount: 1
image:
  repository: ghcr.io/vymalo/another-agentic-platform/operator
  # tag: not-this-one
  tag: sha-0000000 # bumped by CI
  digest: \"\"
  pullPolicy: IfNotPresent
defaultAgentImage: ghcr.io/vymalo/another-adam-rs/coder:sha-9a1fd4e@sha256:c3c178b7
sidecar:
  image:
    tag: keep-me
    digest: keep-me-too
  tag: also-keep-me
tag: top-level-keep-me
api:
  enabled: false
  config:
    image:
      tag: api-config-keep-me
  image:
    repository: ghcr.io/vymalo/another-agentic-platform/api
    tag: sha-1111111 # bumped by CI
    digest: \"\"
  tag: api-level-keep-me
";

    /// The chart's own values file.
    pub fn real() -> String {
        std::fs::read_to_string(crate::util::root().join("deploy/operator/values.yaml")).unwrap()
    }

    /// The lines that differ, as (before, after). Both texts have the same number of lines.
    pub fn changed<'a>(before: &'a str, after: &'a str) -> Vec<(&'a str, &'a str)> {
        assert_eq!(before.lines().count(), after.lines().count());
        before
            .lines()
            .zip(after.lines())
            .filter(|(b, a)| b != a)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_found_at_its_own_level_only() {
        let all = lines(fixture::DECOYS);
        let at = |path: &[&str]| -> Vec<&str> {
            find(&all, path)
                .into_iter()
                .map(|i| all[i].trim_end())
                .collect()
        };
        assert_eq!(at(&["image", "tag"]), ["  tag: sha-0000000 # bumped by CI"]);
        assert_eq!(
            at(&["api", "image", "tag"]),
            ["    tag: sha-1111111 # bumped by CI"]
        );
        assert_eq!(at(&["tag"]), ["tag: top-level-keep-me"]);
        assert!(at(&["image", "image", "tag"]).is_empty());
    }

    #[test]
    fn the_chart_has_each_pin_once() {
        let text = fixture::real();
        let all = lines(&text);
        for path in [
            &["image", "tag"][..],
            &["image", "digest"],
            &["api", "image", "tag"],
            &["api", "image", "digest"],
        ] {
            assert_eq!(find(&all, path).len(), 1, "{path:?}");
        }
    }

    #[test]
    fn a_value_has_no_quotes_and_no_comment() {
        assert_eq!(value("  tag: sha-1 # x\n"), "sha-1");
        assert_eq!(value("  tag: \"sha-1\"\n"), "sha-1");
        assert_eq!(value("  digest: \"\"\n"), "");
        assert_eq!(value("  tag:\n"), "");
    }
}
