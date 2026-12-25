//! Runs A, B and C: a pod each, with the run's own files and nothing else, and a quota that makes the third wait.

use regex_lite::Regex;

use super::pod::{Probe, none_left, work_mounts};
use super::*;

/// The extension that makes the coder say each step of a run in its stream.
const STEPS: &str = "https://agents.vymalo.com/a2a/extensions/steps/v1";
/// A repository on the coder's own volume, which run C works in, and a mirror of another that nobody works in.
const REPOSITORY: &str = "/work/seed/r1.git";
const OTHER_MIRROR: &str = "/work/git/example.test/p/other.git";
const WORKSPACES: &str = "/work/workspaces";

/// A run whose command waits in its pod.
pub struct Held<'a> {
    task: String,
    pub pod: RunPod<'a>,
    probe: Probe,
}

impl<'a> Held<'a> {
    /// Waits for the pod of a run in a scratch project, and holds it to what it has to be.
    fn of_a_scratch_project(
        agent: &Agent<'a>,
        run: &str,
        task: String,
        last: &str,
    ) -> Result<Self> {
        let pod = RunPod::ready(agent.run, CODER, &task)?;
        let object = pod.is_of_the_template(&task)?;
        // The run's directory, and on top of it the project's as a mount of its own: a name that the pod cannot change (adam-rs #133).
        let project = format!("{task}/iso-{run}");
        let own = [&task, &project].map(|d| format!("rw {WORKSPACES}/{d} <- workspaces/{d}"));
        let mounts = work_mounts(&object);
        ensure!(
            mounts == own,
            "the pod of run {run} mounts {mounts:?}, and not {own:?}"
        );
        let probe = pod.probe(run, last)?;
        probe.is("host", &pod.name)?;
        probe.is("uid", "10001")?;
        probe.is("pwd", &format!("{WORKSPACES}/{project}"))?;
        probe.is("work", "workspaces")?;
        probe.is("workspaces", &task)?;
        Ok(Self { task, pod, probe })
    }

    fn project(&self, name: &str) -> String {
        format!("{WORKSPACES}/{}/{name}", self.task)
    }

    /// Lets the command end, and waits for the run to complete with its output.
    fn finish(&self, agent: &Agent, run: &str) -> Result<()> {
        self.pod.release(run)?;
        self.completes(agent, run)
    }

    fn completes(&self, agent: &Agent, run: &str) -> Result<()> {
        let task = agent.ended(&self.task)?;
        task.is("COMPLETED")?;
        self.probe.is_in(run, &task.answer)?;
        let released = format!("released={run}");
        ensure!(
            task.answer.lines().any(|line| line.trim_end() == released),
            "the answer of the run {run} does not say that its command was released"
        );
        Ok(())
    }
}

fn is_on_the_volume(agent: &Agent, directory: &str) -> Result<()> {
    agent
        .exec(&["test", "-d", directory])
        .map(drop)
        .with_context(|| {
            format!("{directory} is not on the volume: that a pod does not see it proves nothing")
        })
}

fn asked(agent: &Agent, run: &str, want: &[u64]) -> Result<()> {
    let turns = turns(&agent.journal(MODEL)?, |entry| entry["run"] == run);
    ensure!(
        turns == want,
        "the model was asked the turns {turns:?} of run {run}, not {want:?}"
    );
    Ok(())
}

/// Run A, alone.
pub fn alone<'a>(agent: &Agent<'a>) -> Result<Held<'a>> {
    step("5. runs A and B: a pod each, and each sees only its own run");
    const SEED: &str = r#"set -eu
