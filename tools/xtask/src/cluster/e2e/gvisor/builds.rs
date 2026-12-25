//! Rootless BuildKit and Podman in a run pod, and the time of one tiny build.
//!
//! They need `allowPrivilegeEscalation: true` and an Unconfined seccomp profile here, which the admission policy refuses. So each is tried
//! with the template's own security context, as the agent's account, and with a relaxed one, as the administrator.

use super::pods::push;
use super::*;

const BUILDKIT: &str = "docker.io/moby/buildkit:v0.30.0-rootless@sha256:d76eb1caecac5733ef7553c1e90a1b21f1bb218cd1142d3553de0747b4a14ba9";
/// An `-immutable` tag: quay.io builds the tag of the newest version again nearly every day, and drops the digest it had before.
const PODMAN_6: &str = "quay.io/podman/stable:v6.2.0-immutable@sha256:e0da0a3aba6b332587c693dc206efa2dd2888dde286c280ef852cbad72c0e701";
const PODMAN_5: &str = "quay.io/podman/stable:v5.8.9@sha256:f7a17ef911a2b9b866ada8a9426a07e29a6e4f8109ef8c0e0b7010c2541b4e49";
/// What the chart allows beside the run image and the agent's image.
pub const IMAGES: [&str; 3] = [BUILDKIT, PODMAN_6, PODMAN_5];

const BUILDCTL: &str =
    "buildctl-daemonless.sh build --frontend dockerfile.v0 --local context=. --local dockerfile=.";
const PODMAN: &str = "podman --storage-driver vfs --cgroup-manager=cgroupfs --events-backend=file";
/// The root file system of alpine, so that no build needs a network, and one step that works.
const DOCKERFILE: &str = "FROM scratch\nADD rootfs.tar /\nRUN find / -xdev -type f 2>/dev/null | head -n 3000 | xargs sha256sum > /sums.txt; cat /etc/alpine-release\n";

fn buildkit_build() -> String {
    format!(
        "cd /work/ctx && timeout 240 {BUILDCTL} --output type=tar,dest=/tmp/out.tar 2>&1 | tail -n 12; test -s /tmp/out.tar"
    )
}

fn podman_build() -> String {
    format!(
        "export HOME=/home/podman; cd /work/ctx && timeout 240 {PODMAN} build -t t1 . 2>&1 | tail -n 8; {PODMAN} image exists t1"
    )
}

/// Puts the files that the builds read on the claim, from a pod that runs alpine.
pub fn context(bench: &Bench, pod: &str) -> Result<()> {
    let files = "rm -rf /work/ctx && mkdir -p /work/ctx && cd / && { tar -cf /work/ctx/rootfs.tar bin etc lib sbin usr var 2>/dev/null; ls /work/ctx/rootfs.tar; }";
    bench
        .program(pod, files)
        .context("put the context of the builds on the claim")?;
    let write = ["-n", NAMESPACE, "exec", "-i", pod, "-c", "run", "--"];
    let write = kubectl(&write).args(["sh", "-c", "cat > /work/ctx/Dockerfile"]);
    checked(&write, Some(DOCKERFILE)).map(drop)
}

/// A pod in which one of the builders runs as the user 1000.
fn builder(bench: &Bench, name: &str, image: &str, runtime: Runtime, relaxed: bool) -> Value {
    let mut pod = bench.pod(name, image, runtime);
    let spec = &mut pod["spec"];
    if relaxed {
        spec["containers"][0]["securityContext"] = json!({"allowPrivilegeEscalation": true});
        spec["securityContext"]["seccompProfile"] = json!({"type": "Unconfined"});
    }
    for id in ["runAsUser", "runAsGroup", "fsGroup"] {
        spec["securityContext"][id] = json!(1000);
    }
    push(&mut spec["volumes"], json!({"name": "bk", "emptyDir": {}}));
    let container = &mut spec["containers"][0];
    push(
        &mut container["volumeMounts"],
        json!({"name": "bk", "mountPath": "/home/user/.local/share/buildkit"}),
    );
    for (name, value) in [
        ("BUILDKITD_FLAGS", "--oci-worker-no-process-sandbox"),
        ("PODMAN_IGNORE_CGROUPSV1_WARNING", "1"),
    ] {
        push(&mut container["env"], json!({"name": name, "value": value}));
    }
    pod
}

