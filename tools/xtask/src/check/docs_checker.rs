//! The three shapes `tools/docs-check/check-docs.mjs` must judge exactly (ANR-1362): a `path:line` inside a `~~~` fence is code and
//! passes, a `path:line` that is the tail of a URL is a link and passes, and a `path:line` in prose is on a page for people and
//! fails. It runs the checker in a throwaway tree. Needs node and `npm --prefix tools/docs-check ci`.

use anyhow::{Context, Result, bail};

use crate::util::{Cmd, TempDir, root};

/// Whether the page must pass, what it shows, and its text.
const CASES: [(bool, &str, &str); 3] = [
    (
        true,
        "a path:line inside a ~~~ fence is code",
        "# scratch\n\n~~~\ncrates/api/src/lib.rs:12 is inside a fence\n~~~\n",
    ),
    (
        true,
        "a path:line that is the tail of a URL is a link",
        "# scratch\n\nSee https://github.com/vymalo/another-agentic-platform/blob/main/crates/api/src/lib.rs:12 for it.\n",
    ),
    (
        false,
        "a path:line in prose is a page for people",
        "# scratch\n\nA real citation: crates/api/src/lib.rs:34 in prose.\n",
    ),
];

pub fn run() -> Result<()> {
    let here = root().join("tools/docs-check");
    // Without them the checker fails on every page, and the third case would pass for the wrong reason.
    if !here.join("node_modules").is_dir() {
        bail!(
            "tools/docs-check/node_modules is missing: run `npm --prefix tools/docs-check ci` first"
        );
    }
    let tree = TempDir::new("docs-checker")?;
    let tools = tree.path().join("tools/docs-check");
    std::fs::create_dir_all(&tools)?;
    std::fs::create_dir_all(tree.path().join("docs"))?;
    std::os::unix::fs::symlink(here.join("node_modules"), tools.join("node_modules"))?;
    for file in ["check-docs.mjs", "package.json"] {
        std::fs::copy(here.join(file), tools.join(file)).with_context(|| format!("copy {file}"))?;
    }

    let mut failed = false;
    for (must_pass, name, text) in CASES {
        std::fs::write(tree.path().join("docs/scratch.md"), text)?;
        let (code, out, err) = Cmd::new("node")
            .dir(tree.path())
            .arg("tools/docs-check/check-docs.mjs")
            .capture()?;
        if (code == 0) == must_pass {
            println!("ok   {name}");
        } else {
            println!("FAIL {name}: exit {code}\n{out}{err}");
            failed = true;
        }
    }
    if failed {
        bail!("the checker does not judge these three as it should");
    }
    println!("the checker judges all three as it should");
    Ok(())
}
