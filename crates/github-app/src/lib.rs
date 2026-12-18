//! The GitHub App manifest flow: the identity of a cloud agent on GitHub.
//!
//! A person who wants a Kombi (a cloud agent) to act under its own GitHub identity starts the flow
//! here. The platform builds the App's *manifest* for them ([`GithubAppFlow::start`]); the person
//! confirms it once on GitHub; GitHub redirects the browser back with a one-hour `code`; the platform
//! trades the code for the App's credentials (`POST /app-manifests/{code}/conversions`,
//! [`GithubAppFlow::complete`]), writes the private key to a [`SecretWriter`] and records which App
//! belongs to whom in an [`AppRegistry`]. The key is **write-only**: no method of this crate reads
//! a secret back, no answer carries one and no log line or error holds one.
//!
//! The scope is the person's choice ([`AppScope`]): one App for the person (every Kombi of theirs
//! acts as it) or one App for a named Kombi. [`GithubAppFlow::resolve`] gives a Kombi its App: its
//! own if it has one, else the person's.
//!
//! The HTTP surface is [`router`] (`/github-app/...`), to merge beside the Platform API's router.
//!
//! *Verified 2026-12-18 against docs.github.com* ("Registering a GitHub App from a manifest"): the
//! manifest is POSTed by the person's browser to `https://github.com/settings/apps/new?state=<state>`
//! (`https://github.com/organizations/<org>/settings/apps/new` for an organisation); GitHub redirects
//! to `redirect_url` with `code` and the same `state`; `POST /app-manifests/{code}/conversions`
//! needs no authentication, answers `201` with `id`, `slug`, `pem`, `webhook_secret` and
//! `client_secret`, and the code expires after one hour. *Unverified:* that GitHub answers `404` for
//! a used or expired code (the code here takes any `4xx` as "refused").

#![warn(missing_docs)]

mod client;
mod flow;
mod http;
mod manifest;
mod memory;
mod ports;
mod state;

pub use client::{ClientError, HttpGithubAppSource};
pub use flow::{Completed, FlowConfig, FlowError, GithubAppFlow, Start};
pub use http::{RESOLVE_PERMISSION, router};
pub use memory::{MemoryAppRegistry, MemorySecretWriter};
pub use ports::{
    AppRecord, AppRegistry, AppScope, AppSecrets, PRIVATE_KEY_SECRET_KEY, RegistryError,
    SecretError, SecretPath, SecretValue, SecretWriter,
};
