//! Judging the reusable kinds and the route on their own: `AgentEnvironment`, `SecurityProfile`, `ToolUniverse`, `AccessPolicy`
//! and `AgentRoute`.
//!
//! The CRDs say most of these rules as schema bounds and CEL, which only an API server reads. Here they are said again, in
//! Rust, so that `aapctl validate` refuses what the API server would. Where `aap-domain` has the rule (an environment's volumes,
//! a profile's fixed hardening, a universe's chain) it is asked; the rest is the object's own bounds.

use std::collections::{BTreeMap, BTreeSet};

use aap_api::{
    AccessPolicy, AgentEnvironment, AgentRoute, MAX_ENVIRONMENT_TOKENS, MAX_ENVIRONMENT_VOLUMES,
    MAX_EXTENDS, MAX_UNIVERSE_SERVERS, SecurityProfile, ToolProvider, ToolUniverse,
};
use aap_domain::{ConfigIssue, SecurityIssue, UniverseIssue};

use crate::check::{Line, Outcome, typed};
use crate::load::Object;

type Key = (String, String);

fn key(object: &Object) -> Key {
    (
        object.namespace.clone().unwrap_or_default(),
        object.name.clone(),
    )
}

/// The name a `*Ref` of this kind uses, as the CRDs' own: 1 to 253 characters.
fn title_issue(title: &str, issues: &mut Vec<String>) {
    let n = title.chars().count();
    if title.trim().is_empty() || n > 128 {
        issues.push("spec.title: is 1 to 128 characters".to_owned());
    }
}

fn text_of(issue: &ConfigIssue) -> String {
    // `AgentEnvironment name spec.x`: the object is the line's.
    let field = issue.field.splitn(3, ' ').nth(2).unwrap_or(&issue.field);
    format!("{field}: {}", issue.message)
}