export HOME=/tmp GIT_CONFIG_GLOBAL=/dev/null GIT_AUTHOR_NAME=seed GIT_AUTHOR_EMAIL=seed@example.test GIT_COMMITTER_NAME=seed GIT_COMMITTER_EMAIL=seed@example.test
mkdir -p "${1%/*}" "${2%/*}"
git init -q --bare -b main "$1"
git init -q --bare -b main "$2"
git init -q -b main /tmp/seed
cd /tmp/seed
echo hi > README.md
git add README.md
git commit -qm seed
git push -q "$1" main
rm -rf /tmp/seed"#;
    agent
        .exec(&["sh", "-c", SEED, "sh", REPOSITORY, OTHER_MIRROR])
        .context("make the repositories of run C")?;
    ensure!(
        agent.journal(MODEL)?.is_empty(),
        "the model was asked before the first task"
    );
    let task = agent.send("[run:a] [hold:/tmp/release-a] Look around.")?;
    let a = Held::of_a_scratch_project(agent, "a", task, "envnames")?;
    let object = agent.run.home().read(&format!("pod/{}", a.pod.name))?;
    let said = object["metadata"]["annotations"]["adam.vymalo.com/workspace-mounts"]
        .as_str()
        .unwrap_or_default();
    ensure!(
        annotates(said, &[a.project(""), a.project("iso-a")]),
        "the annotation of A's mounts is {said}"
    );
    let variables: Vec<_> = a.probe.get("envnames").split(' ').collect();
    for name in [
        "GITHUB_TOKEN",
        "DATABASE_URL",
        "A2A_BEARER_TOKENS",
        "GITHUB_APP_ID",
        "GITHUB_APP_PRIVATE_KEY_PATH",
        "GITHUB_APP_OWNERS",
    ] {
        ensure!(
            !variables.contains(&name),
            "the command of run A has the variable {name}"
        );
    }
    asked(agent, "a", &[1, 2])?;
    ok(format!(
        "run A has the pod {}, which is the template's: its images by digest, no Secret and no token; its command ran there as 10001 in A's project, and /work holds A's run alone",
        a.pod.name
    ));
    Ok(a)
}

/// Whether the annotation says that the pod may write these directories, and nothing more. The line of a project may end with the
/// identity of its directory (` @…`).
fn annotates(said: &str, directories: &[String]) -> bool {
    let lines: Vec<_> = said.lines().collect();
    lines.len() == directories.len()
        && lines.iter().zip(directories).all(|(line, directory)| {
            let line = line.split(" @").next().unwrap_or_default();
            line == format!("rw {}", directory.trim_end_matches('/'))
        })
}

/// A and B hold their pods, and C waits for a slot.
pub struct Waiting<'a> {
    pub a: Held<'a>,
    b: Held<'a>,
    c: String,
    stream: Background,
}

impl<'a> Waiting<'a> {
    pub fn start(agent: &Agent<'a>, a: Held<'a>) -> Result<Self> {
        let of_a = a.project("iso-a");
        let task = agent.send(&format!(
            "[run:b] [hold:/tmp/release-b] [peer:{of_a}] Look around, and at {of_a}."
        ))?;
        let b = Held::of_a_scratch_project(agent, "b", task, "peer0-ls")?;
        ensure!(a.pod.name != b.pod.name, "two runs have one pod");
        b.probe.is("peer0", "absent")?;
        ensure!(
            b.probe
                .get("peer0-ls")
                .contains("No such file or directory"),
            "B listed A's project: {}",
            b.probe.get("peer0-ls")
        );
        is_on_the_volume(agent, &format!("{of_a}/.git"))?;
        ok(format!(
            "run B has a pod of its own ({}); A's project, which is on the volume, is absent from it",
            b.pod.name
        ));
        let (c, stream) = Self::a_third(agent, &a, &b)?;
        Ok(Self { a, b, c, stream })
    }

    fn a_third(agent: &Agent, a: &Held, b: &Held) -> Result<(String, Background)> {
        step("6. the quota: two pods, a third is refused, and run C waits for a slot");
        let (run, home) = (agent.run, agent.run.home());
        uses(run, "2")?;
        let refusal = a_third_pod(run)?;
        ok(format!(
            "a third pod of the run class is refused: {}",
            head(&refusal, 260)
        ));
        let text = format!(
            "[run:c] [repo:{REPOSITORY}] [hold:/tmp/release-c] [peer:{}] [peer:{}] [peer:{OTHER_MIRROR}] Work in {REPOSITORY}, and look around.",
            b.project("iso-b"),
            a.project("iso-a")
        );
        let stream = agent.stream(&text, STEPS)?;
        let said = until(
            secs(120),
            POLL,
            "run C to say that it waits for a slot",
            || {
                let said = stream.printed()?;
                ensure!(
                    said.contains("Waiting for a slot for the run's environment")
                        && said.contains("exceeded quota"),
                    "its stream says {}",
                    &said[said.len().saturating_sub(400)..]
                );
                Ok(said)
            },
        )?;
        let c = task_of(&said).context("the stream of run C names no task")?;
        ensure!(
            RunPod::find(run, CODER, &c)?.is_none(),
            "run C has a pod although the quota is used up"
        );
        let pods = run_pods(run, CODER)?.len();
        ensure!(pods == 2, "{CODER} has {pods} run pods, and not 2");
        agent.task(&c)?.is("WORKING")?;
        asked(agent, "c", &[1, 2])?;
        home.read(&format!("resourcequota/{CODER}-run-pods"))?;
        ok(
            "run C says in its stream that it waits for a slot, with the API server's words; it is working, has no pod, and its command ran nowhere",
        );
        Ok((c, stream))
    }

