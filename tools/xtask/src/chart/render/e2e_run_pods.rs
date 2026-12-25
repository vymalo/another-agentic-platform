//! The end-to-end of run pods: tests/e2e/run-pods.values.yaml, as `cargo xtask cluster run-pods-e2e` installs it, and the files it applies,
//! read as text. The names that the test and these files share are held by the tests of `cluster::e2e::run_pods`.

use anyhow::Result;

use super::e2e::{IMAGE, holders, text};
use super::helm::{Doc, Helm, Render};
use super::{Report, run_pods};
use crate::cluster::e2e::is_pin;
use crate::util::{Cmd, root};

const NAMESPACE: &str = "aap-e2e-runpods";
const OPERATOR: &str = "aap-operator";
const POLICY: &str = "aap-operator-aap-e2e-runpods-run-pods";
const CODER: &str = "ghcr.io/vymalo/another-adam-rs/coder";
const MADE_BY: &str = "^    aap-e2e/made-by: run-pods-e2e$";

fn render(helm: &Helm, values: &[&str]) -> Result<Render> {
    helm.render_in(
        NAMESPACE,
        &[&["tests/e2e/run-pods.values.yaml"], &IMAGE[..], values].concat(),
    )
}

pub fn run(helm: &Helm, report: &mut Report) -> Result<()> {
    let r = render(helm, &[])?;
    let fixtures = text(helm, "run-pods.yaml")?;
    objects(&r, report);
    node_type(&r, report);
    installed(helm, &r, report)?;
    pin(helm, &fixtures, report)?;
    support(helm, &fixtures, report)?;
    model(helm, report)?;
    vector(helm, report)?;
    Ok(())
}

