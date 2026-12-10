//! `spec.model`: the endpoint, reasoning, OAuth and input modalities.

use std::collections::BTreeSet;

use aap_api::{AgentConfig, MAX_CONTEXT_WINDOW};

use super::standalone::check_base_url;
use super::{Issues, name_issue, secret_ref};
use crate::contract::{self};
use crate::externals::Externals;
use crate::refs::Origins;
use crate::syntax::{is_plain_http_remote, parse_http_url, shown_url};

/// `model.reasoningEffort` (ADR 0063): the level must be one the named `ModelEndpoint` declares for the
/// model, and a model with no entry (or an empty list) takes no reasoning setting, so a level for it is
/// `ConfigInvalid`. An inline model is left to the deployment's profile, which the platform does not
/// read: the field is not judged there.
pub(super) fn check_reasoning(
    v: &mut Issues,
    cfg: &AgentConfig,
    origins: &Origins,
    externals: &Externals,
) {
    let me = "AgentConfig";
    let Some(model) = &cfg.spec.model else {
        return;
    };
    let Some(level) = model.reasoning_effort else {
        return;
    };
    // `materialize` reads the endpoint into the inline form, so `endpointRef` is gone here; the origin says
    // which endpoint the address and the key came from, and that is the object that declares the levels.
    let Some(name) = origins.endpoint.as_deref() else {
        return;
    };
    let Some(endpoint) = externals.model_endpoints.get(name) else {
        // `materialize` said the endpoint is missing; that issue is the one to fix.
        return;
    };
    let efforts = endpoint
        .spec
        .reasoning
        .get(&model.model)
        .map(|r| r.efforts.as_slice())
        .unwrap_or(&[]);
    if efforts.contains(&level)
        && endpoint
            .spec
            .reasoning
            .get(&model.model)
            .and_then(|r| r.wire)
            .is_none()
    {
        v.add(
            format!("{me} spec.model.reasoningEffort"),
            format!(
                "ModelEndpoint {} declares the levels of the model {} but no wire (spec.reasoning[{}].wire): the platform cannot write the model profile adam needs to send a level",
                name, model.model, model.model
            ),
        );
    }
    if !efforts.contains(&level) {
        let declared = if efforts.is_empty() {
            "none".to_owned()
        } else {
            efforts
                .iter()
                .map(|e| e.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        v.add(
            format!("{me} spec.model.reasoningEffort"),
            format!(
                "{}: ModelEndpoint {} declares no such level for the model {} (it declares {}); a model with no level takes none",
                level.as_str(),
                name,
                model.model,
                declared
            ),
        );
    }
}

/// The model of an adam-rs agent. With a `ModelEndpoint` the address and the key were read from it,
/// and an issue about them is about it: `ModelEndpoint gateway spec.baseUrl`, not a field the config
/// does not have.
pub(super) fn check_model(v: &mut Issues, cfg: &AgentConfig, origins: &Origins) {
    let me = "AgentConfig";
    // `check_config` refused a config with no model already.
    let Some(model) = &cfg.spec.model else {
        return;
    };
    let (base_at, key_at) = match &origins.endpoint {
        Some(endpoint) => (
            format!("ModelEndpoint {endpoint} spec.baseUrl"),
            format!("ModelEndpoint {endpoint} spec.apiKeySecretRef"),
        ),
        None => (
            format!("{me} spec.model.baseUrl"),
            format!("{me} spec.model.apiKeySecretRef"),
        ),
    };
    if model.model.trim().is_empty() {
        v.add(format!("{me} spec.model.model"), "the model alias is empty");
    }
    match (
        &model.endpoint_ref,
        &model.base_url,
        &model.api_key_secret_ref,
    ) {
        // A reference `materialize` could not read: it said so. Here it only has to name something.
        (Some(r), None, None) => {
            let at = format!("{me} spec.model.endpointRef.name");
            if r.name.trim().is_empty() {
                v.add(&at, "the name is empty");
            } else if let Some(issue) = name_issue(&at, &r.name) {
                v.0.push(issue);
            }
        }
        (Some(_), _, _) => v.add(
            format!("{me} spec.model"),
            "endpointRef is exclusive with baseUrl and apiKeySecretRef",
        ),
        (None, Some(base), key) => {
            check_base_url(v, &base_at, base);
            // AD-084: `key` (the default) needs a key; `injector` holds none, and a key beside it is refused.
            // `device` holds none either: it signs in with the issuer's device grant, and adam exits 78 on a key beside it.
            match (model.auth.unwrap_or_default(), key) {
                (aap_api::ModelAuth::Key, Some(key)) => secret_ref(v, &key_at, key),
                (aap_api::ModelAuth::Key, None) => v.add(
                    &key_at,
                    "no key: model.auth is key, which needs one (an apiKeySecretRef, or a ModelEndpoint that has one), or set model.auth to injector or device",
                ),
                (aap_api::ModelAuth::Injector, Some(_)) => v.add(
                    &key_at,
                    "a key beside model.auth injector: the agent holds none, so remove the key (and use a ModelEndpoint that has none)",
                ),
                (aap_api::ModelAuth::Device, Some(_)) => v.add(
                    &key_at,
                    "a key beside model.auth device: the agent signs in and holds none, so remove the key (and use a ModelEndpoint that has none)",
                ),
                (aap_api::ModelAuth::Injector | aap_api::ModelAuth::Device, None) => {}
            }
        }
        (None, None, _) => v.add(
            format!("{me} spec.model"),
            "needs an endpointRef, or a baseUrl with an apiKeySecretRef (a baseUrl alone, with no key, when auth is injector or device)",
        ),
    }
    check_oauth(v, model);
    check_input_modalities(v, model);

    if let Some(body) = &model.extra_body {
        let size = crate::digest::canonical_json(&serde_json::Value::Object(body.clone())).len();
        if size > aap_api::MAX_EXTRA_BODY_BYTES {
            v.add(
                format!("{me} spec.model.extraBody"),
                format!(
                    "{size} bytes of JSON: at most {} (it is one environment variable of the pod)",
                    aap_api::MAX_EXTRA_BODY_BYTES
                ),
            );
        }
        for key in contract::MODEL_EXTRA_BODY_OWNED {
            if body.contains_key(key) {
                v.add(
                    format!("{me} spec.model.extraBody.{key}"),
                    "the runtime owns this member of every request: extraBody may not set it",
                );
            }
        }
    }
    if let Some(window) = model.context_window
        && !(1..=MAX_CONTEXT_WINDOW).contains(&window)
    {
        v.add(
            format!("{me} spec.model.contextWindow"),
            format!("{window}: a number of tokens from 1 to {MAX_CONTEXT_WINDOW} (adam exits 78 on anything else), or leave it out"),
        );
    }
}

/// `model.oauth`, the sign-in of `model.auth: device` (adam-rs ADR 0058; the rules of `adam-service`'s `device_provider`,
/// *verified 2026-12-05*): needed by `device` and refused beside any other mode, an issuer that is `https` (or `http` on a
/// loopback address) with no user name or password in it, and a client and scope with no blank in them. None of it is a secret.
fn check_oauth(v: &mut Issues, model: &aap_api::Model) {
    let at = "AgentConfig spec.model";
    let device = model.auth == Some(aap_api::ModelAuth::Device);
    let Some(oauth) = &model.oauth else {
        if device {
            v.add(
                format!("{at}.oauth"),
                "model.auth is device, which needs the issuer and the public client to sign in to (model.oauth)",
            );
        }
        return;
    };
    if !device {
        v.add(
            format!("{at}.oauth"),
            "model.oauth goes with model.auth device: adam exits 78 on a sign-in beside any other mode",
        );
    }
    let issuer = oauth.issuer.trim();
    match parse_http_url(issuer, false) {
        Err(why) => v.add(
            format!("{at}.oauth.issuer"),
            format!("{:?}: {why}", shown_url(issuer)),
        ),
        Ok(_) if is_plain_http_remote(issuer) => v.add(
            format!("{at}.oauth.issuer"),
            format!(
                "{:?}: plain http is for a loopback address only (adam exits 78): use https",
                shown_url(issuer)
            ),
        ),
        Ok(_) => {}
    }
    if oauth.issuer.chars().count() > aap_api::MAX_OAUTH_URL as usize {
        v.add(
            format!("{at}.oauth.issuer"),
            format!("at most {} characters", aap_api::MAX_OAUTH_URL),
        );
    }
    let word = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_graphic());
    if !word(oauth.client_id.trim())
        || oauth.client_id.chars().count() > aap_api::MAX_OAUTH_WORD as usize
    {
        v.add(
            format!("{at}.oauth.clientId"),
            format!(
                "the public client's id: 1 to {} visible characters, no space",
                aap_api::MAX_OAUTH_WORD
            ),
        );
    }
    if let Some(scope) = &oauth.scope
        && (scope.trim().is_empty()
            || scope.chars().count() > aap_api::MAX_OAUTH_WORD as usize
            || !scope.trim().split(' ').all(word))
    {
        v.add(
            format!("{at}.oauth.scope"),
            format!("words of visible characters joined by single spaces, 1 to {} characters, or leave it out (adam asks for offline_access)", aap_api::MAX_OAUTH_WORD),
        );
    }
}

/// `model.inputModalities`: `text`, or `text` and `image`, each once (adam's `parse_modalities`).
fn check_input_modalities(v: &mut Issues, model: &aap_api::Model) {
    let Some(modalities) = &model.input_modalities else {
        return;
    };
    let at = "AgentConfig spec.model.inputModalities";
    if !modalities.contains(&aap_api::InputModality::Text) {
        v.add(
            at,
            "includes text: adam exits 78 on a model that cannot read text",
        );
    }
    let set: BTreeSet<_> = modalities.iter().collect();
    if set.len() != modalities.len() {
        v.add(at, "names a modality twice");
    }
}
