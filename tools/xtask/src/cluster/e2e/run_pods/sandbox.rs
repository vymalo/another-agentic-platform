//! The git sandbox of a coder with run pods (D15d): the coder's own git runs in a container of its own, where no secret can be read.
//!
//! A repository may name a program in its configuration, which git then runs. The vector makes such a repository. It is added twice:
//! through the sandbox, and, as the control, by plain git in the coder's container, where the program does read every secret.

use super::objects::is_confined;
use super::*;

const SANDBOX: &str = "git-sandbox";
const SOCKET: &str = "/run/git-sandbox/git.sock";
const ACCOUNT: &str = "/var/run/secrets/kubernetes.io/serviceaccount";
const APP_KEY: &str = "/var/run/secrets/github-app/private-key.pem";
/// adam-rs's own script, vendored byte for byte.
const VECTOR: &str = "deploy/operator/tests/e2e/git-sandbox-vector.sh";

/// The secrets of the coder's container, by name: a failure says the name, never the value.
struct Secrets(Vec<(&'static str, Vec<String>)>);

impl Secrets {
    fn new(keys: &Keys, token: String) -> Self {
        Self(vec![
            ("account's token", vec![token]),
            ("App's key", keys.app_lines().map(String::from).collect()),
            ("model's key", vec![keys.model.clone()]),
            ("A2A bearer", vec![keys.bearer.clone()]),
            ("database's URI", vec![database(NAMESPACE, "coder")]),
        ])
    }

    /// The names of those that a text holds.
    fn held_by(&self, text: &str) -> Vec<&str> {
        self.0
            .iter()
            .filter(|(_, lines)| lines.iter().any(|line| text.contains(line)))
            .map(|(name, _)| *name)
            .collect()
    }

    fn are_not_in(&self, text: &str, what: &str) -> Result<()> {
        let held = self.held_by(text);
        ensure!(held.is_empty(), "{what} holds the {}", held.join(", the "));
        Ok(())
    }

    /// The control of [`Self::are_not_in`].
    fn are_all_in(&self, text: &str, what: &str) -> Result<()> {
        let held = self.held_by(text);
        ensure!(
            held.len() == self.0.len(),
            "{what} holds only {held:?}: that the sandbox's lacks them would prove nothing"
        );
        Ok(())
    }
}

/// One of the two containers.
#[derive(Clone, Copy)]
struct Inside<'a>(&'a Agent<'a>, &'static str);

impl Inside<'_> {
    fn exec(&self, command: &[&str]) -> Result<String> {
        self.0.run.home().exec(&self.0.pod, self.1, command)
    }

    /// A script for the shell of the container, with its arguments.
    fn sh(&self, script: &str, args: &[&str]) -> Result<String> {
        self.exec(&[&["sh", "-c", script, "sh"], args].concat())
    }

    /// The pid and the command line of every process that the container sees.
    fn processes(&self) -> Result<String> {
        const LIST: &str = r#"for p in /proc/[0-9]*; do printf "%s " "${p#/proc/}"; tr "\0" " " < "$p/cmdline"; echo; done"#;
        self.sh(LIST, &[])
    }

    /// Where the container has something mounted.
    fn mounts(&self) -> Result<Vec<String>> {
        let table = self.exec(&["cat", "/proc/self/mountinfo"])?;
        let place = |line: &str| line.split(' ').nth(4).map(String::from);
        Ok(table.lines().filter_map(place).collect())
    }
}

