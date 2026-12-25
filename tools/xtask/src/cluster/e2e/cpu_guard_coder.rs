//! The CPU guard of run pods with the REAL coder (plat Q213): the half that cpuguard-e2e does not show, that the coder flags a run.
//!
//! Two runs hold a pod each while the model holds its answer for minutes, so no tool is in use. One left busy loops in its pod. It shows:
//!
//! - The coder has the guard's numbers of the chart. Its account reads from the real metrics API that the busy pod is over its budget.
//! - The coder logs `run_pod_flagged` for that pod alone, while the run is working, by the window of the numbers.
//! - A flag stops nothing: both runs complete, and the coder asked the model for each turn once.
//!
//! It does not prove: the stop (`action: stop`: the tests of adam-rs do), a real miner, or the counter of the guard's samples.
//!
//! The idle sweep of the coder is off here (`runPods.idleSecs=0`): it would delete a quiet pod before the guard's window of 180 s ends.
//! No threshold of the guard is lowered: the values are the smallest that its bounds allow.

use super::adam::{container, pinned_image, supported_cluster, turns, variable};
use super::run_pods::{self, CODER, MODEL, RunPod};
use super::*;

const NAMESPACE: &str = "aap-e2e-cpuguardcoder";
/// The numbers of cpuguard.values.yaml, as the coder reads them.
const GUARD: [(&str, &str); 8] = [
    ("RUN_POD_CPU_GUARD", "true"),
    ("RUN_POD_CPU_GUARD_ACTION", "flag"),
    ("RUN_POD_CPU_GUARD_SOURCE", "metrics-api"),
    ("RUN_POD_CPU_GUARD_QUIET_SECS", "60"),
    ("RUN_POD_CPU_GUARD_SUSTAINED_SECS", "120"),
    ("RUN_POD_CPU_GUARD_HIGH_FRACTION", "0.8"),
    ("RUN_POD_CPU_GUARD_SAMPLE_SECS", "10"),
    ("RUN_POD_CPU_GUARD_WARMUP_SECS", "0"),
];
const QUIET: u64 = 60;
const SUSTAINED: u64 = 120;
/// Busy loops of the run `burn`: the size class gives the pod two cores, so four reach all of it.
const LOOPS: u64 = 4;
const FLAGGED: &str = "run_pod_flagged";
/// The coder gives up on a model that is silent for this long, and asks again.
const SILENCE: u64 = 120;

pub fn run() -> Result<()> {
    let stall: u64 = setting("STALL_SECS", "420")
        .parse()
        .context("STALL_SECS is not a number of seconds")?;
    ensure!(
        stall >= QUIET + SUSTAINED,
        "STALL_SECS={stall} is shorter than the guard's window of {} s: the test would prove nothing",
        QUIET + SUSTAINED
    );
    throwaway_cluster(&["kubectl", "helm", "curl", "sha256sum", "openssl"])?;
    let run = Run::new("cpuguard-coder-e2e", NAMESPACE)?;
    let test = || {
        step("0. the cluster");
        let image = pinned_image("run-pods.yaml")?;
        supported_cluster()?;
        let keys = run_pods::prepare(&run)?;
        with_the_guard(&run)?;
        a_coder_with_its_numbers(&run, &image)?;
        let coder = run_pods::coder(&run, &keys);
        let runs = Runs::start(&coder, stall)?;
        runs.are_flagged_as_they_should(stall)?;
        runs.complete(stall)?;
        run.holds_no_secret(&[
            run.only_operator_log()?,
            coder_log(&run)?,
            log_of(&run, MODEL, "run-pods-model: listening")?,
        ])?;
        ok(
            "no secret value and no panic is in an answer, or in the log of the operator, of the coder or of the model",
        );
        Ok(())
    };
    run.go(|| test().inspect_err(|_| run_pods::diagnostics(&run)))?;
    println!(
        "\nThe coder flagged the run pod that burned its CPU with no tool in use, and no other"
    );
    Ok(())
}

fn with_the_guard(run: &Run) -> Result<()> {
    step("2. metrics-server, and the operator with run pods and the CPU guard");
    metrics_server::ensure_installed(run)?;
    run.label_nodes()?;
    let guard = root().join("deploy/operator/tests/e2e/cpuguard.values.yaml");
    run.install(
        "run-pods.values.yaml",
        &[
            "-f",
            &guard.to_string_lossy(),
            "--set",
            "runPods.idleSecs=0",
        ],
    )?;
    run_pods::operator_is_ready(run)?;
    ok("the operator is Ready with run pods and the guard on, and the idle sweep off");
    Ok(())
}

