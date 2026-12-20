//! Reading an `environmentRef` into the inline environment (AD-023, AD-029).
//!
//! [`resolve_environment`] is pure: it takes what an `AgentConfig` wrote (an inline `environment`, an `environmentRef`, or
//! neither) and the `AgentEnvironment`s of its namespace, and gives the one inline [`Environment`] that validation and
//! resolution read. A reference and the same values written inline give equal environments, so the same variables, digest and pods.
//!
//! Nothing here reads a cluster. The reference field itself joins `AgentConfig` in the scaffold change; until then the
//! function takes the two halves as arguments, and the scaffold calls it from `materialize`.

use std::collections::{BTreeMap, BTreeSet};

use aap_api::{AgentEnvironment, Environment, NameRef};

use crate::syntax::is_dns_subdomain;
use crate::validate::ConfigIssue;

/// The kind's name, as an issue and the "not installed" set spell it.
const KIND: &str = "AgentEnvironment";

/// An environment, and where it came from.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedEnvironment {
    /// The environment to validate and resolve.
    pub environment: Environment,
    /// The `AgentEnvironment` it was read from, so an issue about it names that object and not the config. `None`: the config's own.
    pub origin: Option<String>,
}

/// The environment of a config.
///
/// - Only `inline`: it is the environment.
/// - Only `reference`: the `spec` of the `AgentEnvironment` of that name in `namespace`.
/// - Neither: an empty environment, whose image is the operator's default.
/// - Both: an issue, and nothing is guessed (the CRD's CEL says the same).
///
/// `environments` holds the objects of the config's namespace, keyed by name, as the maps of `refs` do; the caller
/// scopes it, so two namespaces never share it. `namespace` is that of the config. An environment of another namespace, a name that is not one, a missing object and a
/// kind the cluster does not serve (`not_installed` holds `AgentEnvironment`) are issues, each saying what to do.
///
/// # Errors
///
/// Every issue found, each naming the config's field (`AgentConfig spec.environmentRef`).
pub fn resolve_environment(
    inline: Option<&Environment>,
    reference: Option<&NameRef>,
    namespace: Option<&str>,
    environments: &BTreeMap<String, AgentEnvironment>,
    not_installed: &BTreeSet<String>,
) -> Result<ResolvedEnvironment, Vec<ConfigIssue>> {
    let field = "AgentConfig spec.environmentRef";
    let issue = |message: String| {
        vec![ConfigIssue {
            field: field.to_owned(),
            message,
        }]
    };
    let Some(r) = reference else {
        return Ok(ResolvedEnvironment {
            environment: inline.cloned().unwrap_or_else(empty),
            origin: None,
        });
    };
    if inline.is_some() {
        return Err(issue(
            "environmentRef is exclusive with environment: set one".to_owned(),
        ));
    }
    let name = &r.name;
    if !is_dns_subdomain(name) {
        return Err(issue(format!(
            "{name:?} is not the name of an object: lower-case letters, digits, `-` and `.`, at most 253 characters"
        )));
    }
    let instead = "set spec.environment inline";
    if not_installed.contains(KIND) {
        return Err(issue(format!(
            "{KIND} {name:?} cannot be read: this cluster does not serve the kind {KIND}, because its CustomResourceDefinition is not installed (install the CRDs chart, deploy/operator-crds), or {instead}"
        )));
    }
    let at = namespace.unwrap_or("(none)");
    let Some(found) = environments.get(name) else {
        return Err(issue(format!(
            "{KIND} {name:?} was not found in namespace {at:?}: create it, or {instead}"
        )));
    };
    if let (Some(there), Some(here)) = (found.metadata.namespace.as_deref(), namespace)
        && there != here
    {
        return Err(issue(format!(
            "{KIND} {name:?} is in namespace {there:?} and the config in {here:?}: a reference is to the same namespace"
        )));
    }
    Ok(ResolvedEnvironment {
        environment: found.spec.to_environment(),
        origin: Some(name.clone()),
    })
}