/// One builder, under one runtime.
struct Trial<'a> {
    bench: &'a Bench<'a>,
    label: &'a str,
    image: &'a str,
    relaxed: bool,
}

impl Trial<'_> {
    /// Starts the pod and runs the programs in it, up to the first that fails.
    fn runs(&self, runtime: Runtime, programs: &[&str]) -> Vec<Result<String>> {
        let name = format!("rp-build-{runtime}");
        let mut said = Vec::new();
        match self.start(&name, runtime) {
            Ok(()) => {
                for program in programs {
                    said.push(self.bench.program(&name, program));
                    if said.last().is_some_and(Result::is_err) {
                        break;
                    }
                }
            }
            Err(failed) => said.push(Err(failed.context("the pod did not start"))),
        }
        self.bench.delete(&[&name]);
        for outcome in &said {
            println!("     {}, {runtime}: {}", self.label, verdict(outcome));
        }
        said
    }

    fn start(&self, name: &str, runtime: Runtime) -> Result<()> {
        let pod = builder(self.bench, name, self.image, runtime, self.relaxed);
        if self.relaxed && runtime == Runtime::Runsc {
            match self.bench.may_create(&pod) {
                Ok(()) => self.bench.breach(format!(
                    "admission: {}: the account may make this relaxed pod",
                    self.label
                )),
                Err(refused) => println!(
                    "note {}: the policy refuses this pod to the account ({}); the administrator makes it",
                    self.label,
                    flat(&format!("{refused:#}"), 200)
                ),
            }
        }
        let by = if self.relaxed || runtime == Runtime::Runc {
            By::Administrator
        } else {
            By::Agent
        };
        self.bench.start(&pod, by)
    }

    /// Under runsc and under runc: a line of the summary for each program.
    fn compare(&self, programs: &[(&str, &str)]) -> Vec<String> {
        let texts: Vec<_> = programs.iter().map(|(_, program)| *program).collect();
        let sandboxed = self.runs(Runtime::Runsc, &texts);
        let control = self.runs(Runtime::Runc, &texts);
        let said = |outcomes: &[Result<String>], at: usize| {
            outcomes.get(at).map_or("not tried".into(), verdict)
        };
        programs
            .iter()
            .enumerate()
            .map(|(at, (what, _))| {
                format!(
                    "{}, {what}: {} [runc: {}]",
                    self.label,
                    said(&sandboxed, at),
                    said(&control, at)
                )
            })
            .collect()
    }
}

fn verdict(outcome: &Result<String>) -> String {
    match outcome {
        Ok(_) => "ok".into(),
        Err(failed) => format!("FAILED: {}", flat(&format!("{failed:#}"), 300)),
    }
}

fn trial<'a>(bench: &'a Bench, label: &'a str, image: &'a str, relaxed: bool) -> Trial<'a> {
    Trial {
        bench,
        label,
        image,
        relaxed,
    }
}

pub fn measure(bench: &Bench) {
    step("(c) rootless BuildKit and Podman under runsc, and under runc");
    let (buildkit, podman) = (buildkit_build(), podman_build());
    let run = format!(
        "export HOME=/home/podman; timeout 120 {PODMAN} run --rm --network=none t1 cat /etc/alpine-release 2>&1 | tail -n 6 | grep '^3\\.'"
    );
    let as_the_template = "with the template's security context";
    let mut lines = Vec::new();
    for (relaxed, how) in [(false, as_the_template), (true, "relaxed")] {
        let label = format!("BuildKit 0.30.0 {how}");
        lines.extend(trial(bench, &label, BUILDKIT, relaxed).compare(&[("build", &buildkit)]));
    }
    lines.extend(
        trial(bench, "Podman 6.2.0 relaxed", PODMAN_6, true).compare(&[("build", &podman)]),
    );
    lines.extend(
        trial(bench, "Podman 5.8.9 relaxed", PODMAN_5, true)
            .compare(&[("build", &podman), ("run --rm", &run)]),
    );
    let label = format!("Podman 5.8.9 {as_the_template}");
    let last = trial(bench, &label, PODMAN_5, false).runs(Runtime::Runsc, &[&podman]);
    lines.push(format!(
        "{label}, build: {}",
        last.first().map_or("not tried".into(), verdict)
    ));
    for line in lines {
        bench.record(format!("(c) {line}"));
    }
    step("(d) the time of one tiny build under runsc and under runc");
    match times(bench) {
        Ok(times) => bench.record(format!("(d) {times}")),
        Err(failed) => bench.record(format!("(d) the time of a build: NOT MEASURED: {failed:#}")),
    }
    for runtime in [Runtime::Runsc, Runtime::Runc] {
        match buildkit_times(bench, runtime) {
            Ok(times) => bench.record(format!(
                "(d) rootless BuildKit under {runtime}, the same Dockerfile, three runs in ms with those of kubectl exec: {times:?}"
            )),
            Err(failed) => bench.record(format!(
                "(d) the time of BuildKit under {runtime}: NOT MEASURED: {failed:#}"
            )),
        }
    }
    bench.delete(&["rp-time-runsc", "rp-time-runc"]);
}

