//! `spec.adam`: the worker settings and the A2A blocks.

use std::collections::BTreeSet;

use aap_api::{AgentConfig, Tools};

use super::coder::{check_coder, check_folder};
use super::environment::check_image_ref;
use super::{Issues, secret_ref};
use crate::syntax::{is_env_name, parse_http_url, shown_url};

/// The rules of the adam-rs block that need the config alone.
pub(super) fn check_adam(v: &mut Issues, cfg: &AgentConfig, adam: &aap_api::Adam) {
    let me = "AgentConfig";
    let coder = adam.coder.as_ref();
    // `adam-agent` is a folder agent or, over the embedded agent, the coder profile (the image has had one binary since adam-rs v0.18).
    if adam.is_coder() {
        let name = "adam-agent";
        for (id, server) in &cfg.spec.tools.mcp_servers {
            if !server.require_approval.is_empty() {
                v.add(
                    format!("{me} spec.tools.mcpServers[{id}].requireApproval"),
                    "the coder never asks before a tool: give it a server, or a ToolProvider, with no requireApproval",
                );
            }
        }
        if adam.agent.embedded.is_none() || adam.agent.folder.is_some() || coder.is_none() {
            v.add(
                format!("{me} spec.harness.adam"),
                format!("binary {name} as the coder needs agent.embedded and the coder block, and no folder"),
            );
        }
        if adam.max_access_tier.is_some() {
            v.add(
                format!("{me} spec.harness.adam.maxAccessTier"),
                "maxAccessTier is for an agent folder; the coder has coder.maxAccessTier",
            );
        }
    } else if adam.agent.folder.is_none() || coder.is_some() {
        v.add(
            format!("{me} spec.harness.adam"),
            "binary adam-agent needs agent.folder and no coder block, or agent.embedded and the coder block",
        );
    }

    if let Some(folder) = &adam.agent.folder {
        check_folder(v, folder);
    }
    if let Some(coder) = coder {
        check_coder(v, cfg, coder);
    }
    check_worker_settings(v, adam);
}

/// The bounds of adam for `maxParallelToolCalls` and `sessions` (adam-rs `crates/adam-service/src/config.rs`, *verified 2026-12-05*): the
/// CRD says the same, and adam would exit 78 on a value outside them, so a pod that cannot start is refused here, naming the field.
fn check_worker_settings(v: &mut Issues, adam: &aap_api::Adam) {
    let at = "AgentConfig spec.harness.adam";
    if let Some(n) = adam.uploads_inline_max_bytes
        && !(1..=268_435_456).contains(&n)
    {
        v.add(
            format!("{at}.uploadsInlineMaxBytes"),
            format!(
                "{n}: a whole number of bytes from 1 to 268435456 (256 MiB; adam exits 78 on anything else), or leave it out"
            ),
        );
    }
    if let Some(n) = adam.max_parallel_tool_calls
        && !(1..=32).contains(&n)
    {
        v.add(
            format!("{at}.maxParallelToolCalls"),
            format!(
                "{n}: a whole number from 1 to 32 (adam exits 78 on anything else), or leave it out"
            ),
        );
    }
    let Some(sessions) = &adam.sessions else {
        return;
    };
    let mut all_in_bounds = true;
    for (field, value, low, high) in [
        ("maxOpen", sessions.max_open, 1, 100),
        ("maxWorking", sessions.max_working, 1, 32),
        ("maxRounds", sessions.max_rounds, 2, 200),
        ("idleDays", sessions.idle_days, 1, 365),
    ] {
        if let Some(n) = value
            && !(low..=high).contains(&n)
        {
            all_in_bounds = false;
            v.add(
                format!("{at}.sessions.{field}"),
                format!("{n}: a whole number from {low} to {high} (adam exits 78 on anything else), or leave it out"),
            );
        }
    }
    // A bound that is wrong is its own issue: the pair is judged only when both are fine.
    if all_in_bounds && let Some(working) = sessions.max_working {
        let open = sessions
            .max_open
            .unwrap_or(aap_api::SESSION_MAX_OPEN_DEFAULT);
        if working > open {
            v.add(
                format!("{at}.sessions.maxWorking"),
                format!(
                    "{working} is more than maxOpen ({open}{}): adam exits 78 on a conflict",
                    if sessions.max_open.is_none() {
                        ", its default"
                    } else {
                        ""
                    }
                ),
            );
        }
    }
}

