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
        "statuses": "read",
        "metadata": "read",
    })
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
pub(crate) fn build(
    public_url: &str,
    person: &str,
    scope: &AppScope,
    permissions: &Value,
) -> Value {
    let base = public_url.trim_end_matches('/');
    json!({
        "name": app_name(person, scope),
        "url": base,
        "redirect_url": format!("{base}/github-app/callback"),
        "public": false,
        "default_permissions": permissions,
        "default_events": [],
        // No webhook: the agent reads GitHub, GitHub does not call the agent.
        "hook_attributes": {"url": format!("{base}/github-app/hook"), "active": false},
    })
}
