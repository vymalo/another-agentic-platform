//! The form of an `AgentRoute` (AD-090): the hostnames one agent answers to.
//!
//! A route names one agent, and no agent names it. The form is the spec as flat fields, plus the `name`. It holds no secret:
//! `tlsSecret` is the name of a TLS Secret of the namespace, never a value (AD-024).

use aap_api::{AgentRoute, AgentRouteSpec, MAX_ROUTE_HOSTNAMES, NameRef, RouteVisibility};
use aap_ports::{Kind, SharedDraft, Stored};
use serde::{Deserialize, Serialize};

use crate::represent::Loaded;
use crate::resources::json;
use crate::reuse::{loaded, meta, read};

/// The route form: hostnames for one agent, made real by a provider of the operator's file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentRouteForm {
    /// The object's name, `^[a-z][a-z0-9-]{0,62}$`. Fixed after the create.
    pub name: String,
    /// The agent the route exposes: an `AgentService` of the namespace.
    pub agent: String,
    /// The hostnames, 1 to 8: lowercase DNS names of two or more labels, no wildcard, each once.
    #[serde(default)]
    pub hostnames: Vec<String>,
    /// The provider, by its key under `routes.providers` in the operator's file. It is not an object.
    pub provider: String,
    /// Reachable beyond the cluster's own network. Refused unless the provider allows public routes.
    #[serde(default)]
    pub public: bool,
    /// A TLS Secret of the namespace, by name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls_secret: Option<String>,
}

impl AgentRouteForm {
    fn spec(&self) -> AgentRouteSpec {
        AgentRouteSpec {
            agent_ref: NameRef {
                name: self.agent.clone(),
            },
            hostnames: self.hostnames.clone(),
            provider_ref: NameRef {
                name: self.provider.clone(),
            },
            visibility: RouteVisibility {
                public: self.public,
            },
            tls_secret_ref: self.tls_secret.clone().map(|name| NameRef { name }),
        }
    }

    /// The object, in `namespace`, carrying the label of the dashboard.
    pub fn to_resource(&self, namespace: &str) -> AgentRoute {
        let mut object = AgentRoute::new(&self.name, self.spec());
        object.metadata = meta(&self.name, namespace);
        object
    }

    /// What to give [`AgentObjects::put_shared`](aap_ports::AgentObjects::put_shared).
    pub fn draft(&self) -> SharedDraft {
        SharedDraft {
            name: self.name.clone(),
            spec: json(&self.spec()),
        }
    }

    /// Read a stored `AgentRoute` as a form, or say why not.
    pub fn load(object: &Stored) -> Loaded<Self> {
        let spec: AgentRouteSpec = match read(Kind::AgentRoute, object) {
            Ok(spec) => spec,
            Err(reasons) => return Loaded::yaml_only(object.owner(), reasons),
        };
        let form = Self {
            name: object.name.clone(),
            agent: spec.agent_ref.name.clone(),
            hostnames: spec.hostnames.clone(),
            provider: spec.provider_ref.name.clone(),
            public: spec.visibility.public,
            tls_secret: spec.tls_secret_ref.as_ref().map(|r| r.name.clone()),
        };
        loaded(Kind::AgentRoute, object, &spec, form, |f| json(&f.spec()))
    }
}

/// The problems of a route's own spec, as `(path from the spec, message)`: the bounds the CRD says in schema and CEL, which only
/// an API server reads. One definition for the form and for `aapctl validate`, so the two cannot disagree.
pub fn route_issues(spec: &AgentRouteSpec) -> Vec<(String, String)> {
    let mut found = Vec::new();
    if !is_dns_label(&spec.agent_ref.name) {
        found.push((
            "agentRef.name".to_owned(),
            "is the name of an agent: 1 to 63 characters, lower-case letters, digits and `-`"
                .to_owned(),
        ));
    }
    if !is_dns_label(&spec.provider_ref.name) {
        found.push((
            "providerRef.name".to_owned(),
            "is a key of `routes.providers`: a DNS label (lower-case letters, digits and `-`, at most 63 characters)".to_owned(),
        ));
    }
    if let Some(tls) = &spec.tls_secret_ref
        && !is_secret_name(&tls.name)
    {
        found.push((
            "tlsSecretRef.name".to_owned(),
            "is the name of a Secret: at most 253 characters, lower-case letters, digits, `-` and `.`".to_owned(),
        ));
    }
    let hosts = &spec.hostnames;
    if hosts.is_empty() || hosts.len() > MAX_ROUTE_HOSTNAMES {
        found.push((
            "hostnames".to_owned(),
            format!("1 to {MAX_ROUTE_HOSTNAMES} hostnames"),
        ));
    }
    for (i, host) in hosts.iter().enumerate() {
        let at = format!("hostnames[{i}]");
        if host.contains('*') {
            found.push((at, "a wildcard is not allowed".to_owned()));
        } else if !is_hostname(host) {
            found.push((
                at,
                "is a lowercase DNS name of two or more labels, at most 253 characters".to_owned(),
            ));
        } else if hosts[..i].contains(host) {
            found.push((
                at,
                "is in the list twice: list each hostname once".to_owned(),
            ));
        }
    }
    found
}

/// `^[a-z][a-z0-9-]{0,62}$`.
fn is_dns_label(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=63).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// A Secret's name: a DNS subdomain.
fn is_secret_name(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 253
        && b[0].is_ascii_alphanumeric()
        && b[b.len() - 1].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.'))
}

/// The CRD's own rule: lowercase labels of 1 to 63 characters, two or more, 253 in all.
fn is_hostname(s: &str) -> bool {
    s.len() <= 253
        && s.split('.').count() >= 2
        && s.split('.').all(|label| {
            let b = label.as_bytes();
            (1..=63).contains(&b.len())
                && b[0].is_ascii_alphanumeric()
                && b[b.len() - 1].is_ascii_alphanumeric()
                && b.iter()
                    .all(|c| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'-'))
        })
}
