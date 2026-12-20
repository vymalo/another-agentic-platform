//! Which audience a service publishes to the registry: its own `access.audience`, or the one of the
//! `AccessPolicy` it names (AD-028, AD-029). Pure: the caller looks the policy up and passes it in.
//!
//! The rule fails closed. An audience that cannot be read is an empty one, and an empty audience
//! means administrators only. A service never gains an audience by a mistake of its policy.

use aap_api::AccessPolicy;

/// What a service publishes as its audience, and why it is empty when it is empty by a fault.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResolvedAudience {
    /// The values as the source states them: the registry sorts and de-duplicates (`absent` and `[]` are
    /// both empty).
    pub values: Vec<String>,
    /// Set when the audience is empty because the policy could not be used: a sentence naming it, for the
    /// `ConfigResolved` condition. `None` when the audience is what its source says.
    pub fault: Option<String>,
}

/// The audience of a service.
///
/// * `inline` is `access.audience` and `policy_ref` the name in `authorization.policyRef`. At most one may
///   be set (the CRD rule that refuses both comes with `authorization.policyRef`); when both are, the
///   audience is empty and `fault` says why.
/// * `policy` is the object `policy_ref` names, found by the caller in the service's namespace, or `None`
///   when there is none: a missing policy gives an empty audience and a `fault` naming it.
/// * With no `policy_ref`, `inline` is copied as it is and `policy` is not read.
#[must_use]
pub fn resolve_audience(
    inline: Option<&[String]>,
    policy_ref: Option<&str>,
    policy: Option<&AccessPolicy>,
) -> ResolvedAudience {
    let Some(name) = policy_ref else {
        return ResolvedAudience {
            values: inline.map(<[String]>::to_vec).unwrap_or_default(),
            fault: None,
        };
    };
    if inline.is_some() {
        return closed(format!(
            "authorization.policyRef {name} and access.audience are both set: the audience is empty (administrators only)"
        ));
    }
    match policy {
        Some(policy) => ResolvedAudience {
            values: policy.spec.audience.clone(),
            fault: None,
        },
        None => closed(format!(
            "AccessPolicy {name} does not exist: the audience is empty (administrators only)"
        )),
    }
}

fn closed(fault: String) -> ResolvedAudience {
    ResolvedAudience {
        values: Vec::new(),
        fault: Some(fault),
    }
}

#[cfg(test)]
mod tests {
    use aap_api::AccessPolicySpec;

    use super::*;

    fn policy(values: &[&str]) -> AccessPolicy {
        AccessPolicy::new(
            "engineering",
            AccessPolicySpec {
                title: "Engineering".to_owned(),
                audience: values.iter().map(|v| (*v).to_owned()).collect(),
            },
        )
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| (*v).to_owned()).collect()
    }

    #[test]
    fn a_service_without_a_policy_publishes_its_own_audience_as_stated() {
        let own = strings(&["agent.use:b", "agent.use:a", "agent.use:b"]);
        let got = resolve_audience(Some(&own), None, None);
        assert_eq!(
            got.values, own,
            "copied, not sorted: the registry normalises"
        );
        assert_eq!(got.fault, None);
        assert_eq!(
            resolve_audience(None, None, None),
            ResolvedAudience::default()
        );
    }

    #[test]
    fn a_policy_gives_the_audience_the_inline_form_would() {
        let values = ["agent.use:coder", "agent.use:reviewer"];
        let from_policy = resolve_audience(None, Some("engineering"), Some(&policy(&values)));
        let inline = strings(&values);
        let from_inline = resolve_audience(Some(&inline), None, None);
        assert_eq!(from_policy, from_inline);
    }

    #[test]
    fn a_missing_policy_fails_closed_and_is_named() {
        let got = resolve_audience(None, Some("engineering"), None);
        assert!(got.values.is_empty());
        let fault = got.fault.expect("a fault");
        assert!(
            fault.contains("AccessPolicy engineering does not exist"),
            "{fault}"
        );
    }

    #[test]
    fn an_empty_policy_is_an_empty_audience_without_a_fault() {
        let got = resolve_audience(None, Some("engineering"), Some(&policy(&[])));
        assert_eq!(got, ResolvedAudience::default());
    }

    #[test]
    fn a_policy_and_an_inline_audience_together_fail_closed() {
        // The CRD refuses it; an object that never met an API server must not widen the audience.
        for inline in [strings(&["*"]), Vec::new()] {
            let got = resolve_audience(Some(&inline), Some("engineering"), Some(&policy(&["*"])));
            assert!(got.values.is_empty(), "{inline:?}");
            assert!(got.fault.is_some(), "{inline:?}");
        }
    }

    #[test]
    fn a_policy_is_not_read_when_the_service_names_none() {
        let got = resolve_audience(None, None, Some(&policy(&["*"])));
        assert!(got.values.is_empty());
    }
}
