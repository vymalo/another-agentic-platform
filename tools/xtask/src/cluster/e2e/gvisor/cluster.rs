//! The k3d cluster that has runsc, and why it is not a kind one.
//!
//! Inside a node that is a container, runsc's device cgroup is refused. In kind no setting reached the shim (K14b). In k3d the shim reads
//! its own file: containerd's runtime options name it (`ConfigPath`), and it says `ignore-cgroups`. The node also needs the WHOLE release
//! archive of gVisor in /usr/local/bin (single files are not published) and a containerd template that adds the runtime. The two arguments
//! for a user namespace (`KubeletInUserNamespace`, `conntrack-max-per-core=0`) are for a rootless Docker, and do no harm on another.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use super::*;

const NAME: &str = "aap-gvisor-404";
pub const CONTEXT: &str = "k3d-aap-gvisor-404";
const NODE: &str = "k3d-aap-gvisor-404-server-0";
/// *Verified 2026-11-27* (AD-067), as every digest here: the digest of the index of the tag, from its registry.
const K3S: &str = "rancher/k3s:v1.37.2-k3s1@sha256:21ea6e0fac4e3930c2ce8aa40ddd41a8b18cb3e9a0222c030dc005e7e88c4332";
/// k3d's helper image. k3d reads the variable, and the job prints the image that did run.
const TOOLS: &str = "ghcr.io/k3d-io/k3d-tools:5.9.0@sha256:c57abce697e66feeb826922718738fe186b47779312d49d4e51e6fb9b8a6f34d";
/// The gVisor release, and the SHA-512 of its archive. *Verified 2026-11-26*: the file `gvisor.tar.bz2.sha512` beside it, and computed.
pub const GVISOR: &str = "20261116";
const SHA512: &str = "c87d792d5842efb70c38ee822124cfe0821a547715e7abcf3f2b14997cd02784edaa0b91e238ec5c27a25a1b9e00bf98113398eb62a0778d8d20d4e222f8b0e0";
/// What k3s's local-path provisioner and the kubelet run when the coder's claim is made. *Verified 2026-12-20* in k3s v1.37.2+k3s1. They
/// are put in the node before, because a loaded runner was too slow to pull them in time (owner's decision of that day).
const NODE_IMAGES: [&str; 2] = [
    "rancher/mirrored-library-busybox:1.37.0@sha256:101b4afd76732482eff9b95cae5f94bcf295e521fbec4e01b69c5421f3f3f3e5",
    "rancher/mirrored-pause:3.10.2@sha256:f548e0e8e3dc1896ca956272154dde3314e8cc4fde0a57577ee9fa1c63f5baf4",
];
/// How long the provisioner waits for its helper pod, in seconds. Its default is 120.
const PROVISIONER: u64 = 300;
const RUNSC_TOML: &str = "[runsc_config]\n  ignore-cgroups = \"true\"\n";
/// k3s's own containerd configuration, and the runtime.
const CONTAINERD: &str = r#"{{ template "base" . }}

[plugins.'io.containerd.cri.v1.runtime'.containerd.runtimes.runsc]
  runtime_type = "io.containerd.runsc.v1"
  [plugins.'io.containerd.cri.v1.runtime'.containerd.runtimes.runsc.options]
    TypeUrl = "io.containerd.runsc.v1.options"
    ConfigPath = "/etc/containerd/runsc.toml"
"#;

fn docker(args: &[&str]) -> Cmd {
    Cmd::new("docker").args(args)
}

fn exists() -> Result<bool> {
    let clusters = checked(
        &Cmd::new("k3d").args(["cluster", "list", "--no-headers"]),
        None,
    )?;
    Ok(clusters
        .lines()
        .any(|line| line.split_whitespace().next() == Some(NAME)))
}

