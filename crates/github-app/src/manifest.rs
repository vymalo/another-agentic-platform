//! The manifest GitHub registers an App from.

use aws_lc_rs::digest;
use serde_json::{Value, json};

use crate::ports::AppScope;

/// The permissions a cloud agent's App asks for: write what a coder needs to change code and open a
/// pull request, read what it needs to see checks. The person may revoke the App; nothing more is
/// asked than this envelope.
pub(crate) fn default_permissions() -> Value {
    json!({
        "contents": "write",
        "pull_requests": "write",
        "issues": "write",
        "checks": "read",
        "actions": "read",
        "statuses": "read",
        "metadata": "read",
    })
}

/// The events a cloud agent's App subscribes to (ADR 0135): the work on its issues and pull requests, and
/// the CI results of its commits. `installation` and `installation_repositories` need no subscription.
pub(crate) const DEFAULT_EVENTS: [&str; 9] = [
    "issues",
    "issue_comment",
    "pull_request",
    "pull_request_review",
    "pull_request_review_comment",
    "check_suite",
    "check_run",
    "workflow_run",
    "push",
];

/// The address GitHub posts an App's deliveries to: `<hook_base>/github/apps/<hook>/webhook`.
pub(crate) fn hook_url(hook_base: &url::Url, hook: &str) -> String {
    format!(
        "{}/github/apps/{hook}/webhook",
        hook_base.as_str().trim_end_matches('/')
    )
}

/// A name GitHub accepts (34 characters at most, unique across GitHub): `another-<label>-<hash>`,
/// where the hash is of the person and the scope, so two people with one label do not collide.
pub(crate) fn app_name(person: &str, scope: &AppScope) -> String {
    let label: String = person
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .chars()
        .take(19)
        .collect::<String>()
        .trim_end_matches('-')
        .to_owned();
    let digest = digest::digest(
        &digest::SHA256,
        format!("{person}\n{}", scope.key()).as_bytes(),
    );
    let hash: String = digest
        .as_ref()
        .iter()
        .take(3)
        .map(|b| format!("{b:02x}"))
        .collect();
    if label.is_empty() {
        format!("another-{hash}")
    } else {
        format!("another-{label}-{hash}")
    }
}

/// The manifest for one App. `public_url` is the platform's own address, where GitHub redirects.
///
/// With a `hook_base` the App's webhook is active at the address of its `hook` and subscribes to
/// [`DEFAULT_EVENTS`]; without one it has none.
pub(crate) fn build(
    public_url: &str,
    person: &str,
    scope: &AppScope,
    permissions: &Value,
    hook_base: Option<&url::Url>,
    hook: &str,
) -> Value {
    let base = public_url.trim_end_matches('/');
    let (events, hook_attributes): (Vec<&str>, Value) = match hook_base {
        Some(hook_base) => (
            DEFAULT_EVENTS.to_vec(),
            json!({"url": hook_url(hook_base, hook), "active": true}),
        ),
        None => (
            Vec::new(),
            json!({"url": format!("{base}/github-app/hook"), "active": false}),
        ),
    };
    json!({
        "name": app_name(person, scope),
        "url": base,
        "redirect_url": format!("{base}/github-app/callback"),
        "public": false,
        "default_permissions": permissions,
        "default_events": events,
        "hook_attributes": hook_attributes,
    })
}
