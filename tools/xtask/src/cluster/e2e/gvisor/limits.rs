//! Whether a pod's limits hold under runsc. Here its shim ignores cgroups, which is how it starts at all in such a node. runc is the
//! control: if it does not kill the pod either, the probe says nothing.

use super::*;

const HOLD: &str = r#"echo "memory.max: $(cat /sys/fs/cgroup/memory.max 2>&1 | head -n 1)"; x=$(head -c 268435456 /dev/zero | tr "\0" a); echo "held ${#x} bytes""#;
const LOOP: &str = r#"s=$(date +%s); i=0; while [ $i -lt 1500000 ]; do i=$((i+1)); done; echo "$(( $(date +%s) - s )) s""#;

pub fn measure(bench: &Bench) {
    step("(e) a pod's limits: 64Mi against 256 MiB held, and 100m of CPU against a busy loop");
    let hold = |runtime| {
        ends(bench, runtime, HOLD, "100m").map_or_else(|failed| not_run(&failed), |pod| how(&pod))
    };
    let (sandboxed, control) = (hold(Runtime::Runsc), hold(Runtime::Runc));
    bench.record(format!(
        "(e) limits.memory 64Mi, the pod tries to hold 256 MiB: runsc: {sandboxed}; runc: {control}"
    ));
    let took = |runtime, cpu| {
        ends(bench, runtime, LOOP, cpu)
            .map_or_else(|failed| not_run(&failed), |pod| flat(&pod.log, 80))
    };
    let both = |runtime| {
        format!(
            "{} with 100m and {} with 2",
            took(runtime, "100m"),
            took(runtime, "2")
        )
    };
    bench.record(format!(
        "(e) limits.cpu, the same loop: runsc: {}; runc: {}",
        both(Runtime::Runsc),
        both(Runtime::Runc)
    ));
}

struct Ended {
    pod: Value,
    log: String,
}

/// Runs a program to its end, in a pod with these limits.
fn ends(bench: &Bench, runtime: Runtime, program: &str, cpu: &str) -> Result<Ended> {
    let name = format!("rp-limits-{runtime}");
    let mut pod = bench.pod(&name, ALPINE, runtime);
    pod["spec"]["restartPolicy"] = json!("Never");
    let container = &mut pod["spec"]["containers"][0];
    container["command"] = json!(["sh", "-c", program]);
    // The template's other resources stay: the policy asks for the ephemeral storage.
    for kind in ["limits", "requests"] {
        container["resources"][kind]["memory"] = json!("64Mi");
        container["resources"][kind]["cpu"] = json!(cpu);
    }
    let by = match runtime {
        Runtime::Runsc => By::Agent,
        Runtime::Runc => By::Administrator,
    };
    let home = bench.run.home();
    let ended = bench.create(&pod, by).and_then(|()| {
        let resource = format!("pod/{name}");
        let pod = home.await_object(&resource, secs(240), "to end", |pod| {
            ["Succeeded", "Failed"]
                .iter()
                .any(|end| pod["status"]["phase"] == *end)
        })?;
        let log = home.kubectl(&["logs", &name, "-c", "run"])?;
        Ok(Ended { pod, log })
    });
    bench.delete(&[&name]);
    ended
}

fn how(ended: &Ended) -> String {
    let status = &ended.pod["status"];
    let end = list(&status["containerStatuses"])
        .find(|container| container["name"] == "run")
        .map_or(&Value::Null, |container| &container["state"]["terminated"]);
    format!(
        "{} (reason {}, exit code {}), log: {}",
        status["phase"].as_str().unwrap_or("?"),
        end["reason"].as_str().unwrap_or("?"),
        end["exitCode"],
        flat(&ended.log, 300)
    )
}

fn not_run(failed: &anyhow::Error) -> String {
    format!("NOT RUN: {}", flat(&format!("{failed:#}"), 300))
}