/// The rules of a bring-your-own A2A image (AD-054): its own fields, and the adam-rs fields it has no
/// use for and would otherwise be a lie.
/// A path that can be a URL's path as it is: absolute, and nothing that would end it or be escaped
/// (`?` starts a query, `#` a fragment, a space and a backslash are not the same byte in a URL).
fn is_url_path(path: &str) -> bool {
    path.starts_with('/')
        && !path
            .chars()
            .any(|c| matches!(c, '?' | '#' | ' ' | '\\') || c.is_control())
}

pub(super) fn check_a2a(v: &mut Issues, cfg: &AgentConfig, a2a: &aap_api::A2a) {
    let me = "AgentConfig";
    let at = format!("{me} spec.harness.a2a");
    check_image_ref(v, &format!("{at}.image.ref"), &a2a.image.reference);
    if !(1..=65535).contains(&a2a.port) {
        v.add(
            format!("{at}.port"),
            format!("{}: a port number, 1 to 65535", a2a.port),
        );
    }
    if !is_url_path(&a2a.card_path) {
        v.add(
            format!("{at}.cardPath"),
            "an absolute path that is a path and nothing else: it starts with `/` and holds no `?`, `#`, space or backslash (the registry lists it as the card's URL)",
        );
    }
    if !is_url_path(&a2a.health_path) {
        v.add(
            format!("{at}.healthPath"),
            "an absolute path: it starts with `/` and holds no `?`, `#`, space or backslash",
        );
    }
    let mut names = BTreeSet::new();
    for (i, e) in a2a.env.iter().enumerate() {
        let env_at = format!("{at}.env[{i}]");
        if !is_env_name(&e.name) {
            v.add(
                format!("{env_at}.name"),
                "not a variable name ([A-Za-z_][A-Za-z0-9_]*)",
            );
        } else if !names.insert(e.name.as_str()) {
            v.add(
                format!("{env_at}.name"),
                "two variables of the image have this name",
            );
        }
        match (&e.value, &e.secret_key_ref) {
            (Some(_), None) => {}
            (None, Some(r)) => secret_ref(v, &format!("{env_at}.secretKeyRef"), r),
            _ => v.add(&env_at, "exactly one of value and secretKeyRef"),
        }
    }
    if a2a.env.len() as u64 > aap_api::MAX_A2A_ENV {
        v.add(
            format!("{at}.env"),
            format!(
                "{} variables: at most {} (a schema bound)",
                a2a.env.len(),
                aap_api::MAX_A2A_ENV
            ),
        );
    }

    // The adam-rs fields an A2A image has no use for: the platform would render them and the image
    // would never read them.
    if cfg.spec.environment.image.is_some() {
        v.add(
            format!("{me} spec.environment.image"),
            "an a2a harness names its image in spec.harness.a2a.image: one image, one source",
        );
    }
    if cfg.spec.environment.cache.is_some() {
        v.add(
            format!("{me} spec.environment.cache"),
            "an a2a image has no package cache: the platform mounts none",
        );
    }
    if !cfg.spec.environment.volumes.is_empty() {
        v.add(
            format!("{me} spec.environment.volumes"),
            "an a2a image has no work volume: the platform mounts none",
        );
    }
    if !cfg.spec.environment.audience_tokens.is_empty() {
        v.add(
            format!("{me} spec.environment.audienceTokens"),
            "an a2a image gets no audience token: the platform mounts none",
        );
    }
    if cfg.spec.tools != Tools::default() {
        v.add(
            format!("{me} spec.tools"),
            "an a2a image gets no tools from the platform: it brings its own",
        );
    }
    if !cfg.spec.extra_env.is_empty() {
        v.add(
            format!("{me} spec.extraEnv"),
            "an a2a image gets no extraEnv: spec.harness.a2a.env is the one way to set a variable",
        );
    }
    if !cfg.spec.secret_env.is_empty() {
        v.add(
            format!("{me} spec.secretEnv"),
            "an a2a image gets no secretEnv: spec.harness.a2a.env is the one way to set a variable",
        );
    }
}