pub fn holds(agent: &Agent, image: &str, keys: &Keys) -> Result<()> {
    step("4b. the git sandbox: the coder's own git runs where no secret can be read");
    let pod = agent.run.home().read(&format!("pod/{}", agent.pod))?;
    has_its_shape(&pod, image)?;
    ok(
        "the pod mounts no token by itself and shares no process namespace; the sandbox is a native sidecar on the coder's image, confined, with the work volume, its socket and its /tmp and nothing else; only the coder's container mounts what carries a credential",
    );

    let (coder, sandbox) = (Inside(agent, "agent"), Inside(agent, SANDBOX));
    let token = coder.exec(&["cat", &format!("{ACCOUNT}/token")])?;
    ensure!(
        !token.trim().is_empty(),
        "the coder's container has an empty token"
    );
    let secrets = Secrets::new(keys, token.trim().into());
    the_coder_has_them(coder, keys)?;
    the_sandbox_has_none(coder, sandbox, &secrets)?;
    a_commit_through_the_socket(coder, sandbox)?;
    a_program_that_the_repository_names(coder, &secrets)?;
    let log = agent
        .run
        .home()
        .log(&agent.pod, SANDBOX, r#""subcommand":"add""#)?;
    ensure!(
        log.contains(r#""subcommand":"commit""#),
        "the sandbox's log has no line for the commit that it ran"
    );
    secrets.are_not_in(&log, "the sandbox's log")?;
    ok("the sandbox's log names the commands that it ran, and holds no secret");
    coder.exec(&["rm", "-rf", CHECK, BASE, COPY]).map(drop)
}

/// The log of the sandbox after the runs: the coder's own git for a worktree went through it.
pub fn log_of_the_runs(run: &Run) -> Result<String> {
    let log = run
        .home()
        .log(&format!("{CODER}-0"), SANDBOX, r#""message":"git command""#)?;
    ensure!(
        log.contains(r#""subcommand":"worktree""#),
        "the sandbox ran no `git worktree`, although a run worked in one: the coder's own git did not go through it"
    );
    ok(
        "the sandbox's log holds the commands that the coder itself ran for the run with a repository, a worktree among them",
    );
    Ok(log)
}

/// The containers of a pod, the sidecars included.
fn containers(pod: &Value) -> impl Iterator<Item = &Value> {
    list(&pod["containers"]).chain(list(&pod["initContainers"]))
}

/// Whether a volume carries a credential, or could.
fn carries(volume: &Value) -> bool {
    ["secret", "projected", "configMap", "downwardAPI"]
        .iter()
        .any(|kind| volume.get(kind).is_some())
}

/// Where a container mounts a volume.
fn mounted<'a>(container: &'a Value, volume: &str) -> Vec<&'a str> {
    list(&container["volumeMounts"])
        .filter(|mount| mount["name"] == volume)
        .filter_map(|mount| mount["mountPath"].as_str())
        .collect()
}

fn has_its_shape(pod: &Value, image: &str) -> Result<()> {
    let spec = &pod["spec"];
    for shared in ["shareProcessNamespace", "hostPID", "hostIPC", "hostNetwork"] {
        ensure!(spec[shared] != true, "the coder's pod has {shared}");
    }
    let volume = |name: &str| {
        list(&spec["volumes"])
            .find(|volume| volume["name"] == name)
            .unwrap_or(&Value::Null)
    };
    let injected = list(&spec["volumes"])
        .filter_map(|volume| volume["name"].as_str())
        .any(|name| name.starts_with("kube-api-access-"));
    ensure!(
        spec["automountServiceAccountToken"] == false && !injected,
        "the API server put a token in the coder's pod"
    );
    let names: Vec<_> = list(&spec["initContainers"]).map(|c| &c["name"]).collect();
    ensure!(
        names == [SANDBOX, "github-mcp"],
        "the sidecars are {names:?}"
    );
    let sandbox = &spec["initContainers"][0];
    same("the sandbox's image", &sandbox["image"], json!(image))?;
    same(
        "its restart policy",
        &sandbox["restartPolicy"],
        json!("Always"),
    )?;
    same(
        "its command",
        &sandbox["command"],
        json!(["tini", "--", "adam-git-sandbox"]),
    )?;
    is_confined(sandbox)?;
    ensure!(
        list(&sandbox["envFrom"]).next().is_none()
            && list(&sandbox["env"]).all(|variable| variable.get("valueFrom").is_none()),
        "the sandbox has a variable that is not a plain value: {}",
        sandbox["env"]
    );
    let mut mounts: Vec<_> = list(&sandbox["volumeMounts"])
        .map(|mount| (&mount["name"], &mount["mountPath"]))
        .collect();
    mounts.sort_unstable_by_key(|(name, _)| name.as_str());
    ensure!(
        json!(mounts)
            == json!([
                [SANDBOX, "/run/git-sandbox"],
                ["git-sandbox-tmp", "/tmp"],
                ["work", "/work"],
            ]),
        "the sandbox mounts {mounts:?}"
    );
    same(
        "its socket's volume",
        &volume(SANDBOX)["emptyDir"],
        json!({}),
    )?;
    same(
        "its scratch volume",
        &volume("git-sandbox-tmp")["emptyDir"],
        json!({"medium": "Memory", "sizeLimit": "64Mi"}),
    )?;
    ensure!(
        volume("work")["persistentVolumeClaim"].is_object(),
        "the work volume is no claim"
    );

    let agent = container(spec, "agent")?;
    ensure!(
        list(&volume("kube-api-access")["projected"]["sources"]).count() == 3,
        "the account's credentials are not a token, a CA and a namespace"
    );
    for (name, place) in [
        ("kube-api-access", ACCOUNT),
        ("github-app", "/var/run/secrets/github-app"),
        ("work", "/work"),
        (SANDBOX, "/run/git-sandbox"),
    ] {
        ensure!(
            mounted(agent, name) == [place],
            "the coder's container mounts {name} at {:?}",
            mounted(agent, name)
        );
    }
    let read_only = list(&agent["volumeMounts"])
        .any(|mount| mount["name"] == "kube-api-access" && mount["readOnly"] == true);
    ensure!(read_only, "the account's credentials can be written");
    same(
        "the socket",
        &variable(agent, "GIT_SANDBOX_SOCKET")["value"],
        json!(SOCKET),
    )?;
    same(
        "the sandbox's own socket",
        &variable(sandbox, "GIT_SANDBOX_LISTEN")["value"],
        json!(SOCKET),
    )?;
    for other in containers(spec).filter(|container| container["name"] != "agent") {
        let leak = list(&other["volumeMounts"])
            .filter_map(|mount| mount["name"].as_str())
            .find(|name| carries(volume(name)));
        ensure!(
            leak.is_none(),
            "the container {} mounts {leak:?}, which carries a credential",
            other["name"]
        );
    }
    let status = list(&pod["status"]["initContainerStatuses"]).find(|s| s["name"] == SANDBOX);
    ensure!(
        status.is_some_and(|status| status["ready"] == true && status["restartCount"] == 0),
        "the sandbox is not ready, or restarted: {status:?}"
    );
    Ok(())
}

/// The controls: what the sandbox must lack is in the coder's container, and works there.
fn the_coder_has_them(coder: Inside, keys: &Keys) -> Result<()> {
    let namespace = coder.exec(&["cat", &format!("{ACCOUNT}/namespace")])?;
    ensure!(
        namespace == NAMESPACE,
        "the namespace file says {namespace}"
    );
    const ASK: &str = r#"curl -sS -m 20 --cacert "$1/ca.crt" -H "Authorization: Bearer $(cat "$1/token")" -o /dev/null -w "%{http_code}" "https://kubernetes.default.svc/api/v1/namespaces/$2/pods""#;
    let status = coder.sh(ASK, &[ACCOUNT, NAMESPACE])?;
    ensure!(
        status == "200",
        "the API server answers the coder's token with {status}"
    );
    ensure!(
        coder.exec(&["cat", APP_KEY])? == keys.app,
        "the coder's container does not hold the App's key"
    );
    let environment = coder.exec(&["env"])?;
    for (name, value) in [
        ("MODEL_API_KEY", &keys.model),
        ("A2A_BEARER_TOKENS", &keys.bearer),
        ("DATABASE_URL", &database(NAMESPACE, "coder")),
    ] {
        ensure!(
            environment
                .lines()
                .any(|line| line == format!("{name}={value}")),
            "the coder's container lacks {name}"
        );
    }
    ok(
        "the controls: the API server accepts the token of the coder's container, which also holds the App's key, the model's key, the A2A bearer and the database's URI",
    );
    Ok(())
}

fn the_sandbox_has_none(coder: Inside, sandbox: Inside, secrets: &Secrets) -> Result<()> {
    const NOTHING: &str = r#"test ! -e "$1/token" && test ! -e "$2" && test -z "$(find /run/secrets /var/run/secrets -type f 2>/dev/null)""#;
    sandbox
        .sh(NOTHING, &[ACCOUNT, APP_KEY])
        .context("the sandbox has a token, a key or a file under /run/secrets")?;
    let of_a_secret = |place: &str| {
        ["secrets", "serviceaccount", "github-app", "run-pod"]
            .iter()
            .any(|part| place.contains(part))
            || ["/cache", "/etc/adam"]
                .iter()
                .any(|start| place.starts_with(start))
    };
    let mounts = sandbox.mounts()?;
    ensure!(!mounts.is_empty(), "the sandbox's mounts were not read");
    let found: Vec<_> = mounts.iter().filter(|place| of_a_secret(place)).collect();
    ensure!(found.is_empty(), "the sandbox has the mounts {found:?}");
    // /var/run is a link to /run in the image.
    let mounts = coder.mounts()?;
    for place in [
        "/secrets/kubernetes.io/serviceaccount",
        "/secrets/github-app",
    ] {
        ensure!(
            mounts.iter().any(|mount| mount.ends_with(place)),
            "the coder's container has no mount {place}: that the sandbox lacks it proves nothing"
        );
    }
    let environment = sandbox.exec(&["env"])?;
    ensure!(
        !environment.is_empty(),
        "the sandbox's environment was not read"
    );
    for name in [
        "MODEL_API_KEY",
        "A2A_BEARER_TOKENS",
        "DATABASE_URL",
        "GITHUB_APP_ID",
        "GITHUB_APP_PRIVATE_KEY_PATH",
        "GITHUB_TOKEN",
    ] {
        ensure!(
            !environment
                .lines()
                .any(|line| line.starts_with(&format!("{name}="))),
            "the sandbox's environment has {name}"
        );
    }
    secrets.are_not_in(&environment, "the sandbox's environment")?;
    // With one process namespace, both would see the first process of the pod, and each other.
    let (own, coders) = (sandbox.processes()?, coder.processes()?);
    ensure!(
        is_first(&own, "tini -- adam-git-sandbox") && !own.contains("adam-agent"),
        "the sandbox sees more than its own processes: {own}"
    );
    ensure!(
        is_first(&coders, "tini -- adam-agent") && !coders.contains("adam-git-sandbox"),
        "the coder's container sees more than its own processes: {coders}"
    );
    ok(
        "the sandbox has no token, no key, no mount of a secret or of the template, no variable of them and none of the five secrets in its environment, and sees no process of the coder",
    );
    Ok(())
}

/// The first process of a list is this command.
fn is_first(processes: &str, command: &str) -> bool {
    processes
        .lines()
        .any(|line| line.starts_with("1 ") && line.contains(command))
}

const CHECK: &str = "/work/sandbox-check";

fn a_commit_through_the_socket(coder: Inside, sandbox: Inside) -> Result<()> {
    const COMMIT: &str = r#"set -e
rm -rf "$1" && mkdir "$1" && cd /work && adam-git init -q -b main "$1/repo"
cd "$1/repo" && echo hello > a.txt && adam-git add a.txt
export GIT_AUTHOR_NAME=ci GIT_AUTHOR_EMAIL=ci@example.test GIT_COMMITTER_NAME=ci GIT_COMMITTER_EMAIL=ci@example.test
adam-git commit -q -m "through the sandbox"
adam-git log -1 --format="%H %s""#;
    let repository = format!("{CHECK}/repo");
    let said = coder
        .sh(COMMIT, &[CHECK])
        .context("a commit through the socket")?;
    let (commit, subject) = said.trim().split_once(' ').unwrap_or_default();
    ensure!(subject == "through the sandbox", "adam-git log says {said}");
    let there = sandbox.exec(&["git", "-C", &repository, "rev-parse", "HEAD"])?;
    ensure!(
        there.trim() == commit,
        "the commit is {commit} through the socket and {there} in the sandbox"
    );
    let kind = coder.exec(&["git", "-C", &repository, "cat-file", "-t", commit])?;
    ensure!(
        kind.trim() == "commit",
        "the coder's container reads a {kind}"
    );
    let writer = sandbox.exec(&["stat", "-c", "%u", &format!("{repository}/.git/HEAD")])?;
    let user = coder.exec(&["id", "-u"])?;
    ensure!(
        writer == user,
        "the sandbox writes as {writer}, and the coder is {user}"
    );
    let outside = coder.sh("cd /tmp && adam-git status >/dev/null 2>&1; echo $?", &[])?;
    ensure!(
        outside.trim() == "77",
        "adam-git in a directory outside /work was not refused with 77, but ended with {outside}"
    );
    ok(
        "a commit through the socket is the same in both containers, and its files are the same user's; a directory outside /work is refused",
    );
    Ok(())
}

const BASE: &str = "/work/sandbox-vector";
const COPY: &str = "/tmp/git-sandbox-vector.sh";

fn a_program_that_the_repository_names(coder: Inside, secrets: &Secrets) -> Result<()> {
    let Inside(agent, container) = coder;
    let vector = std::fs::read_to_string(root().join(VECTOR)).context("read the vector")?;
    let write = format!("cat > {COPY}");
    let copy = kubectl(&["-n", NAMESPACE, "exec", "-i", &agent.pod, "-c", container])
        .args(["--", "sh", "-c", &write]);
    checked(&copy, Some(&vector)).context("copy the vector into the coder's container")?;
    let (through_the_sandbox, plain) = (format!("{BASE}/via-sandbox"), format!("{BASE}/via-coder"));
    coder.exec(&["rm", "-rf", BASE])?;
    coder.exec(&["sh", COPY, &through_the_sandbox])?;
    coder.exec(&["sh", COPY, &plain])?;
    // As the coder's own commands: the relay adds no protection, and the configuration still runs its program.
    const ADD: &str = r#"cd /work && for c in "status --porcelain" "add -A" "diff --cached --stat"; do adam-git -C "$1/repo" $c || exit; done"#;
    coder
        .sh(ADD, &[&through_the_sandbox])
        .context("git through the sandbox")?;
    const CONTROL: &str =
        r#"cd "$1/repo" && env -i PATH="$PATH" HOME=/tmp GIT_CONFIG_GLOBAL=/dev/null git add -A"#;
    coder
        .sh(CONTROL, &[&plain])
        .context("plain git, the control")?;

    let marker = |place: &str| {
        coder
            .exec(&["cat", &format!("{place}/marker")])
            .context("the program left no marker: it did not run, so nothing was tried")
    };
    let control = marker(&plain)?;
    ensure!(
        ran_under(&control, "adam-agent"),
        "the control did not run in the coder's container"
    );
    secrets.are_all_in(&control, "the marker of the control")?;
    ok(
        "the control: the program, run by plain git in the coder's container, read all five secrets",
    );
    let tried = marker(&through_the_sandbox)?;
    ensure!(
        ran_under(&tried, "adam-git-sandbox"),
        "the program did not run in the sandbox"
    );
    ensure!(
        !tried.contains("tini -- adam-agent"),
        "the program saw the coder's first process"
    );
    secrets.are_not_in(&tried, "the marker of the program that ran in the sandbox")?;
    for name in [
        "MODEL_API_KEY",
        "A2A_BEARER_TOKENS",
        "DATABASE_URL",
        "GITHUB_APP",
    ] {
        ensure!(
            !tried.contains(name),
            "the program in the sandbox saw a variable {name}"
        );
    }
    for file in ["serviceaccount/token", "github-app/private-key.pem"] {
        all_refused(&tried, file)?;
    }
    ok(
        "the same program, run through the sandbox, read none of them: both files are not there, and it saw no variable and no process of the coder",
    );
    Ok(())
}

/// The program says that it ran as the image's user, below this server.
fn ran_under(marker: &str, server: &str) -> bool {
    marker.lines().any(|line| {
        line.strip_prefix("== ran as uid 10001, first process: ")
            .is_some_and(|process| process.contains(&format!("tini -- {server}")))
    })
}

/// The program tried to read a file, and each time it was not there.
fn all_refused(marker: &str, file: &str) -> Result<()> {
    let count = |start: &str, end: &str| {
        marker
            .lines()
            .filter(|line| line.starts_with(start) && line.ends_with(end))
            .count()
    };
    let tried = count("== file ", file);
    let refused = count("cat: ", &format!("{file}: No such file or directory"));
    ensure!(
        tried > 0 && tried == refused,
        "the program tried to read {file} {tried} times, and it was not there {refused} times"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_found_by_its_name() {
        let secrets = Secrets(vec![
            ("one", vec!["a1".into(), "a2".into()]),
            ("two", vec!["b".into()]),
        ]);
        assert_eq!(secrets.held_by("x a2 y"), ["one"]);
        assert!(secrets.are_not_in("x", "it").is_ok());
        let found = secrets.are_not_in("a1", "it").unwrap_err().to_string();
        assert!(found.contains("one") && !found.contains("a1"));
        assert!(secrets.are_all_in("a1", "it").is_err());
        assert!(secrets.are_all_in("a1 b", "it").is_ok());
    }

    #[test]
    fn the_first_process_is_the_containers_own() {
        assert!(is_first(
            "7 sh\n1 tini -- adam-agent \n",
            "tini -- adam-agent"
        ));
        assert!(!is_first(
            "1 /pause \n12 tini -- adam-agent \n",
            "tini -- adam-agent"
        ));
    }

    #[test]
    fn a_file_that_was_read_once_is_not_refused() {
        let refused = "== file /x/token\ncat: /x/token: No such file or directory\n";
        assert!(all_refused(refused, "x/token").is_ok());
        assert!(all_refused(&format!("{refused}== file /x/token\nvalue\n"), "x/token").is_err());
        assert!(all_refused("", "x/token").is_err());
        let marker = "== ran as uid 10001, first process: /usr/bin/tini -- adam-agent\n";
        assert!(ran_under(marker, "adam-agent") && !ran_under(marker, "adam-git-sandbox"));
    }

    #[test]
    fn a_volume_that_carries_a_credential_is_known() {
        assert!(carries(&json!({"name": "a", "projected": {}})));
        assert!(!carries(&json!({"name": "a", "emptyDir": {}})));
    }
}
