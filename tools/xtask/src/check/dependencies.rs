//! The dependency gates of the workspace (K5, §48a): TLS is rustls on aws-lc-rs (its default groups list the hybrid
//! X25519MLKEM768 first), `ring` is nowhere, and nothing else brings a second TLS stack or a second HTTP client into the lock file.
//! CI runs them with `--locked` (operator.yml, job `dependencies`). Here offline is fine:
//!
//! ```sh
//! CARGO_FLAGS=--offline cargo xtask check dependencies
//! CARGO_FLAGS=--offline BASE_REF=origin/main ALLOW_NEW_PACKAGES="a-package another" cargo xtask check dependencies   # gate 5
//! ```
//!
//! 1. rustls has exactly the features aws-lc-rs, aws_lc_rs, log, logging, std, tls12: never ring, never prefer-post-quantum (obsolete).
//! 2. `ring` is not in the graph (deny.toml bans it too), and aws-lc-rs is the provider of rustls.
//! 3. No native-tls and no openssl-sys.
//! 4. One reqwest, 0.13 (`rustls-no-provider`: the process default, aws-lc-rs).
//! 5. Opt-in, local: only when BASE_REF is given, NOT in CI, where a standing list of packages would fail every later pull request.
//!    The lock file gains no package beyond ALLOW_NEW_PACKAGES, compared with the merge base of BASE_REF and HEAD.
//!
//! A gate that says "absent" accepts one outcome: `cargo tree -i <name>` fails with the one error line "package ID specification
//! `<name>` did not match any packages" (verified 2026-11-15 on cargo 1.94). Any other failure (a --locked refusal, a bad flag) fails
//! the gate. The same message answers a misspelt name, so each run also asks for packages it must find, and shows that `absent`
//! tells a package that is there from one that is not.
//!
//! What remains: a misspelt name in an "absent" gate reads as absent. `native-tls` and `openssl-sys` are the names as the author
//! knows them, not read from crates.io on 2026-11-15: *unverified*. A reviewer who moves or adds a name checks it there by hand.

use std::collections::BTreeSet;

use anyhow::{Result, bail};

use crate::util::Cmd;

const FEATURES: &str = "aws-lc-rs aws_lc_rs log logging std tls12";
const NOT_A_PACKAGE: &str = "aap-surely-not-a-package-zz";

/// What `cargo tree` answered: the tree, or the text of its error.
type Tree = Result<String, String>;

#[derive(Debug, PartialEq)]
enum Presence {
    Absent,
    Present,
    /// The command failed in another way; the text of its error.
    Unknown(String),
}

/// The gates' lines, and whether one failed.
#[derive(Default)]
struct Report {
    lines: Vec<String>,
    failed: bool,
}

impl Report {
    fn ok(&mut self, line: impl std::fmt::Display) {
        self.lines.push(format!("ok   {line}"));
    }

    fn bad(&mut self, line: impl std::fmt::Display) {
        self.lines.push(format!("FAIL {line}"));
        self.failed = true;
    }

    fn check(&mut self, passed: bool, ok: impl std::fmt::Display, bad: impl std::fmt::Display) {
        if passed { self.ok(ok) } else { self.bad(bad) }
    }
}

/// The start of an error text: enough to say what happened.
fn head(text: &str) -> String {
    text.chars().take(300).collect()
}

/// Whether `text` holds `word` where the character before it is not part of a crate name (`hyper-rustls` is not `rustls`).
fn ends_a_name(text: &str, word: &str) -> impl Iterator<Item = usize> {
    text.match_indices(word)
        .map(|(i, _)| i)
        .filter(|&i| {
            !text[..i]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_lowercase() || c == '-' || c == '_')
        })
        .collect::<Vec<_>>()
        .into_iter()
}

/// The features of rustls in a tree of `-e features`: its own `rustls feature "x"` lines, sorted, once each.
fn rustls_features(tree: &str) -> String {
    const WORD: &str = "rustls feature \"";
    let features: BTreeSet<&str> = tree
        .lines()
        .flat_map(|line| {
            ends_a_name(line, WORD).filter_map(move |i| line[i + WORD.len()..].split('"').next())
        })
        .collect();
    features.into_iter().collect::<Vec<_>>().join(" ")
}

