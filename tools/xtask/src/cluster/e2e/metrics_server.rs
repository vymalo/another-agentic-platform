//! metrics-server for the end-to-ends of the CPU guard: the release's own manifest, held by its SHA-256, and its image by digest.

use anyhow::{Context, Result, ensure};

use super::{MADE_BY, Run, checked, find, ok, run_kubectl};
use crate::cluster::{kubectl, undo};
use crate::util::Cmd;

/// *Verified 2026-12-18*: downloaded from the release's assets.
pub const URL: &str =
    "https://github.com/kubernetes-sigs/metrics-server/releases/download/v0.9.1/components.yaml";
pub const SHA256: &str = "3c7f57cdbee0f57fb0259a150e8f6d6cb4f29d72d1aa5dce8803151dd6d4c2a1";
/// The image that the manifest names, by its tag alone.
pub const IMAGE: &str = "registry.k8s.io/metrics-server/metrics-server:v0.9.1";
/// The digest of the tag's index. *Verified 2026-12-19* from two sources: the registry's `docker-content-digest` header, and the promoter
/// manifest of kubernetes/k8s.io (registry.k8s.io/images/k8s-staging-metrics-server/images.yaml).
pub const DIGEST: &str = "sha256:9b0ba1926e1d3089673f45461c3c1416109dea33b3ba3434048defd380df329b";
const API: &str = "apiservice/v1beta1.metrics.k8s.io";
const DEPLOYMENT: &str = "deployment/metrics-server";

/// Installs metrics-server, unless the cluster has a metrics API: that one is used and left alone.
pub(super) fn ensure_installed(run: &Run) -> Result<()> {
    if find(&[API])?.is_some_and(|api| !run.is_ours(&api)) {
        ok("the cluster already has a metrics API: it is used and left alone");
        return Ok(());
    }
    let file = run.work.path().join("metrics-server.yaml");
    let download = Cmd::new("curl")
        .args(["-sSfL", "--max-time", "60", "-o"])
        .arg(&file)
        .arg(URL);
    checked(&download, None).context("download the manifest of metrics-server")?;
    let sum = checked(&Cmd::new("sha256sum").arg(&file), None)?;
    ensure!(
        sum.split(' ').next() == Some(SHA256),
        "the manifest of metrics-server is not the one pinned: {sum}"
    );
    let manifest = pinned(&std::fs::read_to_string(&file)?)?;
    let label = format!("{MADE_BY}={}", run.test);
    let labelled = checked(
        &kubectl(&["label", "--local", "-f", "-", &label, "-o", "json"]),
        Some(&manifest),
    )?;
    checked(&kubectl(&["apply", "-f", "-"]), Some(&labelled))?;
    // kind's kubelets serve a certificate that the cluster does not trust: the usual flag for a throwaway cluster.
    let flag = r#"[{"op":"add","path":"/spec/template/spec/containers/0/args/-","value":"--kubelet-insecure-tls"}]"#;
    let system = |args: &[&str]| run_kubectl(&[&["-n", "kube-system"], args].concat());
    system(&["patch", DEPLOYMENT, "--type=json", "-p", flag])?;
    system(&["rollout", "status", DEPLOYMENT, "--timeout=300s"])?;
    run_kubectl(&["wait", "--for=condition=Available", "--timeout=300s", API])?;
    ok(format!(
        "metrics-server ({IMAGE}@{DIGEST}) is installed and its API is Available"
    ));
    Ok(())
}

/// The manifest with its one image by digest: a tag that is moved in the registry is not what runs.
fn pinned(manifest: &str) -> Result<String> {
    let (before, after) = (
        format!("image: {IMAGE}\n"),
        format!("image: {IMAGE}@{DIGEST}\n"),
    );
    ensure!(
        manifest.matches(&before).count() == 1 && manifest.matches("image: ").count() == 1,
        "the manifest of metrics-server does not name {IMAGE} as its one image"
    );
    Ok(manifest.replace(&before, &after))
}

/// Takes away what [`ensure_installed`] made: the objects with the test's label.
pub(super) fn remove(label: &str) {
    const KINDS: &str =
        "apiservice,deployment,service,serviceaccount,rolebinding,clusterrolebinding,clusterrole";
    undo(&kubectl(&[
        "-n",
        "kube-system",
        "delete",
        KINDS,
        "-l",
        label,
        "--ignore-not-found",
        "--wait=false",
    ]));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_one_image_is_by_digest() {
        let manifest = format!("a:\n  image: {IMAGE}\nb: c\n");
        let want = format!("a:\n  image: {IMAGE}@{DIGEST}\nb: c\n");
        assert_eq!(pinned(&manifest).unwrap(), want);
        assert!(pinned("a: b\n").is_err());
        assert!(pinned(&format!("{manifest}  image: another\n")).is_err());
    }
}