/// Makes the cluster, gives its kubeconfig to `test`, and deletes the cluster. The kubeconfig of whoever runs this is not touched.
pub fn with(test: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    ensure!(
        !exists()?,
        "a k3d cluster named {NAME} exists, and this run did not make it: it is not used. Delete it first (k3d cluster delete {NAME})"
    );
    let work = TempDir::new("gvisor")?;
    let files = work.path().to_path_buf();
    let _cleanup = Cleanup::new(move || {
        if exists().unwrap_or(true) {
            undo(&Cmd::new("k3d").args(["cluster", "delete", NAME]));
        }
        if setting("AAP_GVISOR_REMOVE_IMAGES", "") == "1" {
            undo(&docker(&["rmi", K3S, TOOLS]));
        }
        let _ = std::fs::remove_dir_all(&files);
    })?;
    step(&format!(
        "1. gVisor {GVISOR}, and a k3d cluster that has it"
    ));
    unpack(work.path())?;
    let kubeconfig = create(work.path())?;
    for image in NODE_IMAGES {
        checked(&docker(&["pull", "-q", image]), None)?;
        // The kubelet and the provisioner ask for the tag.
        let (tag, _) = image.split_once('@').context("a pin has a digest")?;
        checked(&docker(&["tag", image, tag]), None)?;
        import(tag, work.path())?;
    }
    if setting("OPERATOR_PULL_POLICY", "Never") == "Never" {
        let repository = setting("OPERATOR_IMAGE_REPOSITORY", "operator");
        let tag = setting("OPERATOR_IMAGE_TAG", "smoke");
        import(&format!("{repository}:{tag}"), work.path())?;
    }
    test(&kubeconfig)
}

/// The archive, from the network or from AAP_GVISOR_ARCHIVE, checked and unpacked.
fn unpack(work: &Path) -> Result<()> {
    let told = setting("AAP_GVISOR_ARCHIVE", "");
    let archive = if told.is_empty() {
        let url = format!(
            "https://storage.googleapis.com/gvisor/releases/release/{GVISOR}/x86_64/gvisor.tar.bz2"
        );
        let archive = work.join("gvisor.tar.bz2");
        let download = Cmd::new("curl")
            .args(["-sSfL", "--retry", "3", "-o"])
            .arg(&archive);
        checked(&download.arg(url), None)?;
        archive
    } else {
        root().join(told)
    };
    let sum = checked(&Cmd::new("sha512sum").arg(&archive), None)?;
    ensure!(
        sum.split_whitespace().next() == Some(SHA512),
        "the gVisor archive is not the pinned one: its SHA-512 is {sum}"
    );
    let files = work.join("gvisor");
    std::fs::create_dir(&files)?;
    let unpack = Cmd::new("tar")
        .arg("-xjf")
        .arg(&archive)
        .arg("-C")
        .arg(&files);
    checked(&unpack, None)?;
    for file in ["runsc", "containerd-shim-runsc-v1"] {
        ensure!(
            is_executable(&files.join(file)),
            "the archive has no {file}"
        );
    }
    std::fs::write(work.join("runsc.toml"), RUNSC_TOML)?;
    std::fs::write(work.join("config.toml.tmpl"), CONTAINERD)?;
    ok("the archive is the pinned one, and holds runsc and its shim");
    Ok(())
}

