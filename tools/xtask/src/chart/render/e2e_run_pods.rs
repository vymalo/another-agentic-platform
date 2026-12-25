//! The end-to-end of run pods: tests/e2e/run-pods.values.yaml, as run-pods-e2e.sh installs it, and the files it applies, read as text.
//! That the script does what it says is the job's; that what it depends on is in the chart, in the fixtures and in the script's own
//! constants is what is held here.

use anyhow::Result;

use super::e2e::{IMAGE, holders, text};
use super::helm::{Doc, Helm, Render};
use super::{Report, run_pods};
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
    let script = text(helm, "run-pods-e2e.sh")?;
    let fixtures = text(helm, "run-pods.yaml")?;
    objects(&r, report);
    node_type(&r, &script, report);
    installed(helm, &r, report)?;
    pin(helm, &fixtures, report)?;
    pin_forms(helm, report)?;
    support(helm, &fixtures, report)?;
    names(helm, &script, &fixtures, report)?;
    vector(helm, report)?;
    sandbox(&script, report);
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
        "run pods e2e: the quota is two pods (the script fills it, is refused a third pod and makes a third run wait), a pod idle for 120 s goes, the class is standard, and the run image is pinned by digest",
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

/// The values pin run pods to a node type. The script labels the nodes with it before the upgrade (and not before the first install,
/// which has no run pods) and takes the label off in its cleanup.
fn node_type(r: &Render, script: &Doc, t: &mut Report) {
    let line = |start: &str| script.0.lines().position(|l| l.contains(start));
    let label = line(r#"kubectl label node --all "$node_type_key="#);
    let install = script
        .0
        .lines()
        .position(|l| l.starts_with("helm_install --set runPods.enabled=false"));
    t.check(
        "run pods e2e: the values pin run pods to aap-e2e/node-type=e2e, the script labels the nodes after the first install and unlabels them in its cleanup, and expects the node-type cases of the admission test",
        r.doc("ConfigMap", OPERATOR).has(&[
            "^      nodeType:$",
            "^        labelKey: aap-e2e/node-type$",
            "^        - e2e$",
        ]) && r
            .doc("ValidatingAdmissionPolicy", POLICY)
            .has(&["params.data.nodeTypeKey"])
            && script.lines(&["node_type_key=aap-e2e/node-type", "node_type_value=e2e"])
            && matches!((install, label), (Some(install), Some(label)) if install < label)
            && script.has(&["^params_patched=0"])
            && script.says(&[
                r#"kubectl label node --all "$node_type_key=$node_type_value""#,
                r#"kubectl label node --all "$node_type_key-""#,
                "ran fewer than 40 cases",
                "restore_node_type_params()",
                r#"if [ "$params_patched" = 1 ]; then restore_node_type_params"#,
                r#""op":"remove","path":"/data/nodeTypeKey""#,
                "ran fewer than 40 cases without the node-type keys",
            ]),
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

/// Whether tests/coder-pin.sh, the one form of a coder pin the end-to-ends accept, takes a reference.
fn is_pin(helm: &Helm, reference: &str) -> Result<bool> {
    let (code, _, _) = Cmd::new("sh")
        .args(["-c", r#". "$1" && coder_pin_ok "$2""#, "sh"])
        .arg(helm.chart().join("tests/coder-pin.sh"))
        .arg(reference)
        .capture()?;
    Ok(code == 0)
}

fn pin(helm: &Helm, fixtures: &Doc, t: &mut Report) -> Result<()> {
    let refs: Vec<_> = fixtures
        .0
        .lines()
        .filter_map(|l| l.trim_start().strip_prefix("ref: "))
        .filter(|r| r.starts_with(&format!("{CODER}:")))
        .collect();
    let holds = match refs[..] {
        [one, two] if one == two && is_pin(helm, one)? => {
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
                    Some(image) => image.ends_with(digest) && is_pin(helm, image)?,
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

fn pin_forms(helm: &Helm, t: &mut Report) -> Result<()> {
    let hex = "a".repeat(64);
    let mut wrong = Vec::new();
    for tag in ["sha-b6ff2ba", "0.41.0", "1.0.10", "10.200.3000"] {
        let good = format!("{CODER}:{tag}@sha256:{hex}");
        if !is_pin(helm, &good)? {
            wrong.push(good);
        }
    }
    let tags = [
        "latest",
        "0.41",
        "v0.41.0",
        "0.41.0-rc.1",
        "0.41.0.1",
        "00.41.0",
        "0.041.0",
        "sha-b6ff2b",
        "sha-b6ff2bab",
        "sha-B6FF2BA",
    ]
    .map(|tag| format!("{CODER}:{tag}@sha256:{hex}"));
    let others = [
        format!("{CODER}@sha256:{hex}"),
        format!("{CODER}:0.41.0"),
        format!("{CODER}:sha-b6ff2ba"),
        format!("{CODER}:0.41.0@sha256:{}", &hex[1..]),
        format!("{CODER}:0.41.0@sha256:{hex}a"),
        format!("x{CODER}:0.41.0@sha256:{hex}"),
        format!("ghcr.io/other/coder:0.41.0@sha256:{hex}"),
    ];
    for bad in tags.into_iter().chain(others) {
        if is_pin(helm, &bad)? {
            wrong.push(bad);
        }
    }
    for script in ["run-pods", "sleep", "k10"] {
        let script = format!("{script}-e2e.sh");
        if !text(helm, &script)?.says(&[r#"coder_pin_ok "$coder_image""#]) {
            wrong.push(script);
        }
    }
    t.check_or(
        "a coder pin is a sha-<7 hex> or an X.Y.Z tag and a sha256 digest, nothing else, and the end-to-ends hold it so",
        if wrong.is_empty() {
            Ok(())
        } else {
            Err(format!("{wrong:?}"))
        },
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
    // Every object carries the label the script applies over and deletes by, and the part it is applied in.
    let labelled = |file: &Doc| file.count(MADE_BY) == file.count("^kind: ");
    t.check(
        "run pods e2e: the support manifest runs the coder's pin for the model and Postgres by digest (the pin of postgres.yaml); every object of it and of the fixtures carries the script's label; none names a namespace",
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

fn names(helm: &Helm, script: &Doc, fixtures: &Doc, t: &mut Report) -> Result<()> {
    t.check(
        "run pods e2e: the script's namespace, label, names (the class, the policy, the Role, the two agents) and guards are the ones the values and the fixtures name",
        script.lines(&[
            "ns=${AAP_E2E_NAMESPACE:-aap-e2e-runpods}",
            "made_by=run-pods-e2e",
            "plain=e2e-plain",
            "coder=e2e-coder",
        ]) && script.has(&[
            "^op=aap-operator ",
            r"^class=\$op-\$ns-run ",
            r"^policy=\$op-\$ns-run-pods ",
            r"^run_role=\$op-run-pods ",
            r"^proxy=\$coder-egress ",
        ]) && script.says(&[
            "kind-*) ;;",
            "export HELM_KUBECONTEXT=",
            "grep -F 'panicked at'",
        ]) && fixtures.lines(&["  name: e2e-plain", "  name: e2e-coder"]),
    );
    let model = text(helm, "run-pods-model.js")?;
    t.check(
        "run pods e2e: the model's script and the end-to-end script agree on the first line of the answer, the probe file and the release file, and the keys the probe prints",
        model.says(&[
            "'RUNPODS-PROBE '",
            "/tmp/probe-' + name + '.out'",
            "until [ -f",
            "-ls=$(ls -a",
            "mirror-write",
            "run-pods-model: listening",
        ]) && script.says(&[
            "RUNPODS-PROBE a",
            "/tmp/probe-$2.out",
            "/tmp/release-",
            "peer0-ls",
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

/// The step asks of the pod the operator made what adam-rs's kind-run-pods.sh asks of the pod of its chart.
fn sandbox(script: &Doc, t: &mut Report) {
    t.check(
        "run pods e2e: the script has the sandbox step (4b): the pod's shape, the controls, the sandbox's emptiness, a commit through the socket, the vector with its control, the coder's own worktree in the sandbox's log, and the plain coder without any of it",
        script.has(&[r#"^step "4b\. the git sandbox of "#])
            && script.says(&[
                r#""$here/git-sandbox-vector.sh""#,
                r#"secrets5="token appkey modelkey bearer databaseurl""#,
                r#"finds_all "$work/marker.coder""#,
                r#"finds_none "$work/marker.sandbox""#,
                "tini -- adam-git-sandbox",
                "readOnlyRootFilesystem == true",
                "automountServiceAccountToken == false",
                "kube-api-access",
                "GIT_SANDBOX_SOCKET",
                r#""subcommand":"worktree""#,
                r#"no_sandbox "$work/plain-statefulset.json""#,
                r#"no_sandbox "$work/plain-statefulset.after.json""#,
                "for f in operator.log plain.log model.log coder-start.log sandbox.log",
            ]),
    );
}