/// Podman, with a clock inside the pod.
fn times(bench: &Bench) -> Result<String> {
    let pods =
        [Runtime::Runsc, Runtime::Runc].map(|runtime| (runtime, format!("rp-time-{runtime}")));
    for (runtime, name) in &pods {
        let pod = builder(bench, name, PODMAN_5, *runtime, true);
        bench.start(&pod, By::Administrator)?;
    }
    let [(_, runsc), (_, runc)] = &pods;
    let build = format!(
        "export HOME=/home/podman; cd /work/ctx && {PODMAN} build --no-cache --layers=false -t tt . && {PODMAN} rmi -f -a"
    );
    let three = format!(
        "for i in 1 2 3; do s=$(date +%s%N); ( {build} ) >/dev/null 2>&1 || exit; e=$(date +%s%N); echo $(( (e - s) / 1000000 )); done"
    );
    let time = |pod: &str| -> Result<Vec<u64>> {
        let printed = bench.program(pod, &three)?;
        let times: Vec<_> = printed.lines().map(str::parse).collect::<Result<_, _>>()?;
        ensure!(
            times.len() == 3 && !times.contains(&0),
            "{pod} measured {times:?} (does its clock tell nanoseconds?)"
        );
        Ok(times)
    };
    // The second round starts with the other: an effect of the order shows.
    let (mut sandboxed, mut control) = (time(runsc)?, time(runc)?);
    control.extend(time(runc)?);
    sandboxed.extend(time(runsc)?);
    Ok(compared(sandboxed, control))
}

fn compared(mut sandboxed: Vec<u64>, mut control: Vec<u64>) -> String {
    sandboxed.sort_unstable();
    control.sort_unstable();
    // The lower of the two in the middle.
    let median = |times: &[u64]| times[(times.len() - 1) / 2];
    let (runsc, runc) = (median(&sandboxed), median(&control));
    #[allow(clippy::cast_precision_loss)] // milliseconds
    let ratio = runsc as f64 / runc.max(1) as f64;
    format!(
        "one tiny build with Podman 5.8.9 (vfs), in a node that is a container, median of six in ms: runsc {runsc}, runc {runc} (runsc/runc = {ratio:.2}); all of runsc: {sandboxed:?}, all of runc: {control:?}"
    )
}

/// BuildKit's image has no clock finer than a second: this machine's is used.
fn buildkit_times(bench: &Bench, runtime: Runtime) -> Result<Vec<u128>> {
    let name = format!("rp-buildkit-{runtime}");
    let build = format!(
        "rm -f /tmp/o.tar; cd /work/ctx && {BUILDCTL} --no-cache --output type=tar,dest=/tmp/o.tar 2>&1 | tail -n 3; test -s /tmp/o.tar"
    );
    let pod = builder(bench, &name, BUILDKIT, runtime, true);
    let times = bench.start(&pod, By::Administrator).and_then(|()| {
        (0..3)
            .map(|_| {
                let start = Instant::now();
                bench.program(&name, &build)?;
                Ok(start.elapsed().as_millis())
            })
            .collect()
    });
    bench.delete(&[&name]);
    times
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_median_of_six_is_the_lower_of_the_two_in_the_middle() {
        let said = compared(vec![6, 1, 4, 30, 5, 2], vec![2; 6]);
        assert!(
            said.contains("runsc 4, runc 2 (runsc/runc = 2.00)"),
            "{said}"
        );
    }
}