    /// A is released: its pod goes, and C gets the slot. Then B and C end too.
    pub fn finish(self, agent: &Agent) -> Result<()> {
        step("8. A ends: its pod goes with its run, C gets the slot, and sees only its own files");
        self.a.finish(agent, "a")?;
        gone(agent.run.home(), &format!("pod/{}", self.a.pod.name))?;
        ok(
            "run A completes, its answer holds every line that its command wrote, and its pod is gone",
        );
        let c = self.with_a_repository(agent)?;
        // The model was given the output of the command that ran in a pod.
        let journal = json!(agent.journal(MODEL)?).to_string();
        ensure!(
            journal.contains("host=adam-run-"),
            "no tool result that the model received names a run pod"
        );
        self.b.pod.release("b")?;
        c.pod.release("c")?;
        self.b.completes(agent, "b")?;
        c.completes(agent, "c")?;
        agent
            .run
            .seen
            .borrow_mut()
            .push_str(&self.stream.printed()?);
        none_left(agent.run, CODER)?;
        uses(agent.run, "0")?;
        for run in ["a", "b", "c"] {
            asked(agent, run, &[1, 2, 3])?;
        }
        ok(
            "runs B and C complete with the output of their commands; no run pod is left, the quota counts none, and the model was asked each turn of each run once",
        );
        Ok(())
    }