fn names_ring(tree: &str) -> bool {
    tree.lines().any(|line| {
        ends_a_name(line, "ring").any(|i| matches!(line[i + 4..].chars().next(), None | Some(' ')))
    })
}

/// The versions of `reqwest` at the start of a line of an inverted tree.
fn reqwest_versions(tree: &str) -> BTreeSet<String> {
    tree.lines()
        .filter_map(|l| l.strip_prefix("reqwest v"))
        .map(|rest| {
            rest.chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect()
        })
        .collect()
}

fn is_0_13(version: &str) -> bool {
    version
        .strip_prefix("0.13.")
        .is_some_and(|patch| !patch.is_empty() && patch.bytes().all(|b| b.is_ascii_digit()))
}

fn presence(name: &str, answer: Tree) -> Presence {
    let Err(err) = answer else {
        return Presence::Present;
    };
    let want = format!("error: package ID specification `{name}` did not match any packages");
    let errors = err.lines().filter(|l| l.starts_with("error")).count();
    if errors == 1 && err.lines().any(|l| l == want) {
        Presence::Absent
    } else {
        Presence::Unknown(err)
    }
}

/// Gates 1 to 4, on what `tree` answers for the arguments of `cargo tree`.
fn gates(tree: &dyn Fn(&[&str]) -> Result<Tree>) -> Result<Report> {
    let mut r = Report::default();

    // A name this check asks about must be real: a package of the graph is found by the same command.
    let control = |r: &mut Report, name: &str| -> Result<()> {
        match tree(&["-i", name])? {
            Ok(out) if !out.trim().is_empty() => {
                r.ok(format!("control: {name} is found in the graph"))
            }
            Ok(_) => r.bad(format!("control: {name} is not found ()")),
            Err(e) => r.bad(format!("control: {name} is not found ({})", head(&e))),
        }
        Ok(())
    };

    // 1
    match tree(&["-e", "features,normal", "-i", "rustls"])? {
        Ok(out) => {
            let features = rustls_features(&out);
            r.check(
                features == FEATURES,
                format!("rustls has exactly the features: {features}"),
                format!("rustls features are '{features}', expected '{FEATURES}'"),
            );
            r.check(
                !names_ring(&out),
                "rustls does not reach ring",
                "rustls reaches ring",
            );
        }
        Err(e) => r.bad(format!("cargo tree for rustls failed: {}", head(&e))),
    }

    // 2. `ring` stays in Cargo.lock as an optional dependency of rustls-webpki that no feature turns on, so `cargo tree` answers
    // "nothing to print" (exit 0, no output) and not "did not match any packages". Both are absent. Every feature and target is asked.
    control(&mut r, "aws-lc-rs")?;
    let everywhere = [
        "--workspace",
        "--all-features",
        "--target",
        "all",
        "-e",
        "all",
        "-i",
        "ring",
    ];
    match tree(&everywhere)? {
        Ok(out) if out.trim().is_empty() => r.ok("no ring (in no feature and no target)"),
        Ok(out) => r.bad(format!(
            "ring is in the dependency graph: {}",
            out.trim_end()
        )),
        answer => match presence("ring", answer) {
            Presence::Unknown(e) => r.bad(format!("the check for ring failed: {}", head(&e))),
            _ => r.ok("no ring"),
        },
    }
    match tree(&["-e", "normal", "-i", "aws-lc-rs"])? {
        Ok(out) => r.check(
            out.contains("rustls v"),
            "aws-lc-rs is rustls's provider",
            format!(
                "aws-lc-rs is not reached through rustls: {}",
                out.trim_end()
            ),
        ),
        Err(e) => r.bad(format!("cargo tree for aws-lc-rs failed: {}", head(&e))),
    }

    // 3. First, `absent` is shown to see a package that is there and one that is not.
    control(&mut r, "reqwest")?;
    let there = presence("aws-lc-rs", tree(&["-i", "aws-lc-rs"])?);
    r.check(
        there == Presence::Present,
        "control: aws-lc-rs reads as present",
        format!("control: aws-lc-rs, which is in the graph, reads as {there:?}"),
    );
    let not_there = presence(NOT_A_PACKAGE, tree(&["-i", NOT_A_PACKAGE])?);
    r.check(
        not_there == Presence::Absent,
        "control: a name that is not there reads as absent",
        format!("control: a made-up name reads as {not_there:?}"),
    );
    for name in ["native-tls", "openssl-sys"] {
        match presence(name, tree(&["-i", name])?) {
            Presence::Absent => r.ok(format!("no {name}")),
            Presence::Present => r.bad(format!("{name} is in the dependency graph")),
            Presence::Unknown(e) => r.bad(format!("the check for {name} failed: {}", head(&e))),
        }
    }

    // 4
    match tree(&["-i", "reqwest"])? {
        Ok(out) => {
            let versions = reqwest_versions(&out);
            let list = versions.iter().cloned().collect::<Vec<_>>().join(" ");
            r.check(
                versions.len() == 1 && versions.iter().all(|v| is_0_13(v)),
                format!("one reqwest: {list}"),
                format!("reqwest is '{list}': one 0.13"),
            );
        }
        Err(e) => r.bad(format!("cargo tree for reqwest failed: {}", head(&e))),
    }
    Ok(r)
}

