//! The kind end-to-end of the shared PostgreSQL cluster (AD-024, amended): ONE operator, installed from its chart with `sharedPostgres` on,
//! gives TWO agents a database, a role and a Secret each on ONE PostgreSQL server. Neither agent can read the other's database. When one
//! is deleted (`deletionPolicy: Delete`), nothing of it is left and the other keeps its data.
//!
//! The operator's administrator is a login role with CREATEDB and CREATEROLE that is NOT a superuser, and the server has
//! `createrole_self_grant = 'set, inherit'`. The logins come from a client pod over the network, with the string of each agent's Secret.
//!
//! What it does NOT prove:
//!
//! - a real agent: the pods are the stand-in, which reads nothing, so the client pod uses the agents' strings.
//! - TLS to the server, or CloudNativePG as the server.
//! - `Retain` and the purge (crates/store-postgres/tests/postgres.rs), and two watched namespaces on one server (tests/flow.rs).
//! - that the Platform API makes this store its default (`cargo xtask chart render-checks`).
//!
//! It does not claim that an agent cannot see the NAMES of the other databases and roles: PostgreSQL shows `pg_database` and `pg_roles` to
//! every login.
//!
//! It needs kubectl and helm, and a kind cluster that has the operator image (`OPERATOR_IMAGE_*`, by default `operator:smoke`) and the
//! stand-in (`AGENT_IMAGE`, by default `aap-stub:ci`). The kubelet pulls the PostgreSQL image that postgres.yaml pins.

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

use super::{
    AGENT_SECRET, RELEASE, Run, folder, gone, head, ok, random, restarts, stand_in, step,
    throwaway_cluster,
};
use crate::cluster::kubectl;
use crate::util::root;

const NAMESPACE: &str = "aap-e2e-shared-pg";
/// The two agents, and so their databases, their roles and their Secrets (`<name>-db`).
const ONE: &str = "alpha";
const TWO: &str = "beta";
/// The server and its administrator, as shared-postgres.values.yaml names them.
const SERVER: &str = "shared-pg";
const ADMIN: &str = "shared_admin";
const ADMIN_SECRET: &str = "shared-pg-admin";
/// The pod that the logins come from.
const CLIENT: &str = "pg-client";

pub fn run() -> Result<()> {
    step("1. a throwaway cluster, the tools, and the namespace this test works in");
    let context = throwaway_cluster(&["kubectl", "helm"])?;
    ok(format!(
        "kubectl's context is {context}; everything lives in {NAMESPACE}"
    ));
    let run = Run::new("shared-postgres-e2e", NAMESPACE)?;
    run.go(|| {
        a_server(&run)?;
        let operator = install(&run)?;
        let [one, two] = two_agents(&run)?;
        on_the_server()?;
        each_in_its_own(&[&one, &two])?;
        neither_in_the_others(&one, &two)?;
        one_deleted(&run, &one)?;
        nothing_leaked(&run, &operator)
    })?;
    println!("\nShared-PostgreSQL end-to-end passed");
    Ok(())
}

/// Who logs in, and where.
#[derive(Clone)]
struct Login {
    role: String,
    password: String,
    database: String,
}

impl Login {
    fn uri(&self) -> String {
        let Self {
            role,
            password,
            database,
        } = self;
        format!(
            "postgresql://{role}:{password}@{}:5432/{database}?sslmode=disable",
            host()
        )
    }

    /// The login in the string that the operator made for an agent: the role and the database of its name, and a password of 40 letters
    /// and digits.
    fn of(agent: &str, uri: &str) -> Option<Self> {
        let password = uri
            .strip_prefix(&format!("postgresql://{agent}:"))?
            .split_once('@')?
            .0;
        let plain = password.len() == 40 && password.bytes().all(|b| b.is_ascii_alphanumeric());
        let login = Self {
            role: agent.into(),
            password: password.into(),
            database: agent.into(),
        };
        (plain && login.uri() == uri).then_some(login)
    }

    fn at(&self, database: &str) -> Self {
        Self {
            database: database.into(),
            ..self.clone()
        }
    }

    /// `psql` in the client pod: its exit code, its output and its errors. The string and the SQL go in on standard input, so no password
    /// is an argument of a process.
    fn try_sql(&self, sql: &str) -> Result<(i32, String, String)> {
        const PSQL: &str = r#"IFS= read -r uri; export PGCONNECT_TIMEOUT=10; exec psql -X -v ON_ERROR_STOP=1 -Atq "$uri""#;
        kubectl(&[
            "-n", NAMESPACE, "exec", "-i", CLIENT, "--", "sh", "-c", PSQL,
        ])
        .feed(format!("{}\n{sql}\n", self.uri()).as_bytes())
    }