fn objects(r: &Render, t: &mut Report) {
    t.check(
        "run pods e2e: the values render the PriorityClass, the policy and its binding for the namespace aap-e2e-runpods, the Role of run pods, and the settings that name them",
        r.doc("PriorityClass", "aap-operator-aap-e2e-runpods-run")
            .has(&["value: 0", "preemptionPolicy: Never"])
            && r.doc("ValidatingAdmissionPolicy", POLICY).exists()
            && r.doc("ValidatingAdmissionPolicyBinding", POLICY).has(&[
                "validationActions:",
                "parameterNotFoundAction: Allow",
                "key: kubernetes.io/metadata.name",
                "operator: In",
                "- aap-e2e-runpods",
            ])
            && r.doc("Role", "aap-operator-run-pods")
                .has(&["namespace: aap-e2e-runpods", r#"resources: \["pods/exec"\]"#])
            && r.doc("ConfigMap", OPERATOR).has(&[
                "namespace: aap-e2e-runpods",
                "priorityClass: aap-operator-aap-e2e-runpods-run",
                "role: aap-operator-run-pods",
            ]),
    );
    t.check(
        "run pods e2e: the quota is two pods (the test fills it, is refused a third pod and makes a third run wait), a pod idle for 120 s goes, the class is standard, and the run image is pinned by digest",
        r.doc("ConfigMap", OPERATOR).has(&[
            "^        pods: 2$",
            "idleSecs: 120",
            "standard:",
            "memory: 2Gi",
            "digest: sha256:[0-9a-f]{64}",
            "tag: [0-9]",
            "^        replicas: 2$",
            "^        - 443$",
            r"^        - registry\.npmjs\.org$",
            r"^        extraAllow: \[\]$",
        ]),
    );
    t.check(
        "run pods e2e: no registry, no Platform API, no Ingress and no ExternalSecret are rendered: this end-to-end is about the operator and the coder",
        r.lacks("aap-operator-registry|aap-operator-api|^kind: (Ingress|ExternalSecret)$|^    registry:$|^    telemetry:$"),
    );
}

/// The values pin run pods to a node type. The test labels the nodes with it, and takes the label off at its end.
fn node_type(r: &Render, t: &mut Report) {
    t.check(
        "run pods e2e: the values pin run pods to the node type aap-e2e/node-type=standard, and the policy judges it",
        r.doc("ConfigMap", OPERATOR).has(&[
            "^      nodeType:$",
            "^        labelKey: aap-e2e/node-type$",
            "^        - standard$",
        ]) && r
            .doc("ValidatingAdmissionPolicy", POLICY)
            .has(&["params.data.nodeTypeKey"]),
    );
}

fn installed(helm: &Helm, r: &Render, t: &mut Report) -> Result<()> {
    let watches = r#"^        - "aap-e2e-runpods"$"#;
    t.check(
        "run pods e2e: the operator watches the namespace of the release, runs the image of the job and never pulls it",
        r.doc("Deployment", OPERATOR).has(&[
            r"^          args: \[run, --config, /etc/aap-operator/config.yaml\]$",
            r#"image: "operator:smoke""#,
            "imagePullPolicy: Never",
        ]) && r.doc("ConfigMap", OPERATOR).has(&[watches, "^    runPods:$"]),
    );
    // With run pods off the keys they leave behind (the quota, the idle time) are not checked.
    let first = render(helm, &["runPods.enabled=false"])?;
    t.check(
        "run pods e2e: the same values file renders no trace of run pods with runPods.enabled=false (the first install) and all of them without the flag (the upgrade)",
        first.lacks(run_pods::GONE)
            && first.doc("ConfigMap", OPERATOR).has(&[watches])
            && r.has(&[
                "kind: PriorityClass",
                "kind: ValidatingAdmissionPolicy$",
                "^    runPods:$",
            ]),
    );
    Ok(())
}

fn pin(helm: &Helm, fixtures: &Doc, t: &mut Report) -> Result<()> {
    let refs: Vec<_> = fixtures
        .0
        .lines()
        .filter_map(|l| l.trim_start().strip_prefix("ref: "))
        .filter(|r| r.starts_with(&format!("{CODER}:")))
        .collect();
    let holds = match refs[..] {
        [one, two] if one == two && is_pin(one) => {
            let digest = one.split_once('@').map_or("", |(_, digest)| digest);
            // The chart's `defaultAgentImage` is the same image (the default coder is the one this end-to-end proves), and so are the
            // coders of S9's end-to-end and of the sleep end-to-end, and docs/values.md, which documents it. The goldens render it.
            let mut others = holders(digest)?;
            others.retain(|file| !file.contains("/tests/golden/"));
            fixtures.0.matches(digest).count() == 2
                && others
                    == [
                        "deploy/operator/docs/values.md",
                        "deploy/operator/tests/e2e/coder.yaml",
                        "deploy/operator/tests/e2e/run-pods.yaml",
                        "deploy/operator/tests/e2e/sleep.yaml",
                        "deploy/operator/values.yaml",
                    ]
                && match Doc(helm.read("values.yaml")?)
                    .0
                    .lines()
                    .find_map(|l| l.strip_prefix("defaultAgentImage: "))
                {
                    Some(image) => image.ends_with(digest) && is_pin(image),
                    None => false,
                }
        }
        _ => false,
    };
    t.check(
        "run pods e2e: the coder is pinned by tag and digest, on two lines of run-pods.yaml that are one pin, and its digest is in no file of deploy/ or .github/ but run-pods.yaml, the chart's defaultAgentImage, S9's coder, the sleep end-to-end's coder and the README's Values (docs/values.md)",
        holds,
    );
    Ok(())
}

fn support(helm: &Helm, fixtures: &Doc, t: &mut Report) -> Result<()> {
    let support = text(helm, "run-pods-support.yaml")?;
    let postgres = support.0.lines().map(str::trim_start).find(|l| {
        Doc((*l).into())
            .has(&[r"^image: mirror\.gcr\.io/library/postgres:[^ ]*@sha256:[0-9a-f]{64}$"])
    });
    let pinned = match postgres {
        Some(image) => text(helm, "postgres.yaml")?.says(&[image]),
        None => false,
    };
    // Every object carries the label the test applies over and deletes by, and the part it is applied in.
    let labelled = |file: &Doc| file.count(MADE_BY) == file.count("^kind: ");
    t.check(
        "run pods e2e: the support manifest runs the coder's pin for the model and Postgres by digest (the pin of postgres.yaml); every object of it and of the fixtures carries the test's label; none names a namespace",
        support.count("^          image: __CODER_IMAGE__$") == 1
            && pinned
            && [&support, fixtures]
                .iter()
                .all(|file| labelled(file) && file.lacks(&["^  namespace:"]))
            && support.lines(&["    aap-e2e/part: postgres", "    aap-e2e/part: model"])
            && fixtures.lines(&["    aap-e2e/part: plain", "    aap-e2e/part: coder"]),
    );
    Ok(())
}

/// What the test reads of the answers and the log of the scripted model.
fn model(helm: &Helm, t: &mut Report) -> Result<()> {
    t.check(
        "run pods e2e: the scripted model writes the first line of the answer, the probe file and the keys that the test reads, and waits for the release file",
        text(helm, "run-pods-model.js")?.says(&[
            "'RUNPODS-PROBE '",
            "/tmp/probe-' + name + '.out'",
            "until [ -f",
            "-ls=$(ls -a",
            "mirror-write",
            "run-pods-model: listening",
        ]),
    );
    Ok(())
}

/// Vendored, not written here: line 2 says from where and at which revision, line 4 the sha256 of everything from line 5 on, which is
/// the upstream file from its second line on. An edit of the file is a hash that no longer fits; a revision that is not the parity
/// goldens' is a vector nobody read again.
fn vector(helm: &Helm, t: &mut Report) -> Result<()> {
    let vector = text(helm, "git-sandbox-vector.sh")?.0;
    let lines: Vec<_> = vector.splitn(5, '\n').collect();
    let word = |line: &str, start: &str| -> String {
        line.strip_prefix(start)
            .and_then(|rest| rest.split_whitespace().next())
            .unwrap_or_default()
            .to_string()
    };
    let holds = if let [shebang, from, _, hash, upstream] = lines[..] {
        let revision = word(
            from,
            "# VENDORED from vymalo/another-adam-rs, deploy/coder/tests/git-sandbox-vector.sh at ",
        );
        let hash = word(
            hash,
            "# Everything below this block is the upstream file from its second line on, byte for byte; its sha256 is ",
        );
        let parity = std::fs::read_to_string(root().join("tools/xtask/src/golden/adam_parity.rs"))?;
        let (_, sum, _) = Cmd::new("sha256sum").feed(upstream.as_bytes())?;
        let (parses, _, _) = Cmd::new("sh")
            .arg("-n")
            .arg(helm.chart().join("tests/e2e/git-sandbox-vector.sh"))
            .capture()?;
        shebang == "#!/bin/sh"
            && revision.len() == 40
            && hash.len() == 64
            && sum.split_whitespace().next() == Some(hash.as_str())
            && Doc(parity).lines(&[&format!(r#"const ADAM_RS_REV: &str = "{revision}";"#)])
            && parses == 0
    } else {
        false
    };
    t.check(
        "run pods e2e: the vector script is the one of adam-rs at the revision of the parity goldens, vendored byte for byte (its header says where from and the hash of the rest)",
        holds,
    );
    Ok(())
}
