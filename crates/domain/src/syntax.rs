//! Small syntax checks, each a rule of the adam-rs chart's `_validate.tpl` or of Kubernetes that a
//! CRD schema cannot say. Pure string functions.

/// A DNS-1123 label: lower-case letters, digits and `-`, starting and ending alphanumeric, at most
/// 63 characters.
pub fn is_dns_label(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 63
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
        && b.first().is_some_and(|c| *c != b'-')
        && b.last().is_some_and(|c| *c != b'-')
}

/// A DNS-1123 subdomain, which is what the name of a Kubernetes object is (`IsDNS1123Subdomain`): at most
/// 253 characters of lower case letters, digits, `-` and `.`, and every `.`-separated part non-empty and
/// starting and ending with a letter or a digit. Used for the names an object has in a reference: they go
/// into the path of a request, so what is not a name must never be sent as one.
pub fn is_dns_subdomain(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 253
        && s.split('.').all(|part| {
            let b = part.as_bytes();
            !b.is_empty()
                && b.iter()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
                && b.first().is_some_and(|c| *c != b'-')
                && b.last().is_some_and(|c| *c != b'-')
        })
}

/// A shell-safe environment variable name: `[A-Za-z_][A-Za-z0-9_]*`. Kubernetes allows more; an
/// adam `${VAR}` reference and a person reading a manifest are served by this.
pub fn is_env_name(s: &str) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// An HTTP token, as a header name must be (RFC 9110 `token`): the chart's
/// `^[!#$%&'*+.^_`|~0-9A-Za-z-]+$`.
pub fn is_http_token(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "!#$%&'*+.^_`|~-".contains(c))
}

/// What `parse_http_url` found.
#[derive(Debug, PartialEq, Eq)]
pub struct HttpUrl<'a> {
    /// `http` or `https`.
    pub scheme: &'a str,
    /// Host and port, no user information.
    pub authority: &'a str,
    /// The host in lower case, without the port; an IPv6 host keeps its brackets.
    pub host: String,
}

/// Parse an `http` or `https` URL far enough to say what the operator needs: the scheme and the
/// host, and that there is no user name or password in it (a secret in a URL reaches the logs).
///
/// With `strict` the URL follows the chart's rule for an MCP server: after the authority only a
/// path or a query, and no `$` anywhere (no `${VAR}`).
pub fn parse_http_url(s: &str, strict: bool) -> Result<HttpUrl<'_>, &'static str> {
    if s.chars().any(char::is_whitespace) {
        return Err("it contains whitespace");
    }
    if strict && s.contains('$') {
        return Err("it contains `$` (no ${VAR} in a URL: it would reach the logs)");
    }
    let lower = s.to_ascii_lowercase();
    let (scheme, rest) = if lower.starts_with("https://") {
        ("https", &s["https://".len()..])
    } else if lower.starts_with("http://") {
        ("http", &s["http://".len()..])
    } else {
        return Err("it is not an http or https URL");
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    if authority.is_empty() {
        return Err("it has no host");
    }
    if authority.contains('@') {
        return Err("it has a user name or password in it");
    }
    if strict && rest[end..].starts_with('#') {
        return Err("a fragment cannot follow the host");
    }
    let host = if let Some(stripped) = authority.strip_prefix('[') {
        match stripped.find(']') {
            Some(i) => format!("[{}]", stripped[..i].to_ascii_lowercase()),
            None => return Err("its IPv6 host is not closed"),
        }
    } else {
        authority
            .split(':')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
    };
    if host.is_empty() {
        return Err("it has no host");
    }
    Ok(HttpUrl {
        scheme: &s[..scheme.len()],
        authority,
        host,
    })
}

/// A URL as an issue may show it: the scheme and the host, with the user name and password replaced by
/// `***` and everything after the host (path, query, fragment) replaced by `/…`. An issue reaches the
/// status and the Events of every service that uses the object, and a URL that is refused is the one most
/// likely to carry a secret: `https://user:password@host/`, `https://host/mcp?api_key=…`, a token in a
/// path. The field the issue names says which one, and the host says whether it is the right one.
///
/// A user name or password is recognised by an `@` before the first `?` or `#`, the last one counting,
/// so a password with a `/` in it is hidden too. A string with no scheme before its first `://` is shown
/// the same way, without one.
pub fn shown_url(s: &str) -> String {
    let (scheme, rest) = match s.find("://") {
        Some(i)
            if s[..i]
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) =>
        {
            (&s[..i + 3], &s[i + 3..])
        }
        _ => ("", s),
    };
    let head_end = rest.find(['?', '#']).unwrap_or(rest.len());
    let head = &rest[..head_end];
    let hostpath = match head.rfind('@') {
        Some(i) => format!("***@{}", &head[i + 1..]),
        None => head.to_owned(),
    };
    let (origin, path) = match hostpath.split_once('/') {
        Some((origin, _)) => (origin.to_owned(), true),
        None => (hostpath, false),
    };
    let more = path || head_end < rest.len();
    format!("{scheme}{origin}{}", if more { "/…" } else { "" })
}