    fn sql(&self, sql: &str) -> Result<String> {
        let (code, out, err) = self.try_sql(sql)?;
        ensure!(
            code == 0,
            "{} in {}: `{sql}` failed: {}",
            self.role,
            self.database,
            head(&err, 400)
        );
        Ok(out.trim_end().into())
    }

    /// The login or the statement fails, FOR THIS REASON. Any other failure (no route, a wrong name, a typo) is not a refusal.
    fn refused(&self, sql: &str, words: &str, tried: &str) -> Result<()> {
        let (code, _, err) = self.try_sql(sql)?;
        ensure!(code != 0, "{tried}: it was NOT refused");
        ensure!(
            err.contains(words),
            "{tried} failed, but not with '{words}': {}",
            head(&err, 400)
        );
        Ok(())
    }
}

fn host() -> String {
    format!("{SERVER}.{NAMESPACE}.svc")
}

/// The server's superuser, on the server's own socket: only for the preparation, the look at the catalogue and the control.
fn superuser(sql: &str) -> Result<String> {
    let psql = "psql -X -v ON_ERROR_STOP=1 -U postgres -d postgres -Atq";
    let server = format!("deployment/{SERVER}");
    let (code, out, err) = kubectl(&["-n", NAMESPACE, "exec", "-i", &server, "--"])
        .args(psql.split(' '))
        .feed(sql.as_bytes())?;
    ensure!(
        code == 0,
        "the superuser's statement failed: {}",
        head(&err, 400)
    );
    Ok(out.trim_end().into())
}

fn expect(what: &str, is: &str, want: &str) -> Result<()> {
    ensure!(is == want, "{what} is '{}', not '{want}'", head(is, 300));
    Ok(())
}

fn manifest() -> Result<String> {
    let path = root().join("deploy/operator/tests/e2e/postgres.yaml");
    std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))
}

/// The one third-party image of this test, read from postgres.yaml: the pin is written once.
fn pinned_image(manifest: &str) -> Result<&str> {
    let images: Vec<_> = manifest
        .lines()
        .filter_map(|line| line.trim().strip_prefix("image: "))
        .collect();
    match images[..] {
        [image]
            if image.starts_with("mirror.gcr.io/library/postgres:")
                && image.contains("@sha256:") =>
        {
            Ok(image)
        }
        _ => bail!("postgres.yaml does not pin exactly one PostgreSQL image: {images:?}"),
    }
}

fn a_server(run: &Run) -> Result<()> {
    step("2. the namespace, with this test's label");
    run.ensure_namespace(NAMESPACE)?;
    ok(format!(
        "{NAMESPACE} exists and is this test's; a namespace of that name without the label is refused"
    ));
    step("3. the CRDs of the platform, server-side");
    run.crds(&["agentservices", "agentconfigs"])?;
    ok("the CRDs are installed and Established");

    step("4. a PostgreSQL server, an administrator that is not a superuser, and a client pod");
    let place = run.home();
    let manifest = manifest()?;
    let image = pinned_image(&manifest)?;
    let superuser_secret = "shared-pg-superuser";
    place.secret(superuser_secret, &[("password", &run.hide(random(24)?))])?;
    let labels = json!({"app.kubernetes.io/name": SERVER});
    place.apply(json!({
        "apiVersion": "apps/v1", "kind": "Deployment", "metadata": {"name": SERVER},
        "spec": {
            "replicas": 1,
            "strategy": {"type": "Recreate"},
            "selector": {"matchLabels": labels},
            "template": {"metadata": {"labels": labels}, "spec": {"containers": [{
                "name": "postgres",
                "image": image,
                // It lets an administrator that is not a superuser make a database owned by a role it made (PostgreSQL 16 or later).
                "args": ["-c", "createrole_self_grant=set, inherit"],
                "env": [{"name": "POSTGRES_PASSWORD", "valueFrom": {"secretKeyRef": {
                    "name": superuser_secret, "key": "password",
                }}}],
                "ports": [{"containerPort": 5432}],
                // Over TCP: the image's first start runs a server on the socket only, and that one is not the server.
                "readinessProbe": {
                    "exec": {"command": ["pg_isready", "-h", "127.0.0.1", "-U", "postgres"]},
                    "periodSeconds": 2, "failureThreshold": 30,
                },
            }]}},
        },
    }))?;
    place.apply(json!({
        "apiVersion": "v1", "kind": "Service", "metadata": {"name": SERVER},
        "spec": {"selector": labels, "ports": [{"port": 5432}]},
    }))?;
    place.apply(json!({
        "apiVersion": "v1", "kind": "Pod", "metadata": {"name": CLIENT},
        "spec": {
            "terminationGracePeriodSeconds": 1,
            "containers": [{"name": "psql", "image": image, "command": ["sleep", "7200"]}],
        },
    }))?;
    let (server, client) = (format!("deployment/{SERVER}"), format!("pod/{CLIENT}"));
    place.kubectl(&["rollout", "status", &server, "--timeout=240s"])?;
    place.kubectl(&["wait", &client, "--for=condition=Ready", "--timeout=180s"])?;

    let admin = Login {
        role: ADMIN.into(),
        password: run.hide(random(24)?),
        database: "postgres".into(),
    };
    superuser(&format!(
        "CREATE ROLE {ADMIN} LOGIN CREATEDB CREATEROLE PASSWORD '{}';",
        admin.password
    ))?;
    place.secret(ADMIN_SECRET, &[("uri", &admin.uri())])?;
    expect(
        "the administrator (superuser, CREATEDB, CREATEROLE, createrole_self_grant)",
        &admin.sql("SELECT rolsuper, rolcreatedb, rolcreaterole, current_setting('createrole_self_grant') FROM pg_roles WHERE rolname = current_user;")?,
        "f|t|t|set, inherit",
    )?;
    // The control of every refusal below: the server asks the client pod for a password.
    let wrong = Login {
        password: "not-the-password".into(),
        ..admin
    };
    wrong.refused(
        "SELECT 1;",
        "password authentication failed",
        "a login with a wrong password from the client pod",
    )?;
    ok(format!(
        "{ADMIN} logs in from the client pod, is no superuser and has CREATEDB and CREATEROLE; a wrong password is refused"
    ));
    Ok(())
}