fn create(work: &Path) -> Result<PathBuf> {
    let facts = "Docker {{.ServerVersion}}, {{.SecurityOptions}}, cgroup {{.CgroupVersion}}, storage {{.Driver}}, kernel {{.KernelVersion}}";
    print!("{}", checked(&docker(&["info", "--format", facts]), None)?);
    // The tools container lives for a moment: only the daemon's events name its image.
    let events = docker(&["events", "--filter", "type=container", "--filter"])
        .args(["event=create", "--format", "{{.Actor.Attributes.image}}"])
        .background(&work.join("events"))?;
    std::thread::sleep(secs(2));
    let mount = |file: &str, at: &str| {
        let file = work.join(file);
        [
            "--volume".into(),
            format!("{}:{at}@server:*", file.display()),
        ]
    };
    let make = Cmd::new("k3d")
        .args(["cluster", "create", NAME, "--image", K3S])
        .args(["--servers", "1", "--agents", "0", "--no-lb"])
        .args(["--servers-memory", "6g"])
        .args([
            "--k3s-arg",
            "--kubelet-arg=feature-gates=KubeletInUserNamespace=true@server:*",
            "--k3s-arg",
            "--kube-proxy-arg=conntrack-max-per-core=0@server:*",
            "--k3s-arg",
            "--disable=traefik@server:*",
            "--k3s-arg",
            "--disable=metrics-server@server:*",
        ])
        .args(mount("gvisor", "/usr/local/bin"))
        .args(mount("runsc.toml", "/etc/containerd/runsc.toml"))
        .args(mount(
            "config.toml.tmpl",
            "/var/lib/rancher/k3s/agent/etc/containerd/config.toml.tmpl",
        ))
        .args([
            "--kubeconfig-update-default=false",
            "--kubeconfig-switch-context=false",
            "--wait",
            "--timeout",
            "300s",
        ])
        .env("K3D_IMAGE_TOOLS", TOOLS);
    let (code, out, err) = make.capture()?;
    ensure!(
        code == 0,
        "k3d could not make the cluster: {}",
        flat(&format!("{out}{err}"), 600)
    );
    std::thread::sleep(secs(1));
    let ran = events.printed()?;
    println!(
        "the images of the containers that k3d made: {} (the tools are pinned to {TOOLS})",
        flat(&ran, 1000)
    );
    let kubeconfig = work.join("kubeconfig");
    let access = checked(&Cmd::new("k3d").args(["kubeconfig", "get", NAME]), None)?;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&kubeconfig)?
        .write_all(access.as_bytes())?;
    ok("a k3d cluster of one server");
    Ok(kubeconfig)
}

/// Puts an image of this machine in the node's containerd. (`k3d image import` needs a container that reaches the Docker socket: a rootless
/// host refuses it, and on a hosted runner it left containerd hanging, ANR-962.)
fn import(image: &str, work: &Path) -> Result<()> {
    let file = work.join("image.tar");
    checked(&docker(&["save", "-o"]).arg(&file).arg(image), None)?;
    let into = docker(&["exec", "-i", NODE, "ctr", "--address"]).args([
        "/run/k3s/containerd/containerd.sock",
        "-n",
        "k8s.io",
        "images",
        "import",
        "-",
    ]);
    let (code, _, err) = into.feed(&std::fs::read(&file)?)?;
    ensure!(
        code == 0,
        "{image} was not imported into the node: {}",
        flat(&err, 400)
    );
    ok(format!("{image} is in the node"));
    Ok(())
}

/// The node and the cluster's own pods are ready, and the provisioner of claims is patient.
pub fn is_ready() -> Result<()> {
    let system = |args: &[&str]| run_kubectl(&[&["-n", "kube-system"], args].concat());
    let limit = secs(180);
    until(limit, POLL, "the node to be Ready", || {
        run_kubectl(&["wait", "--for=condition=Ready", "node", "--all"])
    })?;
    for deployment in ["deployment/coredns", "deployment/local-path-provisioner"] {
        until(limit, POLL, deployment, || {
            system(&["rollout", "status", deployment, "--timeout=10s"])
        })?;
    }
    let map = "configmap/local-path-config";
    let held = find(&["-n", "kube-system", map])?.with_context(|| format!("there is no {map}"))?;
    let config = held["data"]["config.json"].as_str().unwrap_or_default();
    let mut config: Value =
        serde_json::from_str(config).with_context(|| format!("read config.json of {map}"))?;
    config["cmdTimeoutSeconds"] = json!(PROVISIONER);
    let patch = json!({"data": {"config.json": config.to_string()}}).to_string();
    system(&["patch", map, "--type=merge", "-p", &patch])?;
    // It reads the file again by itself, some time later. A restart does it now.
    let provisioner = "deployment/local-path-provisioner";
    system(&["rollout", "restart", provisioner])?;
    system(&["rollout", "status", provisioner, "--timeout=180s"])?;
    print!("{}", run_kubectl(&["get", "nodes", "-o", "wide"])?);
    ok(format!(
        "the node is Ready, and the provisioner waits {PROVISIONER}s for its helper pod"
    ));
    Ok(())
}
