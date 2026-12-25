//! A service of the cluster as a person calls it from this machine: tokens of the test issuer, a port-forward, and answers whose every
//! byte is kept for the scan at the end of a test.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::thread;

use anyhow::{Context, Result, ensure};
use serde_json::Value;

use super::{Background, Cmd, Run, checked, head, http, program, secs, until};

/// A person, and the roles of their token: a new token for each call, because one lasts five minutes.
pub type Person<'a> = (&'a str, &'a str);

/// The test issuer (`crates/auth-oidc/examples/test-issuer.rs`), a program on this machine.
pub struct Issuer {
    process: Background,
    /// Its name, which is its address as the pods reach it.
    pub url: String,
    /// The address that mints tokens, on the loopback.
    pub control: String,
    people: RefCell<BTreeSet<String>>,
}

impl Issuer {
    pub fn start(run: &Run, host: &str, audience: &str, roles_claim: &str) -> Result<Self> {
        let target = ["--example", "test-issuer", "--features", "testkit"];
        let file = "examples/test-issuer";
        let binary = program("TEST_ISSUER_BIN", "aap-auth-oidc", &target, file)?;
        let process = Cmd::new(binary)
            .args(["--bind", "0.0.0.0:0", "--public-host", host])
            .args(["--audience", audience, "--roles-claim", roles_claim])
            .background(&run.work.path().join("issuer.log"))?;
        let (url, control) = until(secs(30), secs(1), "the test issuer to start", || {
            let log = process.printed()?;
            addresses(&log).with_context(|| format!("it said: {log}"))
        })?;
        ensure!(
            url.starts_with(&format!("http://{host}:")),
            "the issuer names itself '{url}', not http://{host}:<port>"
        );
        ensure!(
            control.starts_with("http://127.0.0.1:"),
            "the control port is '{control}', not on 127.0.0.1"
        );
        let (status, found) = http(&[&discovery(&url)])?;
        let found: Value = serde_json::from_str(&found).context("the discovery document")?;
        ensure!(
            status == 200 && found["issuer"] == url,
            "the issuer's discovery document does not name the issuer: {status} {found}"
        );
        Ok(Self {
            process,
            url,
            control,
            people: RefCell::default(),
        })
    }

    pub fn discovery(&self) -> String {
        discovery(&self.url)
    }

    /// The port that the pods reach.
    pub fn port(&self) -> Result<u16> {
        port_of(&self.url)
    }

    pub fn control_port(&self) -> Result<u16> {
        port_of(&self.control)
    }

    /// A new token for a person. The run hides it, and also its payload and its signature on their own: a log may cut a token.
    pub fn token(&self, run: &Run, (subject, roles): Person) -> Result<String> {
        self.people.borrow_mut().insert(subject.into());
        let (subject, roles) = (format!("sub={subject}"), format!("roles={roles}"));
        let url = format!("{}/token", self.control);
        let query = [
            "-G",
            "--data-urlencode",
            &subject,
            "--data-urlencode",
            &roles,
            &url,
        ];
        let (status, token) = http(&query)?;
        ensure!(status == 200, "the issuer's control port gave no token");
        let token = run.hide(token.trim().to_string());
        for part in token.split('.').skip(1).filter(|part| part.len() >= 20) {
            run.hide(part.to_string());
        }
        Ok(token)
    }

    /// Everybody it made a token for.
    pub fn people(&self) -> BTreeSet<String> {
        self.people.borrow().clone()
    }

    /// What it printed, for whoever reads a failure.
    pub fn printed(&self) -> String {
        self.process.printed().unwrap_or_default()
    }
}

fn discovery(issuer: &str) -> String {
    format!("{issuer}/.well-known/openid-configuration")
}

fn port_of(url: &str) -> Result<u16> {
    url.rsplit_once(':')
        .and_then(|(_, port)| port.parse().ok())
        .with_context(|| format!("no port in {url}"))
}

/// The issuer's address and the control address, once it is ready.
fn addresses(log: &str) -> Option<(String, String)> {
    let value = |key: &str| log.lines().find_map(|l| l.strip_prefix(key));
    log.lines().find(|l| *l == "ready")?;
    Some((value("issuer=")?.into(), value("control=")?.into()))
}