    /// Run C in its pod: its worktree, and its repository's mirror, which it can read and not write.
    fn with_a_repository(&self, agent: &Agent<'a>) -> Result<Held<'a>> {
        let task = self.c.clone();
        let pod = RunPod::ready(agent.run, CODER, &task)?;
        let object = pod.is_of_the_template(&task)?;
        let probe = pod.probe("c", "status")?;
        let c = Held { task, pod, probe };
        c.probe.is("host", &c.pod.name)?;
        c.probe.is("pwd", &c.project("r1"))?;
        c.probe.is("workspaces", &c.task)?;
        c.probe.is("work", "git workspaces")?;
        c.probe.is("git", "local")?;
        for (key, form) in [
            ("mirrors", r"^/work/git/local/[0-9a-f]{16}/r1\.git$"),
            ("status", r"^## agent/[0-9a-f]{8}"),
            ("mirror-write", "Read-only file system"),
        ] {
            let said = c.probe.get(key);
            ensure!(
                Regex::new(form)?.is_match(said),
                "the command of run C says {key}={said}"
            );
        }
        for peer in ["peer0", "peer1", "peer2"] {
            c.probe.is(peer, "absent")?;
        }
        is_on_the_volume(agent, OTHER_MIRROR)?;
        is_on_the_volume(agent, &format!("{}/.git", self.b.project("iso-b")))?;
        only_its_own(&work_mounts(&object), &c.task)?;
        ok(format!(
            "run C got the slot of A, and the pod {}: its own worktree, where git works, and its mirror read-only; the project of B and the other mirror, both on the volume, are absent from it",
            c.pod.name
        ));
        Ok(c)
    }
}

/// The mounts of a run with a repository: its directory and its worktree's, its mirror read-only, and what git writes for the worktree
/// below the mirror.
fn only_its_own(mounts: &[String], task: &str) -> Result<()> {
    let own = [task.to_string(), format!("{task}/r1")]
        .map(|d| format!("rw {WORKSPACES}/{d} <- workspaces/{d}"));
    let mirror =
        Regex::new(r"^ro /work/git/local/[0-9a-f]{16}/r1\.git <- git/local/[0-9a-f]{16}/r1\.git$")?;
    let below = Regex::new(r"^(ro|rw) /work/git/local/[0-9a-f]{16}/r1\.git")?;
    let has_mirror = mounts.iter().any(|mount| mirror.is_match(mount));
    let other = mounts
        .iter()
        .find(|mount| !own.contains(mount) && !below.is_match(mount));
    ensure!(
        own.iter().all(|mount| mounts.contains(mount)) && has_mirror && other.is_none(),
        "the pod of run C mounts {mounts:?}"
    );
    Ok(())
}

/// The first task that a stream of server-sent events names.
fn task_of(stream: &str) -> Option<String> {
    let events = stream
        .lines()
        .filter_map(|line| line.strip_prefix("data: "));
    events
        .filter_map(|event| serde_json::from_str::<Value>(event).ok())
        .find_map(|event| {
            let result = &event["result"];
            let id = result["task"]["id"].as_str();
            id.or(result["statusUpdate"]["taskId"].as_str())
                .map(String::from)
        })
}

/// Waits until the quota counts this many pods.
fn uses(run: &Run, pods: &str) -> Result<()> {
    let quota = format!("resourcequota/{CODER}-run-pods");
    run.home()
        .await_object(
            &quota,
            secs(60),
            &format!("to count {pods} pods"),
            |quota| quota["status"]["used"]["pods"] == pods,
        )
        .map(drop)
}

/// An administrator's pod of the run class, which the guard does not judge: the quota refuses it. Gives the refusal.
fn a_third_pod(run: &Run) -> Result<String> {
    let name = "e2e-quota-probe";
    let pod = json!({
        "apiVersion": "v1", "kind": "Pod",
        "metadata": {"name": name, "labels": {MADE_BY: run.test}},
        "spec": {
            "priorityClassName": CLASS, "automountServiceAccountToken": false,
            "containers": [{"name": "probe", "image": pinned_image(AGENTS)?, "resources": {"limits": {"memory": "8Mi"}}}],
        },
    });
    let create = kubectl(&["-n", run.namespace, "create", "-f", "-"]);
    let (code, _, refusal) = create.feed(pod.to_string().as_bytes())?;
    if code == 0 {
        undo(&kubectl(&[
            "-n",
            run.namespace,
            "delete",
            "pod",
            name,
            "--wait=false",
        ]));
        bail!("a third pod of the run class was admitted, although the quota allows two");
    }
    ensure!(
        refusal.contains("exceeded quota") && refusal.contains(&format!("{CODER}-run-pods")),
        "a third pod was refused, but not for the quota: {refusal}"
    );
    Ok(refusal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_names_its_task_in_either_form() {
        let task = r#"data: {"result": {"task": {"id": "t1"}}}"#;
        let update = r#"data: {"result": {"statusUpdate": {"taskId": "t2"}}}"#;
        assert_eq!(task_of(&format!(": hi\n{task}\n{update}\n")).unwrap(), "t1");
        assert_eq!(task_of(&format!("{update}\ndata: {{\"res")).unwrap(), "t2");
        assert!(task_of("data: {}\n").is_none());
    }

    #[test]
    fn the_annotation_names_the_directories_and_no_other() {
        let own = ["/w/t/".to_string(), "/w/t/iso-a".to_string()];
        assert!(annotates("rw /w/t\nrw /w/t/iso-a @1:2\n", &own));
        assert!(annotates("rw /w/t\nrw /w/t/iso-a", &own));
        assert!(!annotates("rw /w/t\nrw /w/t/iso-a\nrw /w/u", &own));
        assert!(!annotates("rw /w/t\nro /w/t/iso-a", &own));
    }

    #[test]
    fn a_mount_of_another_run_or_a_mirror_that_can_be_written_is_found() {
        let mirror = "/work/git/local/0123456789abcdef/r1.git";
        let mounts = |mode: &str, more: &[&str]| -> Vec<String> {
            let own = [
                "rw /work/workspaces/t <- workspaces/t".to_string(),
                "rw /work/workspaces/t/r1 <- workspaces/t/r1".to_string(),
                format!("{mode} {mirror} <- git/local/0123456789abcdef/r1.git"),
                format!(
                    "rw {mirror}/worktrees/r1 <- git/local/0123456789abcdef/r1.git/worktrees/r1"
                ),
            ];
            own.into_iter()
                .chain(more.iter().map(|m| (*m).into()))
                .collect()
        };
        assert!(only_its_own(&mounts("ro", &[]), "t").is_ok());
        assert!(only_its_own(&mounts("rw", &[]), "t").is_err());
        let other = "rw /work/workspaces/u <- workspaces/u";
        assert!(only_its_own(&mounts("ro", &[other]), "t").is_err());
        assert!(only_its_own(&mounts("ro", &[])[1..], "t").is_err());
    }
}
