//! What the store writes on a database as its comment, so that it needs no memory and no object of its own: whose database
//! it is, what to do with it when its service goes, and since when it is kept.
//!
//! `aap-store v1 scope=<namespace> policy=retain|delete [retained=<unix seconds>]`
//!
//! A database whose comment is not this, or whose scope is another, is never touched: two namespaces with a service of the
//! same name do not share a database, the second is refused.

use aap_ports::DeletionPolicy;

const PREFIX: &str = "aap-store v1";

/// The comment of a database the store made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// The scope (namespace) of the service.
    pub scope: String,
    /// What a release does with the data.
    pub policy: DeletionPolicy,
    /// When the data was let go, in seconds since the Unix epoch. `None`: a service runs on it.
    pub retained_at: Option<i64>,
}

impl Record {
    /// A record for a database a service runs on.
    pub fn live(scope: &str, policy: DeletionPolicy) -> Self {
        Self {
            scope: scope.to_owned(),
            policy,
            retained_at: None,
        }
    }

    /// The same record, with the retention mark set.
    pub fn retained(&self, at: i64) -> Self {
        // A kept record says `retain`, whatever it said before: a release that kept the data because the service's policy is
        // `Retain` now must not leave a record that says `delete`.
        Self {
            retained_at: Some(at),
            policy: DeletionPolicy::Retain,
            ..self.clone()
        }
    }

    /// The comment text.
    pub fn render(&self) -> String {
        let policy = match self.policy {
            DeletionPolicy::Retain => "retain",
            DeletionPolicy::Delete => "delete",
        };
        let mut text = format!("{PREFIX} scope={} policy={policy}", self.scope);
        if let Some(at) = self.retained_at {
            text.push_str(&format!(" retained={at}"));
        }
        text
    }

    /// The record a comment holds, or `None` when the comment is not one of ours.
    pub fn parse(comment: &str) -> Option<Self> {
        let rest = comment.strip_prefix(PREFIX)?;
        let (mut scope, mut policy, mut retained_at) = (None, None, None);
        for part in rest.split_whitespace() {
            let (key, value) = part.split_once('=')?;
            match key {
                "scope" => scope = Some(value.to_owned()),
                "policy" => {
                    policy = Some(match value {
                        "retain" => DeletionPolicy::Retain,
                        "delete" => DeletionPolicy::Delete,
                        _ => return None,
                    });
                }
                "retained" => retained_at = Some(value.parse().ok()?),
                _ => return None,
            }
        }
        Some(Self {
            scope: scope.filter(|s| !s.is_empty())?,
            policy: policy?,
            retained_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_round_trips() {
        for policy in [DeletionPolicy::Retain, DeletionPolicy::Delete] {
            let live = Record::live("agents", policy);
            assert_eq!(Record::parse(&live.render()), Some(live.clone()));
            let kept = live.retained(1_700_000_000);
            assert_eq!(Record::parse(&kept.render()), Some(kept));
        }
    }

    #[test]
    fn a_comment_that_is_not_ours_is_no_record() {
        for text in [
            "",
            "my database",
            "aap-store v2 scope=a policy=retain",
            "aap-store v1 policy=retain",
            "aap-store v1 scope=a policy=keep",
            "aap-store v1 scope=a policy=retain retained=soon",
            "aap-store v1 scope=a policy=retain extra=1",
        ] {
            assert_eq!(Record::parse(text), None, "{text:?}");
        }
    }
}