/// Installs the chart, and gives the name of the operator's pod.
fn install(run: &Run) -> Result<String> {
    step("5. the chart with sharedPostgres on, and the operator's rights on Secrets");
    run.install(
        "shared-postgres.values.yaml",
        &["--set-string", &format!("sharedPostgres.host={}", host())],
    )?;
    run.may(&[
        (&["create", "secrets"], true),
        (&["delete", "secrets"], true),
        (&["get", "secrets"], false),
        (&["list", "secrets"], false),
        (&["watch", "secrets"], false),
    ])?;
    let pods = run.ready_pods()?;
    let [pod] = &pods[..] else {
        bail!("want one Ready pod of the operator, got {pods:?}");
    };
    ok(format!(
        "the operator ({pod}) is Ready; it may create and delete Secrets, and not get, list or watch them"
    ));
    Ok(pod.clone())
}

fn two_agents(run: &Run) -> Result<[Login; 2]> {
    step("6. two agents with store.postgres.shared are Ready, each with a Secret of its own");
    let place = run.home();
    let bearer = run.hide(random(24)?);
    let model_key = run.hide(format!("e2e-model-key-{}", random(16)?));
    place.secret(
        AGENT_SECRET,
        &[
            ("A2A_BEARER_TOKENS", &bearer),
            ("MODEL_API_KEY", &model_key),
        ],
    )?;
    let about = "An agent of the shared-PostgreSQL end-to-end.";
    for agent in [ONE, TWO] {
        let mut service = place.service_spec(agent, agent, about, "shared-postgres");
        service["deletionPolicy"] = json!("Delete");
        service["store"] = json!({"postgres": {"shared": {}}});
        place.ours("AgentService", agent, service)?;
        let mut config = folder(agent, agent, about);
        config["environment"] = json!({"image": {"ref": stand_in()}});
        place.config(agent, config)?;
    }
    let one = its_login(run, ONE, TWO)?;
    let two = its_login(run, TWO, ONE)?;
    ensure!(
        one.password != two.password,
        "the two agents have the same password"
    );
    ok(format!(
        "{ONE} and {TWO} are Ready; {ONE}-db and {TWO}-db each hold one string, are owned by their AgentService, and are named by their own Deployment only"
    ));
    Ok([one, two])
}

/// Waits for an agent, and gives the login of the Secret that the operator made for it.
fn its_login(run: &Run, agent: &str, other: &str) -> Result<Login> {
    let place = run.home();
    place.await_ready(agent)?;
    let name = format!("{agent}-db");
    let template = "go-template={{.data.uri | base64decode}}";
    let uri = place.kubectl(&["get", "secret", &name, "-o", template])?;
    // Hidden before anything that could print it.
    run.hide(uri.clone());
    let login = Login::of(agent, &uri).with_context(|| {
        format!(
            "the string in {name} does not name the role and the database {agent} on {}",
            host()
        )
    })?;
    run.hide(login.password.clone());

    let secret = place.read(&format!("secret/{name}"))?;
    let service = place.read(&format!("agentservice/{agent}"))?;
    ensure!(
        is_owned_by(&secret, &service),
        "the Secret {name} does not hold one key, uri, or the AgentService {agent} does not own it"
    );
    let deployment = place.read(&format!("deployment/{agent}"))?;
    ensure!(
        names(&deployment, &name)
            && !names(&deployment, &format!("{other}-db"))
            && !names(&deployment, ADMIN_SECRET),
        "the Deployment of {agent} does not read its own Secret only"
    );
    Ok(login)
}