/// `interfaces.a2a.push` and `interfaces.a2a.cardSigning` (adam-rs ADR 0030; the chart's `_validate.tpl` rules, *verified
/// 2026-12-05*): the webhooks' allow-list, the bounds, and a signing key that is a Secret key. An image that serves A2A itself
/// gets neither: the operator invents no variable for it.
pub(super) fn check_a2a_server(v: &mut Issues, a2a: &aap_api::A2aInterface, own_image: bool) {
    let at = "AgentService spec.interfaces.a2a";
    if own_image && (a2a.push.is_some() || a2a.card_signing.is_some()) {
        v.add(
            format!("{at}.{}", if a2a.push.is_some() { "push" } else { "cardSigning" }),
            "an a2a image serves A2A itself and gets only the variables of its own config (spec.harness.a2a.env): the platform sets none of adam's",
        );
    }
    if !a2a.enabled && (a2a.push.is_some() || a2a.card_signing.is_some()) {
        v.add(
            format!("{at}.enabled"),
            "push and cardSigning settle how the A2A server behaves, and A2A is off",
        );
    }
    if let Some(push) = &a2a.push {
        if push.allowed_urls.is_empty() {
            v.add(
                format!("{at}.push.allowedUrls"),
                "an empty list is push off: leave `push` out, or name the webhooks a client may use",
            );
        }
        if push.allowed_urls.len() as u64 > aap_api::MAX_PUSH_URLS {
            v.add(
                format!("{at}.push.allowedUrls"),
                format!(
                    "{} entries: at most {} (a schema bound)",
                    push.allowed_urls.len(),
                    aap_api::MAX_PUSH_URLS
                ),
            );
        }
        let mut seen = BTreeSet::new();
        for (i, url) in push.allowed_urls.iter().enumerate() {
            let field = format!("{at}.push.allowedUrls[{i}]");
            let text = url.0.as_str();
            if text.trim().is_empty()
                || text
                    .chars()
                    .any(|c| c == ',' || c.is_whitespace() || c.is_control())
            {
                v.add(&field, "non-empty text with no comma or space: a URL prefix such as https://hooks.example.com/a2a/, or a host such as hooks.example.com");
            } else if text.chars().count() > aap_api::MAX_PUSH_URL_LEN {
                v.add(
                    &field,
                    format!("at most {} characters", aap_api::MAX_PUSH_URL_LEN),
                );
            } else if text.to_ascii_lowercase().starts_with("http://") {
                v.add(&field, "plain http is refused: push webhooks are https (http is for a loopback webhook in development, which the platform does not offer)");
            } else if !seen.insert(text.to_ascii_lowercase()) {
                v.add(&field, "is in the list twice");
            }
        }
        for (field, value, high) in [
            (
                "giveUpAfterSecs",
                push.give_up_after_secs,
                aap_api::MAX_PUSH_GIVE_UP_SECS,
            ),
            (
                "requestTimeoutSecs",
                push.request_timeout_secs.map(i64::from),
                i64::from(aap_api::MAX_PUSH_REQUEST_SECS),
            ),
        ] {
            if let Some(n) = value
                && !(1..=high).contains(&n)
            {
                v.add(
                    format!("{at}.push.{field}"),
                    format!("{n}: a whole number from 1 to {high} (adam exits 78 on anything else), or leave it out"),
                );
            }
        }
    }
    if let Some(signing) = &a2a.card_signing {
        secret_ref(
            v,
            &format!("{at}.cardSigning.privateKeySecretRef"),
            &signing.private_key_secret_ref,
        );
        if let Some(id) = &signing.key_id
            && (id.is_empty()
                || id.chars().count() > aap_api::MAX_CARD_SIGNING_TEXT as usize
                || !id.chars().all(|c| c.is_ascii_graphic()))
        {
            v.add(
                format!("{at}.cardSigning.keyId"),
                format!("1 to {} visible characters, no space, or leave it out (the key's thumbprint is used)", aap_api::MAX_CARD_SIGNING_TEXT),
            );
        }
        if let Some(jku) = &signing.jku {
            let ok = jku.chars().count() <= aap_api::MAX_CARD_SIGNING_TEXT as usize
                && jku.to_ascii_lowercase().starts_with("https://")
                && parse_http_url(jku, false).is_ok();
            if !ok {
                v.add(
                    format!("{at}.cardSigning.jku"),
                    format!("{:?}: an https URL with a host and no user name or password, at most {} characters, where clients fetch the key set", shown_url(jku), aap_api::MAX_CARD_SIGNING_TEXT),
                );
            }
        }
    }
}