fn a_coder_with_its_numbers(run: &Run, image: &str) -> Result<()> {
    step("3. the scripted model, and the real coder with the guard's numbers");
    run_pods::start_model(run, image)?;
    let took = run_pods::start_agent(run, CODER)?;
    let set = run.home().read(&format!("statefulset/{CODER}"))?;
    let agent = container(&set["spec"]["template"]["spec"], "agent")?;
    for (name, want) in GUARD {
        let value = &variable(agent, name)["value"];
        ensure!(
            value == want,
            "{name} of the coder is {value}, and not {want}"
        );
    }
    run.account_may(CODER, &[(&["list", "pods.metrics.k8s.io"], true)])?;
    ok(format!(
        "{CODER} is Ready after {}s with the guard's numbers, and its account may list the metrics of pods",
        took.as_secs()
    ));
    Ok(())
}

fn coder_log(run: &Run) -> Result<String> {
    let own = "a run's commands run in a pod of its own";
    run.home().log(&format!("{CODER}-0"), "agent", own)
}

/// The two runs, each with its task and its pod.
struct Runs<'a> {
    coder: &'a adam::Agent<'a>,
    burn: (String, RunPod<'a>),
    calm: (String, RunPod<'a>),
}

impl<'a> Runs<'a> {
    fn start(coder: &'a adam::Agent<'a>, stall: u64) -> Result<Self> {
        step(&format!(
            "4. two runs hold their pods with no tool in use for {stall}s: burn, with {LOOPS} busy loops, and calm"
        ));
        let burn = coder.send(&format!("[run:burn] [burn:{LOOPS}] [stall:{stall}] Wait."))?;
        let calm = coder.send(&format!("[run:calm] [stall:{stall}] Wait."))?;
        let burning = RunPod::ready(coder.run, CODER, &burn)?;
        let idle = RunPod::ready(coder.run, CODER, &calm)?;
        ensure!(burning.name != idle.name, "the two runs have the same pod");
        // The model holds its answer in turn 3, which it is asked for when the command of turn 2 returned.
        until(secs(180), POLL, "both runs to wait for the model", || {
            let journal = coder.journal(MODEL)?;
            for run in ["burn", "calm"] {
                let turns = turns(&journal, |entry| entry["run"] == run);
                ensure!(turns == [1, 2, 3], "{run} is at the turns {turns:?}");
            }
            Ok(())
        })?;
        let (hot, cold) = cpu_guard::over_and_under(coder.run, &burning.name, &idle.name)?;
        ok(format!(
            "both runs wait for the model; read as the coder's account, the pod of burn is at {hot:.2} of its CPU limit and that of calm at {cold:.2}"
        ));
        Ok(Self {
            coder,
            burn: (burn, burning),
            calm: (calm, idle),
        })
    }

    fn are_flagged_as_they_should(&self, stall: u64) -> Result<()> {
        step("5. the coder flags the pod of burn while the run is working, and no other");
        let ((task, burning), (_, idle)) = (&self.burn, &self.calm);
        let run = self.coder.run;
        // The end of the run ends the wait.
        let flag = until(secs(stall + 60), POLL, "the coder to flag a pod", || {
            let log = coder_log(run)?;
            if let Some(line) = log.lines().find(|line| line.contains(FLAGGED)) {
                return Ok(Ok(line.to_string()));
            }
            let task = self.coder.task(task)?;
            if task.is("WORKING").is_err() {
                return Ok(Err(anyhow!("burn ended ({}) before a flag", task.state)));
            }
            bail!("no line has {FLAGGED}")
        })??;
        self.coder.task(task)?.is("WORKING")?;
        run.home()
            .read(&format!("pod/{}", burning.name))
            .context("a flag deletes nothing")?;
        let (window, quiet) = flag_of(&flag, &burning.name)?;
        only_flags(&coder_log(run)?, &idle.name)?;
        ok(format!(
            "the coder flagged {} (rule R1, action flag, from the metrics API, a window of {window}s, quiet for {quiet}s) while the run was working; the pod is still there, and that of calm is not flagged",
            burning.name
        ));
        Ok(())
    }

    fn complete(&self, stall: u64) -> Result<()> {
        step("6. a flag stops nothing: both runs complete");
        let limit = secs(stall + 180);
        for (name, (task, _), loops) in [("burn", &self.burn, LOOPS), ("calm", &self.calm, 0)] {
            let task = self.coder.ended_in(task, limit)?;
            task.is("COMPLETED")?;
            ensure!(
                task.answer.contains(&format!("RUNPODS-STALL {name}"))
                    && task.answer.contains(&format!("burners={loops}")),
                "the answer of {name} is not the model's, with {loops} loops: {}",
                head(&task.answer, 500)
            );
        }
        let journal = self.coder.journal(MODEL)?;
        for run in ["burn", "calm"] {
            let turns = turns(&journal, |entry| entry["run"] == run);
            ensure!(
                turns == [1, 2, 3],
                "the model was asked the turns {turns:?} of {run}: did the coder give up on an answer that was held?"
            );
            let held = journal.iter().find(|e| e["run"] == run && e["step"] == 3);
            was_held(held.unwrap_or(&Value::Null), stall)
                .with_context(|| format!("the answer that the model held for {run}"))?;
        }
        until(
            secs(180),
            POLL,
            "the run pods to go with their runs",
            || {
                let left = run_pods::run_pods(self.coder.run, CODER)?.len();
                ensure!(left == 0, "{left} are still there");
                Ok(())
            },
        )?;
        only_flags(&coder_log(self.coder.run)?, &self.calm.1.name)?;
        ok(format!(
            "both runs are COMPLETED, the model held each answer for {stall}s and was asked for each turn once, and the pods went with their runs"
        ));
        Ok(())
    }
}

/// The coder stopped no run, and flagged no pod of this name.
fn only_flags(log: &str, calm: &str) -> Result<()> {
    ensure!(
        !log.contains("run_pod_stopped"),
        "the coder stopped a run: the action is flag"
    );
    let wrong = log
        .lines()
        .find(|line| line.contains(FLAGGED) && line.contains(calm));
    ensure!(
        wrong.is_none(),
        "the coder flagged the pod that burns nothing: {wrong:?}"
    );
    Ok(())
}

/// What a flag says of a pod: its window and how long the pod was quiet, in seconds.
fn flag_of(line: &str, pod: &str) -> Result<(u64, u64)> {
    for wanted in [pod, "R1", "flag", "metrics-api"] {
        ensure!(
            line.contains(wanted),
            "the flag does not name {wanted}: {line}"
        );
    }
    let number = |key: &str, least: u64| {
        let seconds = number_after(line, key).with_context(|| format!("no {key} in {line}"))?;
        ensure!(
            seconds >= least,
            "{key} is {seconds}, under {least}: {line}"
        );
        Ok(seconds)
    };
    Ok((
        number("window_secs", SUSTAINED)?,
        number("quiet_secs", QUIET)?,
    ))
}

/// The first number after a key, whatever stands between them.
fn number_after(line: &str, key: &str) -> Option<u64> {
    let (_, rest) = line.split_once(key)?;
    let digits = rest.trim_start_matches(|c: char| !c.is_ascii_digit());
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    digits[..end].parse().ok()
}

/// The model held a streamed answer for the whole time, and was never silent for so long that the coder gives up.
fn was_held(entry: &Value, stall: u64) -> Result<()> {
    let held = &entry["stall"];
    let number = |key: &str| held[key].as_u64();
    ensure!(
        entry["stream"] == true
            && number("requestedSecs") == Some(stall)
            && number("heldSecs") >= Some(stall - 2)
            && number("maxGapSecs").is_some_and(|gap| gap < SILENCE)
            && number("keepalives") >= Some(10),
        "it was not streamed, held for {stall}s and kept alive: {held}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::adam::names;
    use super::*;

    #[test]
    fn the_values_have_the_numbers_of_the_test() {
        names(
            "cpuguard.values.yaml",
            &[
                "action: flag",
                "sampleSecs: 10",
                "highFraction: 0.8",
                &format!("quietSecs: {QUIET}"),
                &format!("sustainedSecs: {SUSTAINED}"),
                "warmupSecs: 0",
            ],
        );
        let number = |name: &str| GUARD.iter().find(|(n, _)| *n == name).unwrap().1;
        assert_eq!(number("RUN_POD_CPU_GUARD_QUIET_SECS"), QUIET.to_string());
        assert_eq!(
            number("RUN_POD_CPU_GUARD_SUSTAINED_SECS"),
            SUSTAINED.to_string()
        );
    }

    #[test]
    fn a_flag_names_the_pod_and_a_window_that_is_long_enough() {
        let line = |window: u64| {
            format!(
                r#"WARN event="run_pod_flagged" rule="R1" pod=p1 window_secs={window} quiet_secs: "61" action="flag" source="metrics-api""#
            )
        };
        assert_eq!(flag_of(&line(120), "p1").unwrap(), (120, 61));
        assert!(flag_of(&line(119), "p1").is_err());
        assert!(flag_of(&line(120), "p2").is_err());
        assert_eq!(number_after("a_secs", "a_secs"), None);
    }

    #[test]
    fn a_stop_or_a_flag_of_the_calm_pod_is_found() {
        assert!(only_flags("run_pod_flagged pod=burn\nother calm", "calm").is_ok());
        assert!(only_flags("run_pod_flagged pod=calm", "calm").is_err());
        assert!(only_flags("run_pod_stopped pod=burn", "calm").is_err());
    }

    #[test]
    fn an_answer_with_a_long_silence_was_not_held() {
        let entry = |gap: u64, held: u64| {
            json!({"stream": true, "stall": {
                "requestedSecs": 180, "heldSecs": held, "maxGapSecs": gap, "keepalives": 11,
            }})
        };
        assert!(was_held(&entry(15, 180), 180).is_ok());
        assert!(was_held(&entry(120, 180), 180).is_err());
        assert!(was_held(&entry(15, 100), 180).is_err());
        assert!(was_held(&Value::Null, 180).is_err());
    }
}