/// What a write says of the object it expects to find.
#[derive(Clone, Copy)]
pub enum When<'a> {
    /// Nothing.
    Unsaid,
    /// It is not there yet.
    New,
    /// It has this ETag.
    Is(&'a str),
}

/// One service of the release's namespace.
pub struct Service<'a> {
    run: &'a Run,
    pub issuer: &'a Issuer,
    name: &'static str,
    forward: RefCell<(Background, u16)>,
}

impl<'a> Service<'a> {
    pub fn forward(run: &'a Run, issuer: &'a Issuer, name: &'static str) -> Result<Self> {
        Ok(Self {
            run,
            issuer,
            name,
            forward: RefCell::new(run.forward(&format!("service/{name}"), 8080)?),
        })
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.forward.borrow().1)
    }

    pub fn get(&self, person: Person, path: &str) -> Result<Answer> {
        self.ask(person, "GET", path, When::Unsaid, None)
    }

    pub fn put(&self, person: Person, path: &str, when: When, form: &Value) -> Result<Answer> {
        self.ask(person, "PUT", path, when, Some(form))
    }

    pub fn delete(&self, person: Person, path: &str, when: When) -> Result<Answer> {
        self.ask(person, "DELETE", path, when, None)
    }

    fn ask(
        &self,
        person: Person,
        method: &str,
        path: &str,
        when: When,
        form: Option<&Value>,
    ) -> Result<Answer> {
        let token = self.issuer.token(self.run, person)?;
        self.call(Some(&token), method, path, when, form)
    }

    /// One request. A port-forward that died is started again once: the service is not what failed.
    pub fn call(
        &self,
        token: Option<&str>,
        method: &str,
        path: &str,
        when: When,
        form: Option<&Value>,
    ) -> Result<Answer> {
        // On its standard input: an argument is for everybody who may list the processes. curl's own `Expect` would add an interim
        // answer.
        let mut headers = String::from("Accept: application/json\nExpect:\n");
        if let Some(token) = token {
            headers += &format!("Authorization: Bearer {token}\n");
        }
        match when {
            When::Unsaid => {}
            When::New => headers += "If-None-Match: *\n",
            When::Is(tag) => headers += &format!("If-Match: {tag}\n"),
        }
        if form.is_some() {
            headers += "Content-Type: application/json\n";
        }
        let attempt = || {
            let mut curl = Cmd::new("curl")
                .args(["-sS", "-i", "--noproxy", "*", "-m", "30", "-H", "@-"])
                .args(["-X", method]);
            if let Some(form) = form {
                curl = curl.args(["--data-binary", &form.to_string()]);
            }
            checked(&curl.arg(self.url() + path), Some(&headers))
        };
        let printed = match attempt() {
            Ok(printed) => printed,
            Err(err) => {
                println!("     (no answer: {err:#}; the port-forward is started again)");
                let again = self.run.forward(&format!("service/{}", self.name), 8080)?;
                *self.forward.borrow_mut() = again;
                attempt().with_context(|| format!("{method} {path}"))?
            }
        };
        let mut seen = self.run.seen.borrow_mut();
        seen.push_str(&printed);
        seen.push('\n');
        Answer::read(&printed).with_context(|| format!("{method} {path} is not an HTTP answer"))
    }

    /// The object as it is now, with its ETag.
    pub fn now(&self, person: Person, path: &str) -> Result<(Value, String)> {
        let answer = self
            .get(person, path)?
            .expect(200, &format!("read {path}"))?;
        Ok((answer.json()?, answer.etag()?))
    }

    /// A write with the ETag of the moment. The operator writes the status of an object, which moves the tag between the read and the
    /// write: that is what a 412 is for, so it reads again, up to five times.
    pub fn with_the_tag(
        &self,
        reader: Person,
        path: &str,
        write: impl Fn(When) -> Result<Answer>,
    ) -> Result<Answer> {
        for attempt in 1..=5 {
            let (_, tag) = self.now(reader, path)?;
            let answer = write(When::Is(&tag))?;
            if answer.status != 412 {
                return Ok(answer);
            }
            println!(
                "     (412 on attempt {attempt}: the operator wrote its status; reading again)"
            );
            thread::sleep(secs(1));
        }
        anyhow::bail!("five writes of {path} in a row were 412")
    }
}