/// Whether a URL is plain `http` to another machine, which adam refuses at startup unless
/// `MCP_ALLOW_INSECURE` is set: the rule of adam-rs `crates/adam-mcp/src/url.rs` as the chart
/// restates it (https, or http to `localhost`, `*.localhost`, `127.*` and `[::1]`, need nothing).
pub fn is_plain_http_remote(s: &str) -> bool {
    let Ok(url) = parse_http_url(s.trim(), false) else {
        return false;
    };
    if !url.scheme.eq_ignore_ascii_case("http") {
        return false;
    }
    let h = url.host.as_str();
    let loopback = h == "localhost"
        || h.ends_with(".localhost")
        || (h.starts_with("127.") && h.chars().all(|c| c.is_ascii_digit() || c == '.'))
        || h == "[::1]";
    !loopback
}

/// A Kubernetes quantity that is a size: [`is_quantity`] and a positive number (`500m`, `20Gi`,
/// `1e3`; not `0` or `0Gi`). Storage and volume sizes are sizes; resource requests and limits are
/// quantities, where `0` is legal.
pub fn is_size(s: &str) -> bool {
    is_quantity(s)
        && s.chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .any(|c| ('1'..='9').contains(&c))
}

/// A Kubernetes quantity: a non-negative number with an optional SI, binary or exponent suffix
/// (`0`, `500m`, `20Gi`, `1e3`).
pub fn is_quantity(s: &str) -> bool {
    let digits_end = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(s.len());
    let (number, suffix) = s.split_at(digits_end);
    if number.is_empty()
        || number.matches('.').count() > 1
        || !number.chars().any(|c| c.is_ascii_digit())
    {
        return false;
    }
    const SUFFIXES: &[&str] = &[
        "", "Ki", "Mi", "Gi", "Ti", "Pi", "Ei", "n", "u", "m", "k", "M", "G", "T", "P", "E",
    ];
    if SUFFIXES.contains(&suffix) {
        return true;
    }
    // An exponent: e3, E-3, e+3.
    let Some(exp) = suffix.strip_prefix(['e', 'E']) else {
        return false;
    };
    let exp = exp.strip_prefix(['+', '-']).unwrap_or(exp);
    !exp.is_empty() && exp.chars().all(|c| c.is_ascii_digit())
}

/// A quantity in nano-units, so two can be compared without a float: `500m` is 500 000 000, `2Gi` is
/// 2 147 483 648 000 000 000. `None` when it is not a quantity, has an exponent (never in a setting of ours) or
/// does not fit 128 bits.
pub fn quantity_nanos(s: &str) -> Option<u128> {
    if !is_quantity(s) {
        return None;
    }
    let digits_end = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(s.len());
    let (number, suffix) = s.split_at(digits_end);
    let unit: u128 = match suffix {
        "n" => 1,
        "u" => 1_000,
        "m" => 1_000_000,
        "" => 1_000_000_000,
        "k" => 1_000_000_000_000,
        "M" => 1_000_000_000_000_000,
        "G" => 1_000_000_000_000_000_000,
        "T" => 1_000_000_000_000_000_000_000,
        "P" => 1_000_000_000_000_000_000_000_000,
        "E" => 1_000_000_000_000_000_000_000_000_000,
        "Ki" => 1_000_000_000_u128 << 10,
        "Mi" => 1_000_000_000_u128 << 20,
        "Gi" => 1_000_000_000_u128 << 30,
        "Ti" => 1_000_000_000_u128 << 40,
        "Pi" => 1_000_000_000_u128 << 50,
        "Ei" => 1_000_000_000_u128 << 60,
        _ => return None,
    };
    let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
    let whole: u128 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    let mut nanos = whole.checked_mul(unit)?;
    // The fraction, to the nano-unit: more digits than that are below one.
    let mut scale = unit;
    for digit in fraction.bytes() {
        scale /= 10;
        if scale == 0 {
            break;
        }
        nanos = nanos.checked_add(u128::from(digit - b'0') * scale)?;
    }
    Some(nanos)
}