/// The packages a diff of Cargo.lock adds.
fn added(diff: &str) -> BTreeSet<&str> {
    diff.lines()
        .filter_map(|l| l.strip_prefix("+name = \"")?.strip_suffix('"'))
        .collect()
}

/// Gate 5.
fn new_packages(r: &mut Report, base_ref: &str, allowed: &str) -> Result<()> {
    let commit = format!("{base_ref}^{{commit}}");
    let (code, _, _) = Cmd::new("git")
        .args(["rev-parse", "--verify", "--quiet", &commit])
        .capture()?;
    if code != 0 {
        r.bad(format!(
            "BASE_REF '{base_ref}' is not a commit of this repository"
        ));
        return Ok(());
    }
    let (code, base, _) = Cmd::new("git")
        .args(["merge-base", base_ref, "HEAD"])
        .capture()?;
    if code != 0 {
        r.bad(format!("no merge base of '{base_ref}' and HEAD"));
        return Ok(());
    }
    let diff = Cmd::new("git")
        .args(["diff", base.trim(), "--", "Cargo.lock"])
        .output()?;
    let added = added(&diff);
    let allowed: BTreeSet<&str> = allowed.split_whitespace().collect();
    let words = |names: Vec<&str>| names.join(" ");
    let extra: Vec<&str> = added.difference(&allowed).copied().collect();
    let gained = if added.is_empty() {
        "nothing".to_string()
    } else {
        words(added.into_iter().collect())
    };
    r.check(
        extra.is_empty(),
        format!("the lock file gains only: {gained}"),
        format!(
            "the lock file gains packages that were not decided on: {}",
            words(extra)
        ),
    );
    Ok(())
}

