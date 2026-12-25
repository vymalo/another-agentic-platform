//! The shared PostgreSQL cluster (AD-024, amended): off by default and then not a trace of it, above all no right on Secrets. On, the
//! operator may create and delete Secrets in each namespace it watches, and get, list, watch or patch none.

use anyhow::Result;

use super::helm::{Helm, Render};
use super::shared_postgres_values::{ON, STORE, STORE_OFF};
use super::{API, Report, cases};

const VALUES: &str = "tests/shared-postgres.values.yaml";
const OPERATOR: &str = "aap-operator";
const API_NAME: &str = "aap-operator-api";

pub fn run(helm: &Helm, report: &mut Report) -> Result<()> {
    let off = helm.render(&[])?;
    report.check(
        "sharedPostgres off (the default): no key of the file, volume, mount, egress rule or right on Secrets",
        off.lacks("shared-postgres|sharedPostgres")
            && off.doc("Role", OPERATOR).lacks(&["secrets"])
            && off.egress(OPERATOR).len() == 1,
    );
    on(&helm.render(&[VALUES])?, report);
    let plain = helm.render(&[
        VALUES,
        "sharedPostgres.caFile.configMap=",
        "sharedPostgres.caFile.key=",
        "sharedPostgres.agentSslMode=disable",
        "sharedPostgres.agentSslRootCert=",
    ])?;
    report.check(
        "sharedPostgres on, without TLS: no CA file and no root certificate anywhere",
        plain
            .doc("ConfigMap", OPERATOR)
            .lacks(&["adminCaFile|agentSslRootCert"])
            && plain
                .doc("Deployment", OPERATOR)
                .lacks(&["shared-postgres-ca"]),
    );
    // A service made through the API then asks for a database and a role on the shared cluster, not for a cluster of its own.
    let store = helm.render(&[
        VALUES,
        API,
        r#"json:api.config.defaults.store={"cnpg":null,"sharedPostgres":{}}"#,
    ])?;
    let file = store.doc("ConfigMap", API_NAME);
    report.check(
        "sharedPostgres as the API's default store: the file says sharedPostgres {} and no cnpg or secretRef",
        file.has(&["^      store:$", r"^        sharedPostgres: \{\}$"])
            && file.lacks(&["cnpg|secretRef"]),
    );
    cases::run(helm, report, OPERATOR, &[VALUES], ON)?;
    cases::run(helm, report, API_NAME, &[API], STORE_OFF)?;
    cases::run(helm, report, API_NAME, &[VALUES, API], STORE)
}

fn on(r: &Render, t: &mut Report) {
    let secrets: Vec<_> = r
        .doc("Role", OPERATOR)
        .rules()
        .into_iter()
        .filter(|rule| rule.contains("secrets"))
        .collect();
    t.check(
        "sharedPostgres on: the operator's Role may create and delete Secrets, and no verb else on them",
        matches!(&secrets[..], [rule] if rule.ends_with(" [secrets] [create, delete]")),
    );
    let file = r.doc("ConfigMap", OPERATOR);
    t.check(
        "sharedPostgres on: the file's section holds no credential, and the administrator's string is a mounted file of the named Secret key",
        file.has(&[
            "^    sharedPostgres:$",
            "^      adminUriFile: /var/run/secrets/aap/shared-postgres/uri$",
            "^      adminCaFile: /etc/aap/shared-postgres/ca/ca.pem$",
            r#"^      host: "shared-pg-rw.databases.svc"$"#,
            "^      port: 5432$",
            r#"^      agentSslMode: "verify-full"$"#,
            r#"^      agentSslRootCert: "system"$"#,
        ]) && file.lacks(&["shared-pg-superuser|postgresql://"])
            && r.doc("Deployment", OPERATOR).has(&[
                "name: shared-postgres-admin",
                "secretName: shared-pg-superuser",
                "mountPath: /var/run/secrets/aap/shared-postgres",
                "path: uri",
                "name: shared-postgres-ca",
                "name: shared-pg-ca",
                "mountPath: /etc/aap/shared-postgres/ca",
                "defaultMode: 288",
            ]),
    );
    t.check(
        "sharedPostgres on: egress is DNS and the cluster's peers on its port, nothing wider",
        matches!(&r.egress(OPERATOR)[..], [_, dns, cluster]
            if dns.has(&["port: 53", "k8s-app: kube-dns"])
                && cluster.has(&[
                    "port: 5432$",
                    "^      to:",
                    "kubernetes.io/metadata.name: databases",
                    "cnpg.io/cluster: shared-pg",
                ])
                && cluster.lacks(&[r"port: 53|ipBlock|0\.0\.0\.0/0"])),
    );
}