/// An environment with nothing set: no image (the operator's default), no resources, no volumes.
fn empty() -> Environment {
    Environment {
        image: None,
        resources: None,
        cache: None,
        volumes: Vec::new(),
        termination_grace_period_seconds: None,
        audience_tokens: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::digest::canonical_json;
    use aap_api::{
        AgentEnvironmentSpec, AudienceToken, Cache, Image, PersistentVolume, Volume, VolumeScope,
        VolumeSource,
    };
    use k8s_openapi::apimachinery::pkg::api::resource::Quantity;

    fn full() -> Environment {
        Environment {
            image: Some(Image {
                reference: "registry.example/agent:1.2.3".to_owned(),
            }),
            resources: None,
            cache: Some(Cache {
                existing_claim: "pkg-cache".to_owned(),
            }),
            volumes: vec![Volume {
                name: "work".to_owned(),
                scope: VolumeScope::Agent,
                mount_path: "/work".to_owned(),
                source: VolumeSource {
                    persistent: PersistentVolume {
                        size: Quantity("20Gi".to_owned()),
                        storage_class: None,
                        per_replica: false,
                    },
                },
            }],
            termination_grace_period_seconds: Some(45),
            audience_tokens: vec![AudienceToken {
                name: "issuer".to_owned(),
                audience: "pki.example".to_owned(),
                expiration_seconds: 3600,
                mount_path: "/var/run/pki".to_owned(),
            }],
        }
    }

    fn object(name: &str, namespace: &str, e: &Environment) -> AgentEnvironment {
        let mut o = AgentEnvironment::new(name, AgentEnvironmentSpec::from(e));
        o.metadata.namespace = Some(namespace.to_owned());
        o
    }

    fn by_name(o: AgentEnvironment) -> BTreeMap<String, AgentEnvironment> {
        BTreeMap::from([(o.metadata.name.clone().unwrap(), o)])
    }

    fn named(name: &str) -> NameRef {
        NameRef {
            name: name.to_owned(),
        }
    }

    #[test]
    fn a_reference_gives_the_environment_the_same_values_inline_give() {
        let inline = full();
        let objects = by_name(object("shared", "team", &inline));
        let got = resolve_environment(
            None,
            Some(&named("shared")),
            Some("team"),
            &objects,
            &BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(got.environment, inline);
        assert_eq!(got.origin.as_deref(), Some("shared"));
        // the digest and the pods read this form: it serialises byte for byte as the inline one
        assert_eq!(
            canonical_json(&serde_json::to_value(&got.environment).unwrap()),
            canonical_json(&serde_json::to_value(&inline).unwrap())
        );
        // and the spec's own JSON is the inline JSON
        let spec = serde_json::to_value(AgentEnvironmentSpec::from(&inline)).unwrap();
        assert_eq!(spec, serde_json::to_value(&inline).unwrap());
    }

    #[test]
    fn inline_alone_is_itself_and_nothing_is_the_empty_environment() {
        let inline = full();
        let none = BTreeMap::new();
        let got = resolve_environment(Some(&inline), None, Some("team"), &none, &BTreeSet::new())
            .unwrap();
        assert_eq!(got.environment, inline);
        assert_eq!(got.origin, None);
        let got = resolve_environment(None, None, Some("team"), &none, &BTreeSet::new()).unwrap();
        assert_eq!(got.environment, empty());
    }

    #[test]
    fn both_forms_is_an_issue() {
        let inline = full();
        let objects = by_name(object("shared", "team", &inline));
        let issues = resolve_environment(
            Some(&inline),
            Some(&named("shared")),
            Some("team"),
            &objects,
            &BTreeSet::new(),
        )
        .unwrap_err();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].field, "AgentConfig spec.environmentRef");
        assert!(issues[0].message.contains("exclusive"), "{issues:?}");
    }

    #[test]
    fn a_missing_object_a_foreign_namespace_and_a_bad_name_are_issues_that_say_what_to_do() {
        let objects = by_name(object("shared", "other", &full()));
        let ask = |name: &str, objects: &BTreeMap<String, AgentEnvironment>| {
            resolve_environment(
                None,
                Some(&named(name)),
                Some("team"),
                objects,
                &BTreeSet::new(),
            )
            .unwrap_err()
            .remove(0)
            .message
        };
        assert!(ask("absent", &objects).contains("was not found in namespace \"team\""));
        assert!(ask("shared", &objects).contains("is in namespace \"other\""));
        assert!(ask("Not A Name", &objects).contains("is not the name of an object"));
        assert!(ask("absent", &objects).contains("set spec.environment inline"));
    }

    #[test]
    fn a_kind_the_cluster_does_not_serve_says_to_install_the_crds() {
        let message = resolve_environment(
            None,
            Some(&named("shared")),
            Some("team"),
            &BTreeMap::new(),
            &BTreeSet::from([KIND.to_owned()]),
        )
        .unwrap_err()
        .remove(0)
        .message;
        assert!(message.contains("install the CRDs chart"), "{message}");
    }

    #[test]
    fn an_environment_survives_the_round_trip_through_the_spec() {
        let inline = full();
        assert_eq!(AgentEnvironmentSpec::from(&inline).to_environment(), inline);
    }

    #[test]
    fn the_standalone_check_names_the_environment_and_the_inline_rules() {
        assert!(crate::validate_environment(&object("shared", "team", &full())).is_ok());
        let mut bad = full();
        bad.volumes[0].mount_path = "/tmp/../work".to_owned();
        bad.image = Some(Image {
            reference: "has space".to_owned(),
        });
        let issues = crate::validate_environment(&object("shared", "team", &bad)).unwrap_err();
        let fields: Vec<_> = issues.iter().map(|i| i.field.as_str()).collect();
        assert!(
            fields.contains(&"AgentEnvironment shared spec.image.ref"),
            "{fields:?}"
        );
        assert!(
            fields.contains(&"AgentEnvironment shared spec.volumes[work].mountPath"),
            "{fields:?}"
        );
    }
}