/// The longest `<server>__<tool>` name adam shows a model (`MODEL_NAME_MAX`).
pub const MODEL_NAME_MAX: usize = 64;

/// Whether `name` can be the name of an MCP server in the extra MCP file, by the rule of adam-rs
/// `server_name_ok` in `crates/adam-agent-fs/src/load/mcp.rs` (*verified 2026-10-15*, read with `git show` at
/// `0391809`, the revision of the parity goldens, and the file is identical at `9a1fd4e`, the coder image the
/// chart ships; **not run**): not empty, at most 64 characters, ASCII letters, digits, `-` and `_`, no `__`
/// and not ending in `_`, because the model sees the tools as `<server>__<tool>` and `a` with a tool `_x`
/// would be `a_` with a tool `x`. The loader applies it to every server of the file, with or without a `tools`
/// list, and a file with a server that fails it is refused at start (`AgentError::ExtraMcp`), so the pod would
/// restart for ever.
pub fn is_adam_server_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MODEL_NAME_MAX
        && !name.contains("__")
        && !name.ends_with('_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Whether `tool` can be an entry of the `tools` allow-list of the MCP server `server`, by the rule of
/// adam-rs `crates/adam-agent-fs/src/load/mcp.rs` at `0391809` (*verified 2026-10-15*, read there): not
/// empty, not starting with `_`, ASCII letters, digits, `-` and `_` only, and `<server>__<tool>` at
/// most 64 characters. A file with an entry that fails it is refused at startup (exit 78).
pub fn is_adam_tool_name(server: &str, tool: &str) -> bool {
    !tool.is_empty()
        && !tool.starts_with('_')
        && tool
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        && server.len() + 2 + tool.len() <= MODEL_NAME_MAX
}

/// The most entries one `requireApproval` list may hold, as the schema says.
pub const MAX_REQUIRE_APPROVAL: usize = 32;

/// What an entry of a server's `requireApproval` holds back: one tool, or every tool that starts with the text before a
/// final `*`.
#[must_use]
pub fn approval_covers(entry: &str, tool: &str) -> bool {
    entry
        .strip_suffix('*')
        .map_or(entry == tool, |start| tool.starts_with(start))
}

/// Whether adam-rs can read `<server>__<entry>` in `APPROVAL_TOOLS`: a tool's name, or its start and one final `*`.
#[must_use]
pub fn is_approval_entry(server: &str, entry: &str) -> bool {
    match entry.strip_suffix('*') {
        Some("") => true,
        Some(start) => is_adam_tool_name(server, start),
        None => is_adam_tool_name(server, entry),
    }
}

/// What is wrong with one `requireApproval` list of the server named `server`: too many entries, or one adam-rs cannot read.
#[must_use]
pub fn approval_list_issues(server: &str, entries: &[String]) -> Vec<String> {
    let mut issues = Vec::new();
    if entries.len() > MAX_REQUIRE_APPROVAL {
        issues.push(format!(
            "{} entries: at most {MAX_REQUIRE_APPROVAL}",
            entries.len()
        ));
    }
    for entry in entries.iter().filter(|e| !is_approval_entry(server, e)) {
        issues.push(format!("{entry:?} is neither a tool's name nor its start and a final `*`: adam-rs would refuse {server}__{entry} at every start"));
    }
    issues
}

/// The most characters a group's name may hold (adam-rs `MAX_GROUP_NAME_CHARS`, ADR 0066).
pub const MAX_GROUP_NAME_CHARS: usize = 40;

/// The most keywords a `when` may hold (adam-rs `MAX_WHEN_KEYWORDS`).
pub const MAX_WHEN_KEYWORDS: usize = 16;

/// The longest keyword a `when` may hold, in characters (adam-rs `MAX_WHEN_KEYWORD_CHARS`).
pub const MAX_WHEN_KEYWORD_CHARS: usize = 64;

/// Whether `name` can be the name of a **group**, which the name of a server with a `when` becomes, by the rule of adam-rs
/// `group_name_fits` in `crates/adam-agent-fs/src/schema/mcp.rs` (*verified 2026-12-05*, read with `git show` on
/// `origin/main`; the file is identical at `b5d1c7e`, the revision of the parity goldens; **not run**): not empty, at most
/// 40 characters, lower-case letters and digits in parts joined by one `_`. adam refuses a `when` server whose name does not
/// fit and never renames it, because a rename would change the names of its tools.
pub fn is_adam_group_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_GROUP_NAME_CHARS
        && name.split('_').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// Whether `c` is a control or format character, which a `when` keyword may not hold: adam-rs `is_format_or_control`
/// (`crates/adam-agent-fs/src/invisible.rs`, *verified 2026-12-05* at `b5d1c7e`), the Unicode `Cf` ranges and `Cc`.
pub fn is_format_or_control(c: char) -> bool {
    const FORMAT: [(u32, u32); 19] = [
        (0x00AD, 0x00AD),
        (0x0600, 0x0605),
        (0x061C, 0x061C),
        (0x06DD, 0x06DD),
        (0x070F, 0x070F),
        (0x0890, 0x0891),
        (0x08E2, 0x08E2),
        (0x180E, 0x180E),
        (0x200B, 0x200F),
        (0x202A, 0x202E),
        (0x2060, 0x206F),
        (0xFEFF, 0xFEFF),
        (0xFFF9, 0xFFFB),
        (0x110BD, 0x110BD),
        (0x110CD, 0x110CD),
        (0x13430, 0x1343F),
        (0x1BCA0, 0x1BCA3),
        (0x1D173, 0x1D17A),
        (0xE0000, 0xE007F),
    ];
    let code = u32::from(c);
    c.is_control() || FORMAT.iter().any(|&(from, to)| (from..=to).contains(&code))
}

/// What is wrong with one keyword of a `when`, by the rule of adam-rs `when_of` (`crates/adam-agent-fs/src/load/mcp.rs`,
/// *verified 2026-12-05* at `b5d1c7e`): it is trimmed, then not empty, at most 64 characters, no control or format
/// character. `None`: it is a keyword. The text never quotes the keyword.
pub fn when_keyword_issue(word: &str) -> Option<&'static str> {
    let word = word.trim();
    if word.is_empty() {
        Some("a keyword is empty")
    } else if word.chars().count() > MAX_WHEN_KEYWORD_CHARS {
        Some("a keyword is longer than 64 characters")
    } else if word.chars().any(is_format_or_control) {
        Some("a keyword holds a control or format character: write visible words")
    } else {
        None
    }
}