/// Judge every object of these kinds in `objects`, adding what is wrong to `out`.
pub fn check(objects: &[Object], allow_missing: bool, out: &mut Outcome) {
    let line = |object: &Object, text: String| Line {
        file: object.file.clone(),
        object: object.label.clone(),
        text,
    };
    // The universes by name, for the chain of each.
    let mut universes: BTreeMap<Key, (&Object, ToolUniverse)> = BTreeMap::new();
    for object in objects {
        match object.kind {
            "AgentEnvironment" => {
                let Some(env) = typed::<AgentEnvironment>(object, &mut out.issues) else {
                    continue;
                };
                let mut found: Vec<String> = Vec::new();
                if env.spec.volumes.len() > MAX_ENVIRONMENT_VOLUMES {
                    found.push(format!(
                        "spec.volumes: at most {MAX_ENVIRONMENT_VOLUMES} volumes"
                    ));
                }
                if env.spec.audience_tokens.len() > MAX_ENVIRONMENT_TOKENS {
                    found.push(format!(
                        "spec.audienceTokens: at most {MAX_ENVIRONMENT_TOKENS} audience tokens"
                    ));
                }
                if let Err(issues) = aap_domain::validate_environment(&env) {
                    found.extend(issues.iter().map(text_of));
                }
                out.issues
                    .extend(found.into_iter().map(|t| line(object, t)));
            }
            "SecurityProfile" => {
                let Some(profile) = typed::<SecurityProfile>(object, &mut out.issues) else {
                    continue;
                };
                let mut found = Vec::new();
                title_issue(&profile.spec.title, &mut found);
                if let Some(caps) = &profile.spec.capabilities {
                    if caps.drop.len() > 1 {
                        found.push("spec.capabilities.drop: at most one value".to_owned());
                    }
                    if caps.add.len() > 8 {
                        found.push("spec.capabilities.add: at most 8 values".to_owned());
                    }
                }
                if let Err(SecurityIssue::Loosened { field, .. }) =
                    aap_domain::resolve_security(None, Some(&object.name), Some(&profile))
                {
                    found.push(format!(
                        "spec.{field}: a value the operator never allows: leave it out, or set the safe one"
                    ));
                }
                out.issues
                    .extend(found.into_iter().map(|t| line(object, t)));
            }
            "AccessPolicy" => {
                let Some(policy) = typed::<AccessPolicy>(object, &mut out.issues) else {
                    continue;
                };
                let mut found = Vec::new();
                title_issue(&policy.spec.title, &mut found);
                let audience = &policy.spec.audience;
                if audience.len() > 32 {
                    found.push("spec.audience: at most 32 values".to_owned());
                }
                for (i, v) in audience.iter().enumerate() {
                    let visible = !v.is_empty() && v.bytes().all(|c| (b'!'..=b'~').contains(&c));
                    if v.chars().count() > 64 || !visible {
                        found.push(format!(
                            "spec.audience[{i}]: is 1 to 64 visible ASCII characters, with no space or control character"
                        ));
                    }
                }
                if audience.iter().any(|a| a == "*") && audience.len() > 1 {
                    found.push("spec.audience: the value * is only allowed alone".to_owned());
                }
                out.issues
                    .extend(found.into_iter().map(|t| line(object, t)));
            }
            "AgentRoute" => {
                let Some(route) = typed::<AgentRoute>(object, &mut out.issues) else {
                    continue;
                };
                // The bounds of the CRD, said once in `aap-forms` for the form and for this check.
                out.issues.extend(
                    aap_forms::route_issues(&route.spec)
                        .into_iter()
                        .map(|(path, message)| line(object, format!("spec.{path}: {message}"))),
                );
            }
            "ToolUniverse" => {
                let Some(universe) = typed::<ToolUniverse>(object, &mut out.issues) else {
                    continue;
                };
                let mut found = Vec::new();
                let spec = &universe.spec;
                if spec.extends.len() > MAX_EXTENDS {
                    found.push(format!("spec.extends: at most {MAX_EXTENDS} universes"));
                }
                let mut seen = BTreeSet::new();
                for (i, e) in spec.extends.iter().enumerate() {
                    if e.name.is_empty() || e.name.len() > 253 {
                        found.push(format!("spec.extends[{i}].name: is 1 to 253 characters"));
                    } else if !seen.insert(e.name.as_str()) {
                        found.push(format!("spec.extends[{i}]: each universe is listed once"));
                    }
                }
                if spec.mcp_servers.len() > MAX_UNIVERSE_SERVERS {
                    found.push(format!(
                        "spec.mcpServers: at most {MAX_UNIVERSE_SERVERS} servers"
                    ));
                }
                for (name, s) in &spec.mcp_servers {
                    let at = format!("spec.mcpServers[{name}]");
                    if s.provider_ref.is_some() && (s.url.is_some() || !s.headers.is_empty()) {
                        found.push(format!(
                            "{at}: providerRef is exclusive with url and headers"
                        ));
                    }
                    if s.provider_ref.is_none() && s.url.is_none() {
                        found.push(format!("{at}: needs a url, or a providerRef"));
                    }
                    if !s.include.is_empty() && s.provider_ref.is_none() {
                        found.push(format!("{at}.include: needs a providerRef"));
                    }
                    if s.include.len() > MAX_UNIVERSE_SERVERS
                        || s.include
                            .iter()
                            .any(|t| t.is_empty() || t.chars().count() > 64)
                    {
                        found.push(format!(
                            "{at}.include: at most {MAX_UNIVERSE_SERVERS} tools, each 1 to 64 characters"
                        ));
                    }
                    found.extend(
                        aap_domain::approval_list_issues(name, &s.require_approval)
                            .into_iter()
                            .map(|message| format!("{at}.requireApproval: {message}")),
                    );
                    if let Some(when) = &s.when
                        && (when.keywords.is_empty()
                            || when.keywords.len() > 16
                            || when
                                .keywords
                                .iter()
                                .any(|k| k.is_empty() || k.chars().count() > 64))
                    {
                        found.push(format!(
                            "{at}.when.keywords: 1 to 16 words, each 1 to 64 characters"
                        ));
                    }
                }
                out.issues
                    .extend(found.into_iter().map(|t| line(object, t)));
                universes.insert(key(object), (object, universe));
            }
            _ => {}
        }
    }
    // The chain of each universe: its parents are among the documents (or, with `--allow-missing-refs`, a warning), it does not loop and it is
    // not too deep.
    for ((namespace, name), (object, _)) in &universes {
        let same: BTreeMap<String, ToolUniverse> = universes
            .iter()
            .filter(|((ns, _), _)| ns == namespace)
            .map(|((_, n), (_, u))| (n.clone(), u.clone()))
            .collect();
        match aap_domain::flatten(name, &same) {
            Err(issue) => {
                let text = format!("spec.extends: {issue}");
                if allow_missing && matches!(issue, UniverseIssue::NotFound { .. }) {
                    out.warnings.push(line(object, text));
                } else {
                    out.issues.push(line(object, text));
                }
            }
            // An `include` name that a provider given with the universes does not list is dropped, so it is a warning: the
            // operator reports it on the universe and refuses nothing (a provider that is not given is not judged).
            Ok(flat) => {
                let providers: BTreeMap<String, ToolProvider> = objects
                    .iter()
                    .filter(|o| {
                        o.kind == "ToolProvider"
                            && o.namespace.as_deref().unwrap_or_default() == namespace
                    })
                    .filter_map(|o| {
                        serde_json::from_value::<ToolProvider>(o.doc.clone())
                            .ok()
                            .map(|p| (o.name.clone(), p))
                    })
                    .collect();
                for (server, names) in aap_domain::unknown_includes(&flat, &providers) {
                    out.warnings.push(line(
                        object,
                        format!(
                            "spec.mcpServers.{server}.include: the provider does not list {}; they are dropped",
                            names.join(", ")
                        ),
                    ));
                }
            }
        }
    }
}