fn is_owned_by(secret: &Value, service: &Value) -> bool {
    let keys = secret["data"].as_object().map(|data| data.keys());
    let owners = secret["metadata"]["ownerReferences"].as_array();
    let owned = owners.into_iter().flatten().filter(|owner| {
        owner["kind"] == "AgentService"
            && owner["name"] == service["metadata"]["name"]
            && owner["uid"] == service["metadata"]["uid"]
    });
    keys.is_some_and(|keys| keys.eq(["uri"])) && owned.count() == 1
}

/// Whether a string is a value anywhere in an object.
fn names(object: &Value, text: &str) -> bool {
    match object {
        Value::String(found) => found == text,
        Value::Array(entries) => entries.iter().any(|entry| names(entry, text)),
        Value::Object(fields) => fields.values().any(|field| names(field, text)),
        _ => false,
    }
}

fn on_the_server() -> Result<()> {
    step("7. the server: a database for each agent, owned by a role that has no other right");
    let both = format!("('{ONE}', '{TWO}')");
    expect(
        "the agents' databases",
        &superuser(&format!(
            "SELECT d.datname || ' owned by ' || r.rolname FROM pg_database d JOIN pg_roles r ON r.oid = d.datdba WHERE d.datname IN {both} ORDER BY 1;"
        ))?,
        &format!("{ONE} owned by {ONE}\n{TWO} owned by {TWO}"),
    )?;
    expect(
        "the list of the roles that can log in and nothing more",
        &superuser(&format!(
            "SELECT rolname FROM pg_roles WHERE rolname IN {both} AND rolcanlogin AND NOT (rolsuper OR rolcreatedb OR rolcreaterole OR rolreplication OR rolbypassrls) ORDER BY 1;"
        ))?,
        &format!("{ONE}\n{TWO}"),
    )?;
    expect(
        "the number of roles the agents are members of",
        &superuser(&format!(
            "SELECT count(*) FROM pg_auth_members m JOIN pg_roles r ON r.oid = m.member WHERE r.rolname IN {both};"
        ))?,
        "0",
    )?;
    ok(format!(
        "{ONE} and {TWO} each own the database of their name, can only log in, and are members of no role"
    ));
    Ok(())
}

const READ: &str = "SELECT v FROM ledger;";

/// The agent reads the row that it wrote.
fn reads_its_row(agent: &Login) -> Result<()> {
    let row = format!("the row of {}", agent.role);
    expect(
        &format!("the ledger of {}", agent.role),
        &agent.sql(READ)?,
        &row,
    )
}

fn each_in_its_own(agents: &[&Login]) -> Result<()> {
    step("8. each agent writes and reads its own database");
    for agent in agents {
        agent.sql(&format!(
            "CREATE TABLE ledger (v text); INSERT INTO ledger VALUES ('the row of {}');",
            agent.role
        ))?;
        reads_its_row(agent)?;
    }
    ok("with the string of its own Secret, each agent makes a table and reads its row back");
    Ok(())
}

fn neither_in_the_others(one: &Login, two: &Login) -> Result<()> {
    step("9. neither agent can read the other's database");
    for (agent, other) in [(one, &two.role), (two, &one.role)] {
        let role = &agent.role;
        let there = agent.at(other);
        there.refused(
            READ,
            &format!("permission denied for database \"{other}\""),
            &format!("{role} reading the database of {other}"),
        )?;
        let as_other = Login {
            role: other.clone(),
            ..there
        };
        as_other.refused(
            READ,
            &format!("password authentication failed for user \"{other}\""),
            &format!("{role} logging in as {other} with its own password"),
        )?;
        agent.refused(
            &format!("SET ROLE \"{other}\";"),
            &format!("permission denied to set role \"{other}\""),
            &format!("{role} becoming {other}"),
        )?;
    }
    ok(
        "each is refused the other's database, the other's login and the other's role, by the server and in those words",
    );
    // The control: with the REVOKE undone, the same string logs in. The table is still its owner's.
    let there = two.at(ONE);
    superuser(&format!("GRANT CONNECT ON DATABASE \"{ONE}\" TO PUBLIC;"))?;
    expect(
        &format!("the control: the database {TWO} is in once PUBLIC may connect"),
        &there.sql("SELECT current_database();")?,
        ONE,
    )?;
    superuser(&format!(
        "REVOKE CONNECT ON DATABASE \"{ONE}\" FROM PUBLIC;"
    ))?;
    there.refused(
        "SELECT 1;",
        &format!("permission denied for database \"{ONE}\""),
        &format!("{TWO} reading the database of {ONE} after the control"),
    )?;
    ok(
        "the control: once PUBLIC may connect the same string logs in, so the refusal is the operator's REVOKE",
    );
    Ok(())
}