/// An answer of a service.
#[derive(Debug)]
pub struct Answer {
    pub status: u16,
    headers: String,
    pub body: String,
}

impl Answer {
    fn read(printed: &str) -> Option<Self> {
        let (headers, body) = printed.split_once("\r\n\r\n")?;
        Some(Self {
            status: headers.split(' ').nth(1)?.parse().ok()?,
            headers: headers.into(),
            body: body.into(),
        })
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.lines().skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name).then(|| value.trim())
        })
    }

    pub fn etag(&self) -> Result<String> {
        self.header("etag")
            .filter(|tag| !tag.is_empty())
            .map(String::from)
            .context("the answer has no ETag")
    }

    pub fn json(&self) -> Result<Value> {
        serde_json::from_str(&self.body)
            .with_context(|| format!("the body is not JSON: {}", head(&self.body, 600)))
    }

    pub fn expect(self, status: u16, what: &str) -> Result<Self> {
        ensure!(
            self.status == status,
            "{what}: wanted {status}, got {}: {}",
            self.status,
            head(&self.body, 600)
        );
        Ok(self)
    }

    /// An RFC 9457 problem of the Platform API.
    pub fn problem(self, status: u16, slug: &str, what: &str) -> Result<Value> {
        let answer = self.expect(status, what)?;
        let kind = answer.header("content-type").unwrap_or_default();
        ensure!(
            kind == "application/problem+json",
            "{what}: the content type is '{kind}', not application/problem+json"
        );
        let problem = answer.json()?;
        ensure!(
            problem["type"] == format!("urn:vymalo:agents:problem:{slug}"),
            "{what}: the problem is {}, not {slug}",
            problem["type"]
        );
        Ok(problem)
    }

    /// A 403 that names the permission which the person lacks.
    pub fn lacks(self, permission: &str, what: &str) -> Result<()> {
        let problem = self.problem(403, "forbidden", what)?;
        ensure!(
            problem["permission"] == permission,
            "{what}: the 403 does not name {permission}: {problem}"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(status: u16, kind: &str, body: &str) -> Answer {
        let printed =
            format!("HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nETag: \"a:1\"\r\n\r\n{body}");
        Answer::read(&printed).unwrap()
    }

    #[test]
    fn an_answer_has_its_status_headers_and_body() {
        let read = answer(200, "a/b", "x\r\n\r\ny");
        assert_eq!((read.status, &*read.body), (200, "x\r\n\r\ny"));
        assert_eq!(read.header("content-type"), Some("a/b"));
        assert_eq!(read.etag().unwrap(), "\"a:1\"");
        assert_eq!(read.header("location"), None);
        assert!(Answer::read("curl: (7)").is_none());
    }

    #[test]
    fn a_problem_of_another_kind_or_permission_is_refused() {
        let body = r#"{"type":"urn:vymalo:agents:problem:forbidden","permission":"p"}"#;
        let refused = |kind| answer(403, kind, body);
        let json = "application/problem+json";
        assert!(refused(json).lacks("p", "x").is_ok());
        assert!(refused(json).lacks("q", "x").is_err());
        assert!(refused("application/json").lacks("p", "x").is_err());
        assert!(refused(json).problem(403, "stale", "x").is_err());
        assert!(refused(json).problem(401, "forbidden", "x").is_err());
    }

    #[test]
    fn the_issuer_is_ready_only_when_it_says_so() {
        let log = "issuer=http://h:1\ncontrol=http://127.0.0.1:2\n";
        assert_eq!(addresses(log), None);
        let ready = addresses(&format!("{log}ready\n")).unwrap();
        assert_eq!(port_of(&ready.0).unwrap(), 1);
        assert_eq!(port_of(&ready.1).unwrap(), 2);
        assert!(port_of("http").is_err());
    }
}