pub fn run() -> Result<()> {
    let flags = std::env::var("CARGO_FLAGS").unwrap_or_else(|_| "--locked".to_string());
    // No colour: the text of cargo's error is compared, and CI sets CARGO_TERM_COLOR=always.
    let tree = |args: &[&str]| -> Result<Tree> {
        let (code, out, err) = Cmd::new("cargo")
            .env("CARGO_TERM_COLOR", "never")
            .arg("tree")
            .args(flags.split_whitespace())
            .args(args)
            .capture()?;
        Ok(if code == 0 { Ok(out) } else { Err(err) })
    };
    let mut report = gates(&tree)?;
    if let Ok(base) = std::env::var("BASE_REF")
        && !base.is_empty()
    {
        let allowed = std::env::var("ALLOW_NEW_PACKAGES").unwrap_or_default();
        new_packages(&mut report, &base, &allowed)?;
    }
    for line in &report.lines {
        println!("{line}");
    }
    if report.failed {
        bail!("dependency gates FAILED");
    }
    println!("dependency gates passed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEATURE_TREE: &str = "rustls v0.23.1
├── rustls feature \"aws-lc-rs\"
├── rustls feature \"aws_lc_rs\"
├── rustls feature \"log\"
├── rustls feature \"logging\"
├── rustls feature \"std\"
│   └── hyper-rustls feature \"ring\"
├── rustls feature \"std\" (*)
└── rustls feature \"tls12\"
";

    fn no_match(name: &str) -> Tree {
        Err(format!(
            "    Updating index\nerror: package ID specification `{name}` did not match any packages\n"
        ))
    }

    /// The graph as it should be.
    fn good(args: &[&str]) -> Tree {
        let name = *args.last().unwrap();
        match (args[0], name) {
            ("-e", "rustls") => Ok(FEATURE_TREE.to_string()),
            (_, "ring") => Ok(String::new()),
            (_, "aws-lc-rs") => Ok("aws-lc-rs v1.0.0\n└── rustls v0.23.1\n".to_string()),
            (_, "reqwest") => Ok("reqwest v0.13.2\n└── aap-x v0.1.0\n".to_string()),
            _ => no_match(name),
        }
    }

    /// The `FAIL` lines when `name` is answered with `answer` and the rest is good.
    fn fails(name: &str, answer: Tree) -> Vec<String> {
        let r = gates(&|args| {
            Ok(if args.last() == Some(&name) {
                answer.clone()
            } else {
                good(args)
            })
        })
        .unwrap();
        let fails: Vec<String> = r
            .lines
            .into_iter()
            .filter(|l| l.starts_with("FAIL"))
            .collect();
        assert_eq!(r.failed, !fails.is_empty());
        fails
    }

    #[test]
    fn a_good_graph_passes_every_gate() {
        let r = gates(&|args| Ok(good(args))).unwrap();
        assert!(!r.failed, "{:?}", r.lines);
        assert_eq!(r.lines.len(), 11, "{:?}", r.lines);
    }

    #[test]
    fn a_feature_more_or_ring_under_rustls_fails() {
        let more = FEATURE_TREE.replace("\"tls12\"", "\"prefer-post-quantum\"");
        assert!(fails("rustls", Ok(more))[0].contains("prefer-post-quantum"));
        let ring = format!("{FEATURE_TREE}└── ring v0.17.0\n");
        assert_eq!(fails("rustls", Ok(ring)), ["FAIL rustls reaches ring"]);
    }

    #[test]
    fn ring_in_the_graph_fails_and_the_two_shapes_of_absent_pass() {
        assert!(
            fails("ring", Ok("ring v0.17.0\n".into()))[0]
                .contains("ring is in the dependency graph")
        );
        assert!(fails("ring", no_match("ring")).is_empty());
    }

    #[test]
    fn a_banned_package_fails() {
        for name in ["native-tls", "openssl-sys"] {
            assert_eq!(
                fails(name, Ok(format!("{name} v1.0.0\n"))),
                [format!("FAIL {name} is in the dependency graph")]
            );
        }
    }

    #[test]
    fn a_command_that_fails_another_way_is_never_absent() {
        let locked = || {
            Err("error: the lock file needs to be updated but --locked was passed\n".to_string())
        };
        for name in [
            "rustls",
            "ring",
            "aws-lc-rs",
            "native-tls",
            "openssl-sys",
            "reqwest",
            NOT_A_PACKAGE,
        ] {
            assert!(!fails(name, locked()).is_empty(), "{name}");
        }
        let two = "error: package ID specification `x` did not match any packages\nerror: more\n";
        assert!(matches!(
            presence("x", Err(two.into())),
            Presence::Unknown(_)
        ));
    }

    #[test]
    fn two_reqwest_or_another_minor_fails() {
        for tree in [
            "reqwest v0.12.1\n",
            "reqwest v0.13.2\n\nreqwest v0.13.3\n",
            "other v1.0.0\n",
        ] {
            assert!(!fails("reqwest", Ok(tree.into())).is_empty(), "{tree}");
        }
    }

    #[test]
    fn aws_lc_rs_must_be_reached_through_rustls() {
        let f = fails(
            "aws-lc-rs",
            Ok("aws-lc-rs v1.0.0\n└── other v1.0.0\n".into()),
        );
        assert!(f[0].contains("not reached through rustls"), "{f:?}");
    }

    #[test]
    fn the_added_packages_are_the_added_names() {
        let diff = "+name = \"b\"\n+version = \"1.0.0\"\n-name = \"gone\"\n name = \"kept\"\n+name = \"a\"\n+name = \"a\"\n";
        assert_eq!(added(diff).into_iter().collect::<Vec<_>>(), ["a", "b"]);
    }
}
