//! The network of a run pod: closed, but for DNS and the egress proxy.
//!
//! A refusal proves the policy only next to a control: the same address answers a pod that no policy holds.

use super::pod::want_proxy;
use super::*;

const NPM: &str = "https://registry.npmjs.org/";
const API: &str = "kubernetes.default.svc";
/// What a request carries that no log may hold: a header, and a path with a query. The header is `secret` in base64.
const HEADER: &str = "Proxy-Authorization: Basic c2VjcmV0";
const PRIVATE: &str = "example.com/private/path?token=secret";

/// How curl ended in a pod.
#[derive(Debug)]
struct Curl {
    /// Its exit code: 7 is refused, 28 is no answer in time, 56 is an answer of the proxy that is not a tunnel.
    exit: i32,
    said: String,
}

/// A container that curl runs in.
struct From<'a> {
    run: &'a Run,
    pod: &'a str,
    container: &'a str,
}

impl From<'_> {
    fn curl(&self, args: &[&str]) -> Result<Curl> {
        const CURL: &str = r#"curl -sS -o /dev/null -w "http=%{http_code} connect=%{http_connect}\n" "$@" 2>&1; echo "exit=$?""#;
        let command = [&["sh", "-c", CURL, "curl"], args].concat();
        let said = self.run.home().exec(self.pod, self.container, &command)?;
        let exit = said.trim_end().rsplit_once("exit=").map(|(_, code)| code);
        let exit = exit.and_then(|code| code.parse().ok());
        Ok(Curl {
            exit: exit.with_context(|| format!("curl did not end: {said}"))?,
            said,
        })
    }

    /// Waits for the network to answer 200. A pod's policy is there a moment after the pod.
    fn reaches(&self, args: &[&str], what: &str) -> Result<()> {
        until(secs(90), POLL, what, || {
            let curl = self.curl(&[&["-m", "15"], args].concat())?;
            ensure!(
                curl.exit == 0 && curl.said.contains("http=200"),
                "{}",
                curl.said
            );
            Ok(())
        })
    }

    /// Waits for the policy to drop or to reset a connection.
    fn must_be_refused(&self, what: &str, by: Refusal, args: &[&str]) -> Result<()> {
        let try_it = || by.judge(&self.curl(&[&["-m", "6"], args].concat())?);
        if setting("AAP_E2E_CNI_MAY_IGNORE_POLICIES", "") == "1" {
            if let Err(err) = try_it() {
                println!(
                    "::warning::{what}: NOT refused ({err:#}). AAP_E2E_CNI_MAY_IGNORE_POLICIES=1 says that this cluster does not enforce NetworkPolicies: they are valid, and not proven here"
                );
                return Ok(());
            }
        } else {
            until(secs(60), POLL, &format!("{what} to be refused"), try_it)?;
        }
        ok(format!("refused: {what}"));
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Refusal {
    Any,
    /// Where nothing listens, a pod with no policy answers with a reset: only a packet that is dropped says something.
    Dropped,
}

impl Refusal {
    fn judge(self, curl: &Curl) -> Result<()> {
        match (curl.exit, self) {
            (28, _) | (7, Self::Any) => Ok(()),
            (7, Self::Dropped) => {
                bail!("a reset where nothing listens, which a policy that drops does not send")
            }
            (6, _) => bail!("the name did not resolve, which says nothing of the network"),
            _ => bail!("it was not refused: {}", curl.said),
        }
    }
}

/// Holds the network of a run pod to its policy. Gives the log of the proxy.
pub fn closed(agent: &Agent, pod: &RunPod) -> Result<String> {
    step("7. the network of a run pod: closed, and the egress proxy is the one way out");
    let run = agent.run;
    let ip = |selector: &str| -> Result<(String, String)> {
        let pods = find(&["-n", NAMESPACE, "pod", "-l", selector])?.unwrap_or_default();
        let pod = &pods["items"][0];
        let text = |value: &Value| value.as_str().map(String::from);
        text(&pod["metadata"]["name"])
            .zip(text(&pod["status"]["podIP"]))
            .with_context(|| format!("no pod with an address has the labels {selector}"))
    };
    let proxies =
        format!("app.kubernetes.io/component=egress-proxy,app.kubernetes.io/instance={CODER}");
    let (proxy_name, proxy_ip) = ip(&proxies)?;
    let (_, model_ip) = ip(&format!("app.kubernetes.io/name={MODEL}"))?;
    let from = |pod, container| From {
        run,
        pod,
        container,
    };
    let (inside, coder, proxy) = (
        from(&pod.name, "run"),
        from(&agent.pod, "agent"),
        from(&proxy_name, "egress"),
    );
    for (name, want) in want_proxy() {
        let value = pod.exec(&["printenv", &name])?;
        ensure!(value.trim_end() == want, "{name} is {value} in the run pod");
    }
    for name in [
        API,
        "registry.npmjs.org",
        &format!("{PROXY}.{NAMESPACE}.svc"),
    ] {
        pod.exec(&["getent", "hosts", name]).with_context(|| {
            format!("the run pod does not resolve {name}: a refusal would prove nothing")
        })?;
    }
    ok("the variables of the proxy are in the run pod, and DNS works there");

    let model = format!("http://{model_ip}:8080/healthz");
    coder.reaches(&[&model], "the coder's pod to reach the model's pod")?;
    coder.reaches(
        &[&format!("http://{MODEL}:8080/healthz")],
        "the coder's pod to reach the model's Service",
    )?;
    proxy.reaches(&[NPM], "the proxy's own pod to reach the internet on 443")?;
    ok(
        "the controls: the coder's pod, which no policy holds, reaches the model's pod; the proxy's pod reaches the internet on 443",
    );

    let endpoints = run_kubectl(&[
        "-n",
        "default",
        "get",
        "endpoints",
        "kubernetes",
        "-o",
        "jsonpath={.subsets[0].addresses[0].ip}:{.subsets[0].ports[0].port}",
    ])?;
    ensure!(endpoints.len() > 1, "the API server has no address");
    let by_name = format!("https://{API}/version");
    let by_address = format!("https://{endpoints}/version");
    let other_port = format!("http://{proxy_ip}:8080/healthz");
    let direct = ["--noproxy", "*", "-k"];
    for (what, by, url) in [
        ("the run pod, directly to the internet", Refusal::Any, NPM),
        (
            "the run pod, to the API server by its name",
            Refusal::Any,
            &by_name,
        ),
        (
            "the run pod, to the API server by its address",
            Refusal::Any,
            &by_address,
        ),
        (
            "the run pod, to the model's pod, as the control",
            Refusal::Any,
            &model,
        ),
        (
            "the run pod, to another port of the proxy's pod",
            Refusal::Dropped,
            &other_port,
        ),
    ] {
        inside.must_be_refused(what, by, &[&direct[..], &[url]].concat())?;
    }
    coder.must_be_refused(
        "the coder's own pod, which is no run pod, to the proxy",
        Refusal::Any,
        &["-x", PROXY_URL, NPM],
    )?;
    for (what, url) in [
        (
            "the proxy's pod, to the internet on 80",
            "http://registry.npmjs.org/",
        ),
        ("the proxy's pod, to a pod of the cluster", &model),
    ] {
        proxy.must_be_refused(what, Refusal::Any, &[url])?;
    }

    inside.reaches(&[NPM], "curl in the run pod to reach npm through the proxy")?;
    installs_a_package(pod)?;
    ok(
        "through the proxy, with the variables of the template: curl reaches the npm registry, and pnpm installs a package",
    );
    hosts_off_the_list(&inside)?;
    let log = decisions(run, &proxies)?;
    no_address_of_ipv6(run)?;
    Ok(log)
}

/// corepack downloads the pinned pnpm, and pnpm a package. The workspace image has no npm (another-agentic-images#35).
fn installs_a_package(pod: &RunPod) -> Result<()> {
    // Node's own fetch, which corepack uses, reads the proxy's variables only with NODE_USE_ENV_PROXY.
    const INSTALL: &str = r#"export HOME=/tmp NODE_USE_ENV_PROXY=1 COREPACK_HOME=/tmp/corepack COREPACK_ENABLE_DOWNLOAD_PROMPT=0 npm_config_cache=/tmp/npm-cache XDG_CACHE_HOME=/tmp/xdg
rm -rf /tmp/pnpm-probe && mkdir -p /tmp/pnpm-probe && cd /tmp/pnpm-probe && echo '{}' > package.json
corepack pnpm@10.33.0 add is-number --ignore-scripts --config.store-dir=/tmp/pnpm-store >&2 &&
node -p 'require("/tmp/pnpm-probe/node_modules/is-number/package.json").version'"#;
    until(
        secs(120),
        POLL,
        "pnpm to install a package through the proxy",
        || {
            let version = pod.exec(&["sh", "-c", INSTALL])?;
            ensure!(
                crate::util::is_version(version.trim()),
                "not a version: {version}"
            );
            Ok(())
        },
    )
}

fn hosts_off_the_list(inside: &From) -> Result<()> {
    let (plain, tunnel) = (format!("http://{PRIVATE}"), format!("https://{PRIVATE}"));
    // curl ends with 56 when the proxy answers its CONNECT with an error.
    for (what, args, exit, answer) in [
        (
            "a host off the list",
            &["https://example.com/"][..],
            56,
            "connect=403",
        ),
        (
            "plain HTTP",
            &["-x", PROXY_URL, "-H", HEADER, &plain],
            0,
            "http=403",
        ),
        (
            "a header of the proxy",
            &["--proxy-header", HEADER, &tunnel],
            56,
            "connect=403",
        ),
    ] {
        let curl = inside.curl(&[&["-m", "20"], args].concat())?;
        ensure!(
            curl.exit == exit && curl.said.contains(answer),
            "{what} was not refused by the proxy with {answer}: {curl:?}"
        );
    }
    ok(
        "the proxy answers 403 for a host off its list, for plain HTTP, and with a header for the proxy",
    );
    Ok(())
}

/// The log of the proxy names each decision, and nothing that only the requests carried.
fn decisions(run: &Run, proxies: &str) -> Result<String> {
    let log = until(
        secs(30),
        POLL,
        "the proxy's log to hold its decisions",
        || {
            let log =
                run.home()
                    .kubectl(&["logs", "-l", proxies, "--all-containers", "--tail=-1"])?;
            for wanted in [
                [r#""decision":"refuse""#, r#""host":"example.com""#],
                [r#""decision":"refuse""#, r#""reason":"host not allowed""#],
                [r#""decision":"refuse""#, r#""reason":"plain http request""#],
                [r#""decision":"allow""#, r#""host":"registry.npmjs.org""#],
            ] {
                ensure!(
                    log.lines()
                        .any(|line| wanted.iter().all(|part| line.contains(part))),
                    "no line has {wanted:?}"
                );
            }
            Ok(log)
        },
    )?;
    for carried in [
        "secret",
        "c2VjcmV0",
        "token",
        "private/path",
        "Proxy-Authorization",
    ] {
        let line = log.lines().find(|line| line.contains(carried));
        ensure!(
            line.is_none(),
            "the proxy's log holds '{carried}', which only a request carried: {line:?}"
        );
    }
    ok(
        "the proxy's log says what it refused and why, and what it let through, and nothing of the header, the path or the query",
    );
    Ok(log)
}

/// kind has no IPv6, so its egress cannot be tried. What can be shown is that no rule of a policy names a range of it.
fn no_address_of_ipv6(run: &Run) -> Result<()> {
    let policies = run.home().read("networkpolicy")?;
    let ranges = ranges(&policies);
    ensure!(
        !ranges.is_empty(),
        "no policy names a range: this looked at nothing"
    );
    let ipv6: Vec<_> = ranges.iter().filter(|range| range.contains(':')).collect();
    ensure!(ipv6.is_empty(), "a policy opens the IPv6 ranges {ipv6:?}");
    ok("no policy names an IPv6 range, so none is open");
    Ok(())
}

fn ranges(policies: &Value) -> Vec<&str> {
    let rules = list(&policies["items"])
        .flat_map(|policy| list(&policy["spec"]["egress"]).chain(list(&policy["spec"]["ingress"])));
    rules
        .flat_map(|rule| list(&rule["to"]).chain(list(&rule["from"])))
        .map(|peer| &peer["ipBlock"])
        .flat_map(|block| [&block["cidr"]].into_iter().chain(list(&block["except"])))
        .filter_map(Value::as_str)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_is_a_drop_or_a_reset_and_not_a_name_that_is_unknown() {
        let ends = |exit| Curl {
            exit,
            said: String::new(),
        };
        assert!(Refusal::Any.judge(&ends(28)).is_ok());
        assert!(Refusal::Any.judge(&ends(7)).is_ok());
        assert!(Refusal::Dropped.judge(&ends(28)).is_ok());
        for (refusal, exit) in [
            (Refusal::Dropped, 7),
            (Refusal::Any, 6),
            (Refusal::Any, 0),
            (Refusal::Any, 60),
        ] {
            assert!(refusal.judge(&ends(exit)).is_err(), "{exit}");
        }
    }

    #[test]
    fn the_ranges_of_both_directions_are_read() {
        let policies = json!({"items": [{"spec": {
            "egress": [{"to": [{"ipBlock": {"cidr": "0.0.0.0/0", "except": ["10.0.0.0/8"]}}]}, {"to": [{"podSelector": {}}]}],
            "ingress": [{"from": [{"ipBlock": {"cidr": "::/0"}}]}],
        }}]});
        assert_eq!(ranges(&policies), ["0.0.0.0/0", "10.0.0.0/8", "::/0"]);
    }
}
