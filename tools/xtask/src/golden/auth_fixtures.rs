//! Writes the test CA and the certificates of the conformance suite of `aap-auth-workload` (ANR-1010). The certificates are checked
//! in and their keys are thrown away, so a run makes a whole new set. Needs OpenSSL 3.5 or later.
//!
//! Every leaf but the accepted one is wrong in exactly one respect, so each refusal has a single cause. The valid ones live 100
//! years: a suite that went red on a date would read like a regression in the authenticator.

use anyhow::{Context, Result, bail};

use crate::util::{Cmd, TempDir, root};

const FIXTURES: &str = "crates/auth-workload/tests/fixtures";

const CLIENT: &str = "clientAuth";
const ORCHESTRATOR: &str = "URI:spiffe://another/ns/test/sa/orchestrator";

/// How long a certificate is valid.
enum Life {
    Century,
    /// One day of 2020.
    Past,
}

struct Leaf {
    name: &'static str,
    ca: &'static str,
    /// `extendedKeyUsage`, when it has one.
    usage: Option<&'static str>,
    san: &'static str,
    life: Life,
}

const fn leaf(name: &'static str, usage: Option<&'static str>, san: &'static str) -> Leaf {
    Leaf {
        name,
        ca: "ca",
        usage,
        san,
        life: Life::Century,
    }
}

const LEAVES: [Leaf; 9] = [
    leaf("accepted", Some(CLIENT), ORCHESTRATOR),
    leaf(
        "no-permissions",
        Some(CLIENT),
        "URI:spiffe://another/ns/test/sa/no-permissions",
    ),
    // An id the configuration does not name.
    leaf(
        "unknown",
        Some(CLIENT),
        "URI:spiffe://another/ns/test/sa/aap-sentinel-never-a-value-8f3c1d",
    ),
    leaf("no-eku", None, ORCHESTRATOR),
    leaf("no-identity", Some(CLIENT), "DNS:orchestrator.test"),
    leaf(
        "two-sans",
        Some(CLIENT),
        "URI:spiffe://another/ns/test/sa/orchestrator,URI:spiffe://another/ns/test/sa/other",
    ),
    leaf("wrong-use", Some("serverAuth"), ORCHESTRATOR),
    Leaf {
        life: Life::Past,
        ..leaf("expired", Some(CLIENT), ORCHESTRATOR)
    },
    Leaf {
        ca: "other-ca",
        ..leaf("other-ca-leaf", Some(CLIENT), ORCHESTRATOR)
    },
];

fn extensions(leaf: &Leaf) -> String {
    let mut lines = vec![
        "basicConstraints=CA:FALSE".to_string(),
        "keyUsage=critical,digitalSignature".to_string(),
    ];
    lines.extend(leaf.usage.map(|u| format!("extendedKeyUsage={u}")));
    lines.push(format!("subjectAltName={}", leaf.san));
    lines.join("\n") + "\n"
}

pub fn run() -> Result<()> {
    // The keys never touch the repository.
    let work = TempDir::new("auth-fixtures")?;
    let openssl = |args: &[&str]| -> Result<()> {
        let cmd = Cmd::new("openssl").args(args).dir(work.path());
        let (code, _, err) = cmd.capture()?;
        if code != 0 {
            bail!("{} (exit {code}):\n{err}", cmd.line());
        }
        Ok(())
    };
    let new_key = [
        "-newkey",
        "ec",
        "-pkeyopt",
        "ec_paramgen_curve:P-256",
        "-nodes",
    ];

    for (ca, subject) in [
        ("ca", "/CN=aap test CA"),
        ("other-ca", "/CN=aap test CA (other)"),
    ] {
        let (key, pem) = (format!("{ca}.key"), format!("{ca}.pem"));
        let mut args = vec!["req", "-x509"];
        args.extend(new_key);
        args.extend([
            "-keyout", &key, "-out", &pem, "-days", "36500", "-subj", subject,
        ]);
        args.extend(["-addext", "basicConstraints=critical,CA:TRUE"]);
        args.extend(["-addext", "keyUsage=critical,keyCertSign,cRLSign"]);
        openssl(&args)?;
    }
    for leaf in &LEAVES {
        let file = |ext: &str| format!("{}.{ext}", leaf.name);
        let (key, csr, ext, pem) = (file("key"), file("csr"), file("ext"), file("pem"));
        let (ca, ca_key) = (format!("{}.pem", leaf.ca), format!("{}.key", leaf.ca));
        let subject = format!("/CN={}", leaf.name);
        std::fs::write(work.path().join(&ext), extensions(leaf))?;

        let mut args = vec!["req"];
        args.extend(new_key);
        args.extend(["-keyout", &key, "-out", &csr, "-subj", &subject]);
        openssl(&args)?;

        let mut args = vec!["x509", "-req", "-in", &csr, "-CA", &ca, "-CAkey", &ca_key];
        args.extend(["-CAcreateserial", "-out", &pem, "-extfile", &ext]);
        args.extend(match leaf.life {
            Life::Century => &["-days", "36500"][..],
            Life::Past => &[
                "-not_before",
                "20200101000000Z",
                "-not_after",
                "20200102000000Z",
            ],
        });
        openssl(&args)?;
    }

    // Only a whole set is copied: a leaf and its CA belong together.
    for name in ["ca", "other-ca"]
        .into_iter()
        .chain(LEAVES.iter().map(|l| l.name))
    {
        let pem = format!("{name}.pem");
        let to = root().join(FIXTURES).join(&pem);
        std::fs::copy(work.path().join(&pem), &to)
            .with_context(|| format!("write {}", to.display()))?;
        println!("{FIXTURES}/{pem}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_checked_in_certificates_are_the_ones_it_writes() {
        let mut want: Vec<_> = ["ca", "other-ca"]
            .into_iter()
            .chain(LEAVES.iter().map(|l| l.name))
            .map(|n| format!("{n}.pem"))
            .collect();
        want.sort();
        let mut have: Vec<_> = std::fs::read_dir(root().join(FIXTURES))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".pem"))
            .collect();
        have.sort();
        assert_eq!(have, want);
    }

    #[test]
    fn a_leaf_without_a_usage_has_no_such_extension() {
        let no_eku = LEAVES.iter().find(|l| l.name == "no-eku").unwrap();
        assert!(!extensions(no_eku).contains("extendedKeyUsage"));
        assert!(extensions(&LEAVES[0]).contains("extendedKeyUsage=clientAuth\n"));
    }
}