fn one_deleted(run: &Run, one: &Login) -> Result<()> {
    step(&format!(
        "10. {TWO} deleted with deletionPolicy Delete: its database, role and Secret go, and {ONE} keeps its data"
    ));
    let place = run.home();
    let service = format!("agentservice/{TWO}");
    place.kubectl(&["delete", &service, "--wait=true", "--timeout=180s"])?;
    gone(place, &format!("secret/{TWO}-db"))?;
    expect(
        &format!("the number of databases and roles left of {TWO}"),
        &superuser(&format!(
            "SELECT (SELECT count(*) FROM pg_database WHERE datname = '{TWO}') + (SELECT count(*) FROM pg_roles WHERE rolname = '{TWO}');"
        ))?,
        "0",
    )?;
    reads_its_row(one)?;
    ok(format!(
        "nothing of {TWO} is left on the server or in the namespace, and {ONE} still reads its row"
    ));
    Ok(())
}

fn nothing_leaked(run: &Run, operator: &str) -> Result<()> {
    step("11. no secret value in the operator's log, and no panic");
    let log = run
        .operator_log(operator)?
        .with_context(|| format!("the log of {operator} was not read"))?;
    let times = restarts(&run.home().read(&format!("pod/{operator}"))?);
    ensure!(times == Some(0), "the operator restarted: {times:?}");
    ensure!(
        !run.holds_a_secret(&log),
        "a secret value (a password of the server, the model's key or the A2A bearer) is in the operator's log"
    );
    ok(format!(
        "no password, key, bearer or connection string is in the operator's log ({} bytes), which holds no panic, and {RELEASE} did not restart",
        log.len()
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_is_read_only_from_the_agents_own_string() {
        let uri = |role: &str, password: &str, rest: &str| {
            format!("postgresql://{role}:{password}@{}:5432/{rest}", host())
        };
        let password = "a1".repeat(20);
        let good = uri("alpha", &password, "alpha?sslmode=disable");
        let login = Login::of("alpha", &good).unwrap();
        assert_eq!(login.uri(), good);
        assert!(login.at("beta").uri().ends_with("/beta?sslmode=disable"));
        for bad in [
            uri("beta", &password, "alpha?sslmode=disable"),
            uri("alpha", &password, "beta?sslmode=disable"),
            uri("alpha", &password, "alpha"),
            uri("alpha", "short", "alpha?sslmode=disable"),
            uri("alpha", &"%4".repeat(20), "alpha?sslmode=disable"),
            good.replace(".svc", ".elsewhere"),
        ] {
            assert!(Login::of("alpha", &bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_secret_of_another_service_or_with_more_keys_is_not_its_own() {
        let service = json!({"metadata": {"name": "a", "uid": "u"}});
        let secret = |keys: Value, uid: &str| {
            json!({"data": keys, "metadata": {"ownerReferences": [
                {"kind": "AgentService", "name": "a", "uid": uid},
            ]}})
        };
        assert!(is_owned_by(&secret(json!({"uri": ""}), "u"), &service));
        assert!(!is_owned_by(&secret(json!({"uri": ""}), "v"), &service));
        assert!(!is_owned_by(
            &secret(json!({"uri": "", "more": ""}), "u"),
            &service
        ));
        assert!(!is_owned_by(&json!({}), &service));
    }

    #[test]
    fn a_name_is_found_at_any_depth_and_only_whole() {
        let object = json!({"a": [{"b": "x-db"}]});
        assert!(names(&object, "x-db"));
        assert!(!names(&object, "x"));
    }

    #[test]
    fn the_image_is_the_one_pin_of_the_manifest() {
        let manifest = manifest().unwrap();
        assert!(pinned_image(&manifest).is_ok());
        assert!(pinned_image("image: mirror.gcr.io/library/postgres:18\n").is_err());
        assert!(pinned_image(&format!("{manifest}{manifest}")).is_err());
    }
}