/// The most image prefixes a deployment may allow for repository images, and the longest one (the variable that carries them
/// is one value of a pod's environment).
pub const MAX_REPOSITORY_IMAGE_PREFIXES: usize = 16;

/// The longest image prefix, in characters.
pub const MAX_REPOSITORY_IMAGE_PREFIX_CHARS: usize = 256;

/// Whether `prefix` (already trimmed) can be an entry of `RUN_POD_REPOSITORY_IMAGES`, by the rule of adam-rs
/// `repository_image_prefixes` in `bin/adam-coder/src/config.rs` and of the coder chart's `_validate.tpl` (`^[A-Za-z0-9][A-Za-z0-9._/:@-]*[/:]$`;
/// *verified 2026-12-05* at `b5d1c7e`): it ends with `/` (a registry path such as `ghcr.io/acme/`) or `:` (a tag such as
/// `ghcr.io/acme/tool:`), so that a bare host cannot admit a look-alike (`ghcr.io` would admit `ghcr.io.evil.com`), and it holds no `*`,
/// `${...}`, space or quote, which the admission policy writes into an expression.
pub fn is_repository_image_prefix(prefix: &str) -> bool {
    let mut chars = prefix.chars();
    let (Some(first), Some(last)) = (chars.next(), prefix.chars().next_back()) else {
        return false;
    };
    prefix.chars().count() <= MAX_REPOSITORY_IMAGE_PREFIX_CHARS
        && first.is_ascii_alphanumeric()
        && matches!(last, '/' | ':')
        && prefix
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | ':' | '@' | '-'))
}

/// Whether `key` can be a key of a ConfigMap or a Secret that is mounted as a file named by it: 1 to 253 letters, digits, `-`, `_` and
/// `.`, and not `.`, `..` or a name that starts with `..` (the rule of the API server for the keys of a ConfigMap's `data`, and of a
/// Secret's).
pub fn is_config_key(key: &str) -> bool {
    (1..=253).contains(&key.len())
        && key
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
        && key != "."
        && !key.starts_with("..")
}

/// A relative path inside a folder: not empty, not absolute, no empty, `.` or `..` segment, no
/// backslash and no NUL.
pub fn is_relative_file_path(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('/')
        && !s.contains(['\\', '\0'])
        && s.split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

/// An absolute container path with no empty, `.` or `..` segment, and not `/` itself.
pub fn is_mount_path(s: &str) -> bool {
    s.len() > 1
        && s.starts_with('/')
        && !s.contains(['\\', '\0'])
        && s[1..]
            .split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

/// Whether two absolute paths are equal or one is inside the other.
pub fn paths_overlap(a: &str, b: &str) -> bool {
    let within = |outer: &str, inner: &str| {
        inner == outer
            || inner
                .strip_prefix(outer)
                .is_some_and(|rest| rest.starts_with('/'))
    };
    within(a, b) || within(b, a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_names_and_keywords() {
        for ok in ["web", "web_search", "a1_b2", "x".repeat(40).as_str()] {
            assert!(is_adam_group_name(ok), "{ok}");
        }
        for bad in [
            "",
            "Web",
            "web-search",
            "web__search",
            "_web",
            "web_",
            "x".repeat(41).as_str(),
        ] {
            assert!(!is_adam_group_name(bad), "{bad}");
        }
        assert_eq!(when_keyword_issue("search"), None);
        assert_eq!(when_keyword_issue("  search  "), None);
        assert!(when_keyword_issue("   ").is_some());
        assert!(when_keyword_issue(&"k".repeat(65)).is_some());
        assert_eq!(when_keyword_issue(&"k".repeat(64)), None);
        assert!(when_keyword_issue("a\u{200b}b").is_some());
        assert!(when_keyword_issue("a\nb").is_some());
    }

    #[test]
    fn repository_image_prefixes() {
        for ok in [
            "ghcr.io/acme/",
            "ghcr.io/acme/tool:",
            "registry.example:5000/team/",
            "a/",
        ] {
            assert!(is_repository_image_prefix(ok), "{ok}");
        }
        for bad in [
            "",
            "/",
            ":",
            "ghcr.io",
            "ghcr.io/acme",
            "-a/",
            "ghcr.io/acme/*",
            "ghcr.io/${X}/",
            "ghcr.io/a b/",
            "ghcr.io/a'b/",
            "ghcr.io/\u{e9}/",
        ] {
            assert!(!is_repository_image_prefix(bad), "{bad}");
        }
        assert!(is_repository_image_prefix(&format!("{}/", "a".repeat(255))));
        assert!(!is_repository_image_prefix(&format!(
            "{}/",
            "a".repeat(256)
        )));
    }

    #[test]
    fn config_keys() {
        for ok in [
            "references.json",
            "a",
            "A_b-1",
            ".hidden",
            "x".repeat(253).as_str(),
        ] {
            assert!(is_config_key(ok), "{ok}");
        }
        for bad in ["", ".", "..", "..a", "a/b", "a b", "x".repeat(254).as_str()] {
            assert!(!is_config_key(bad), "{bad}");
        }
    }

    #[test]
    fn dns_labels() {
        for ok in ["coder", "a", "a-b-1", "x".repeat(63).as_str()] {
            assert!(is_dns_label(ok), "{ok}");
        }
        for bad in ["", "-a", "a-", "A", "a_b", "a.b", "x".repeat(64).as_str()] {
            assert!(!is_dns_label(bad), "{bad}");
        }
    }

    #[test]
    fn dns_subdomains() {
        for ok in [
            "gateway",
            "a",
            "web-search",
            "a.b",
            "ns.model-endpoint.v1",
            "0",
            &"x".repeat(253),
            &format!("{}.{}", "a".repeat(63), "b".repeat(63)),
        ] {
            assert!(is_dns_subdomain(ok), "{ok}");
        }
        for bad in [
            "",
            "bad name",
            "x?watch=true",
            "x#y",
            "a/b",
            "../x",
            "..",
            ".a",
            "a.",
            "a..b",
            "-a",
            "a-",
            "a.-b",
            "UPPER",
            "a_b",
            "x%20y",
            "caf\u{e9}",
            " a",
            "a\n",
            &"x".repeat(254),
        ] {
            assert!(!is_dns_subdomain(bad), "{bad:?}");
        }
    }

    #[test]
    fn env_names() {
        for ok in ["A", "_x", "SEARCH_MCP_TOKEN", "a1"] {
            assert!(is_env_name(ok), "{ok}");
        }
        for bad in ["", "1A", "A-B", "A.B", "A B", "private-key.pem"] {
            assert!(!is_env_name(bad), "{bad}");
        }
    }

    #[test]
    fn header_names() {
        assert!(is_http_token("Authorization"));
        assert!(is_http_token("X-Api-Key"));
        assert!(!is_http_token(""));
        assert!(!is_http_token("Bad Header"));
        assert!(!is_http_token("Bad:Header"));
    }

    #[test]
    fn urls() {
        let ok = parse_http_url("https://mcp.example.com/mcp", true).unwrap();
        assert_eq!((ok.scheme, ok.host.as_str()), ("https", "mcp.example.com"));
        assert_eq!(
            parse_http_url("http://h:8080/x?y=1", true)
                .unwrap()
                .authority,
            "h:8080"
        );
        assert_eq!(
            parse_http_url("HTTP://[::1]:80/", true).unwrap().host,
            "[::1]"
        );
        for (bad, why) in [
            ("ftp://x/", "not an http"),
            ("https://u:p@x/", "user name"),
            ("https:///x", "no host"),
            ("https://x/${TOKEN}", "$"),
            ("https://x#frag", "fragment"),
            ("https://x /y", "whitespace"),
            ("", "not an http"),
        ] {
            let err = parse_http_url(bad, true).unwrap_err();
            assert!(err.contains(why), "{bad}: {err}");
        }
        // Not strict: a fragment and a `$` are the caller's business.
        assert!(parse_http_url("https://x/a$b#f", false).is_ok());
    }

    #[test]
    fn a_shown_url_has_no_user_no_password_and_no_path() {
        for (url, shown) in [
            (
                "https://u:p@gw.example.com/v1",
                "https://***@gw.example.com/…",
            ),
            ("https://bot:s3cr3t@host:8443", "https://***@host:8443"),
            ("https://x/${TOKEN}", "https://x/…"),
            ("https://host/mcp?api_key=s3cr3t", "https://host/…"),
            ("https://host?api_key=s3cr3t", "https://host/…"),
            ("https://host#s3cr3t", "https://host/…"),
            ("https://host/mcp/s3cr3t-in-the-path", "https://host/…"),
            // A password with a `/` in it, and one with an `@`: the last `@` before the query counts.
            ("https://user:pa/ss@host/mcp", "https://***@host/…"),
            ("https://user:p@ss@host/mcp", "https://***@host/…"),
            ("https://x /y", "https://x /…"),
            ("ftp://x/", "ftp://x/…"),
            ("gateway.example.invalid/v1", "gateway.example.invalid/…"),
            (
                "u:s3cr3t@gateway.example.invalid/v1",
                "***@gateway.example.invalid/…",
            ),
            ("u:s3cr3t@https://x", "***@https:/…"),
            ("https://host", "https://host"),
            ("", ""),
        ] {
            assert_eq!(shown_url(url), shown, "{url}");
            assert!(!shown_url(url).contains("s3cr3t"), "{url}");
        }
    }

    #[test]
    fn plain_http_to_another_machine() {
        for remote in [
            "http://search.ns.svc:8080/mcp",
            "http://example.com",
            "http://10.0.0.1/mcp",
            "HTTP://Example.com/x",
        ] {
            assert!(is_plain_http_remote(remote), "{remote}");
        }
        for fine in [
            "https://example.com",
            "http://localhost:3000/mcp",
            "http://api.localhost/x",
            "http://127.0.0.1:8082",
            "http://[::1]:8080/",
            "not a url",
        ] {
            assert!(!is_plain_http_remote(fine), "{fine}");
        }
    }

    #[test]
    fn adam_tool_names() {
        for ok in ["web_search", "a", "list-issues", "T1", "x_"] {
            assert!(is_adam_tool_name("search", ok), "{ok}");
        }
        // 64 characters exactly: `search` + `__` + 56.
        assert!(is_adam_tool_name("search", &"t".repeat(56)));
        for bad in ["", "_hidden", "web.search", "web search", "écho", "a/b"] {
            assert!(!is_adam_tool_name("search", bad), "{bad}");
        }
        assert!(!is_adam_tool_name("search", &"t".repeat(57)));
        // The server's name counts: the same tool does not fit behind a longer server name.
        assert!(!is_adam_tool_name(&"s".repeat(40), &"t".repeat(23)));
        assert!(is_adam_tool_name(&"s".repeat(40), &"t".repeat(22)));
    }

    #[test]
    fn adam_server_names() {
        for ok in [
            "search",
            "websearch",
            "a",
            "a_b",
            "a-b",
            "_a",
            "-a",
            "A1",
            "s01",
            "a_-_b",
            &"s".repeat(64),
        ] {
            assert!(is_adam_server_name(ok), "{ok}");
        }
        for bad in [
            "",
            "a__b",
            "__a",
            "a__",
            "a_",
            "_",
            "bad name",
            "a.b",
            "a/b",
            "caf\u{e9}",
            &"s".repeat(65),
        ] {
            assert!(!is_adam_server_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn quantities() {
        for ok in [
            "500m", "1Gi", "20Gi", "5", "0.5", "1e3", "2E-3", "100M", "1.5Gi", "0", "0m",
        ] {
            assert!(is_quantity(ok), "{ok}");
        }
        for bad in ["", "Gi", "-1", "1.2.3", "1Xi", "1e", "5 Gi", "1gi", "abc"] {
            assert!(!is_quantity(bad), "{bad}");
        }
    }

    #[test]
    fn sizes() {
        for ok in ["500m", "1Gi", "20Gi", "5", "0.5", "1e3", "1.5Gi"] {
            assert!(is_size(ok), "{ok}");
        }
        for bad in ["", "0", "0Gi", "0.0", "-1", "1Xi", "abc"] {
            assert!(!is_size(bad), "{bad}");
        }
    }

    #[test]
    fn file_paths() {
        for ok in [
            "instructions.md",
            "skills/review/SKILL.md",
            ".hidden",
            "a/b",
        ] {
            assert!(is_relative_file_path(ok), "{ok}");
        }
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "a/../b",
            "a//b",
            "a/",
            "./a",
            "a\\b",
        ] {
            assert!(!is_relative_file_path(bad), "{bad}");
        }
    }

    #[test]
    fn mounts() {
        assert!(is_mount_path("/work"));
        assert!(is_mount_path("/var/lib/x"));
        for bad in ["/", "work", "/a/", "/a/../b", "//a", ""] {
            assert!(!is_mount_path(bad), "{bad}");
        }
        assert!(paths_overlap("/etc/adam", "/etc/adam/agent"));
        assert!(paths_overlap("/etc/adam/agent", "/etc/adam"));
        assert!(paths_overlap("/work", "/work"));
        assert!(!paths_overlap("/etc/adam", "/etc/adamant"));
    }
}
