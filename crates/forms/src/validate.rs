//! Validation: the rules of the screens of §60a, then the operator's rules, each error with its **form field**.
//!
//! "The API validates the form with `aap-forms` and `aap-domain::validate` (the reconciler's rules of §59a,
//! so the dashboard refuses what the operator would mark `ConfigInvalid`), then applies" (§60a, *Applying*). The first half is
//! here: [`validate_agent`], [`validate_model`] and [`validate_tool_server`] check what the screens say, render the objects and ask
//! `aap-domain` about them, and name every error by the field of the form it is about. The `aap-domain` issues come in the
//! words of the objects (`AgentConfig spec.harness.adam.coder.github.app.id`); [`FormTarget`] maps them, and what an API server's
//! validation answers (the CEL rules of the CRDs), back to the form.
//!
//! The cheap rules (a name, a count, a range) come first and **a field with an error of its own is not reported twice**.

use std::collections::BTreeSet;

use aap_api::{
    AccessPolicy, AgentConfig, AgentEnvironment, AgentRoute, AgentService, MAX_A2A_ENV,
    ModelEndpoint, SecurityProfile, ToolProvider, ToolUniverse,
};
use aap_domain::{ConfigIssue, Externals, RunPodSettings, name_issue};
use aap_ports::{FieldError, Kind, Stored};
use url::Url;

use crate::agent::{
    A2aEnvForm, A2aSettings, AgentForm, AgentKindForm, ModelChoice, ReferencesForm,
};
use crate::defaults::{Defaults, Deployment, StoreDefault};
use crate::error::{Errors, FormError};
use crate::image::{ImagePolicy, is_host};
use crate::referents::Referents;
use crate::resources::{Resources, to_resources};
use crate::reuse::{EnvironmentForm, PolicyForm, SecurityProfileForm, ToolUniverseForm};
use crate::route::{AgentRouteForm, route_issues};
use crate::secret::{OfferedKeys, SecretPick, is_secret_key_name};
use crate::shared::{BaseUrlForm, ModelEndpointForm, ToolServerForm};
use crate::syntax::{
    chars, has_text, is_account, is_agent_name, is_env_name, is_github_login, is_model_name,
    is_scheme_prefix, is_size_class, is_tag, is_tool_server_name, is_url_path, is_visible_ascii,
    shown,
};

/// The image `aap-domain` is told is the operator's default when the Platform API does not know it. The
/// operator's default is its own setting (the file key `defaults.agentImage`, was `--default-agent-image`); a config with no image is the operator's
/// `ConfigInvalid`, not the dashboard's, so a form with no image must not be refused for it.
pub const DEFAULT_IMAGE_STANDIN: &str = "stand-in.invalid/default-agent-image:unknown";

/// An object that is there and that this version cannot read: not a missing one.
fn unreadable_message(kind: &str, name: &str) -> String {
    format!(
        "the {kind} {name} exists and this version of the dashboard cannot read its spec (it is not the shape of a {kind}): it is not missing, so do not create it; look at it with View YAML"
    )
}

fn blank(pick: &SecretPick) -> bool {
    !has_text(&pick.secret) || !has_text(&pick.key)
}

/// The CRD's own rule for `scaling.idleTimeout` (`^[1-9][0-9]*[smh]$`, 1m to 24h), so a form is refused by field and not by
/// the API server's CEL message.
fn idle_timeout_ok(text: &str) -> bool {
    let Some(unit) = text.chars().last() else {
        return false;
    };
    let digits = &text[..text.len() - unit.len_utf8()];
    let per_unit: u64 = match unit {
        's' => 1,
        'm' => 60,
        'h' => 3600,
        _ => return false,
    };
    if digits.is_empty() || digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    // A number too long for `u64` is far above 24h.
    digits
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(per_unit))
        .is_some_and(|seconds| (60..=86_400).contains(&seconds))
}

/// The refusals of a secret reference: it names a Secret and a key, and the key is offered (AD-030).
fn check_pick(e: &mut Errors, field: &str, pick: &SecretPick, offered: &OfferedKeys) {
    if blank(pick) {
        e.add(
            field,
            "name a Secret and a key of it, from the offered keys",
        );
    } else if offered.takes_any_key(&pick.secret) && !is_secret_key_name(&pick.key) {
        e.add(
            field,
            format!(
                "{} is not the name of a Secret key: 1 to 253 letters, digits, `-`, `_` and `.`, not `.` or `..`, not starting with `..`",
                shown(&pick.key, 64)
            ),
        );
    } else if !offered.contains(pick) {
        e.add(
            field,
            format!(
                "{}/{} is not an offered Secret key: only the keys of an ExternalSecret that carries the label {}: \"true\" can be named",
                shown(&pick.secret, 64),
                shown(&pick.key, 64),
                offered.label()
            ),
        );
    }
}

/// The refusals of an address: `http` or `https`, a host, no user name, password, query or fragment. Never
/// quotes the address (it may carry a password).
fn check_url(e: &mut Errors, field: &str, text: &str) {
    let Ok(url) = Url::parse(text) else {
        e.add(field, "is not a URL");
        return;
    };
    if !matches!(url.scheme(), "http" | "https") {
        e.add(field, "is an http or https URL");
    } else if url.host_str().is_none_or(str::is_empty) {
        e.add(field, "needs a host");
    } else if !url.username().is_empty() || url.password().is_some() {
        e.add(
            field,
            "has no user name or password in it: a secret in a URL reaches the logs",
        );
    } else if url.query().is_some() {
        e.add(field, "has no query: a secret in a URL reaches the logs");
    } else if url.fragment().is_some() {
        e.add(field, "has no fragment");
    }
}

/// The rules of the *Coder* and *Folder agent* screens, the offered keys and the image. Every error with its field.
fn check_agent(
    form: &AgentForm,
    offered: &OfferedKeys,
    images: &ImagePolicy,
    referents: &Referents,
) -> Errors {
    let mut e = Errors::default();
    if !is_agent_name(&form.name) {
        e.add(
            "name",
            "is 2 to 40 characters: a lower-case letter, then lower-case letters, digits and `-`, ending with a letter or a digit",
        );
    }
    if !has_text(&form.title) || chars(&form.title) > 80 {
        e.add("title", "is 1 to 80 characters");
    }
    if form.description.as_deref().is_some_and(|d| chars(d) > 500) {
        e.add("description", "is at most 500 characters");
    }
    if form.tags.len() > 16 {
        e.add("tags", "at most 16 tags");
    }
    if form.account.as_deref().is_some_and(|a| !is_account(a)) {
        e.add(
            "account",
            "is 1 to 128 characters of letters, digits and `.`, `_`, `:`, `/`, `-`: an e-mail address is not an account",
        );
    }
    let mut seen = BTreeSet::new();
    for (i, tag) in form.tags.iter().enumerate() {
        if !is_tag(tag) {
            e.add(
                format!("tags[{i}]"),
                "is 1 to 64 characters: lower-case words joined by `-`",
            );
        } else if !seen.insert(tag) {
            e.add(format!("tags[{i}]"), "is in the list twice");
        }
    }

    match (&form.model, &form.agent) {
        // An A2A image gets no model from the platform (AD-054): the operator refuses one.
        (None, AgentKindForm::A2a(_)) => {}
        (Some(_), AgentKindForm::A2a(_)) => e.add(
            "model",
            "an A2A image gets no model from the platform: it brings its own, in its own variables",
        ),
        (None, _) => e.add("model.endpoint", "name a model endpoint"),
        (
            Some(ModelChoice {
                endpoint,
                model,
                extra_body,
                ..
            }),
            _,
        ) => {
            if !has_text(endpoint) {
                e.add("model.endpoint", "name a model endpoint");
            } else if let Some(issue) = name_issue("model.endpoint", endpoint) {
                e.add("model.endpoint", issue.message);
            }
            if !has_text(model) {
                e.add("model.model", "name a model alias");
            }
            // The schema's bound, asked here so the answer names the field: the domain checks the bytes and
            // the keys a request owns, and the API server checks this one, whose refusal a person could not
            // map to a form field.
            if let Some(body) = extra_body
                && body.len() as u64 > aap_api::MAX_EXTRA_BODY_MEMBERS
            {
                e.add(
                    "model.extraBody",
                    format!(
                        "at most {} members (the schema's bound)",
                        aap_api::MAX_EXTRA_BODY_MEMBERS
                    ),
                );
            }
            if referents
                .unreadable
                .contains(&(Kind::ModelEndpoint, endpoint.clone()))
            {
                e.add(
                    "model.endpoint",
                    unreadable_message("ModelEndpoint", endpoint),
                );
            }
        }
    }
    // The settings of adam (#72) and of its A2A server (#75): an A2A image is not adam, and the platform sets none of them for it.
    if matches!(form.agent, AgentKindForm::A2a(_)) {
        for (field, set) in [
            (
                "maxParallelToolCalls",
                form.max_parallel_tool_calls.is_some(),
            ),
            ("sessions", form.sessions.is_some()),
            ("a2aPush", form.a2a_push.is_some()),
            ("a2aCardSigning", form.a2a_card_signing.is_some()),
            (
                "uploadsInlineMaxBytes",
                form.uploads_inline_max_bytes.is_some(),
            ),
        ] {
            if set {
                e.add(
                    field,
                    "an A2A image is not adam: it serves A2A itself, and the platform sets none of adam's variables for it",
                );
            }
        }
    }
    // The agent's sleep (AD-087): the CRD's own bounds, asked here so the answer names the field; an A2A image has no
    // activity listener to say it is idle.
    if let Some(timeout) = &form.idle_timeout {
        if matches!(form.agent, AgentKindForm::A2a(_)) {
            e.add(
                "idleTimeout",
                "an A2A image has no activity listener, so the platform cannot tell when it is idle: it never sleeps",
            );
        } else if !idle_timeout_ok(timeout) {
            e.add(
                "idleTimeout",
                "is a duration from 1m to 24h, such as 10m: a whole number then s, m or h, with no leading zero",
            );
        }
    }
    if let Some(signing) = &form.a2a_card_signing {
        check_pick(&mut e, "a2aCardSigning.key", &signing.key, offered);
    }
    for name in &form.tool_servers {
        let field = format!("toolServers[{name}]");
        if !has_text(name) {
            e.add(field, "name a tool server");
        } else if let Some(issue) = name_issue(&field, name) {
            e.add(field, issue.message);
        } else if referents
            .unreadable
            .contains(&(Kind::ToolProvider, name.clone()))
        {
            e.add(field, unreadable_message("ToolProvider", name));
        }
    }
    // The agent's own image is the adam-rs agent's; an A2A image names its image in `agent.image`.
    if let Some(image) = &form.image {
        if matches!(form.agent, AgentKindForm::A2a(_)) {
            e.add(
                "image",
                "an A2A image names its image in `agent.image`: one image, one source",
            );
        } else if let Err(why) = images.check(image) {
            e.add("image", why);
        }
    }
    if let Some(audience) = &form.audience {
        if audience.len() > 32 {
            e.add("audience", "at most 32 values");
        }
        for (i, value) in audience.iter().enumerate() {
            if !is_visible_ascii(value) || chars(value) > 64 {
                e.add(
                    format!("audience[{i}]"),
                    "is 1 to 64 visible ASCII characters, with no space or control character",
                );
            }
        }
        if audience.iter().any(|v| v == "*") && audience.len() > 1 {
            e.add("audience", "`*` admits everyone and is only allowed alone");
        }
    }

    check_shared(&mut e, form, referents);

    match &form.agent {
        AgentKindForm::Coder(c) => {
            if !has_text(&c.github.app_id) {
                e.add("agent.github.appId", "name the GitHub App's id");
            }
            check_pick(
                &mut e,
                "agent.github.privateKey",
                &c.github.private_key,
                offered,
            );
            if c.github.owners.is_empty() {
                e.add("agent.github.owners", "name at least one GitHub owner");
            }
            let mut seen = BTreeSet::new();
            for (i, owner) in c.github.owners.iter().enumerate() {
                let field = format!("agent.github.owners[{i}]");
                if owner == "*" {
                    e.add(
                        field,
                        "`*` (every account the App is installed on) is not allowed",
                    );
                } else if !is_github_login(owner) {
                    e.add(field, "is a GitHub login: 1 to 39 letters, digits and `-`");
                } else if !seen.insert(owner) {
                    e.add(field, "is in the list twice");
                }
            }
            let mut seen = BTreeSet::new();
            for (i, owner) in c.create_repo_owners.iter().enumerate() {
                let field = format!("agent.createRepoOwners[{i}]");
                if !c.github.owners.contains(owner) {
                    e.add(field, "is not one of the owners");
                } else if !seen.insert(owner) {
                    e.add(field, "is in the list twice");
                }
            }
            if c.workers.is_some_and(|w| !(1..=16).contains(&w)) {
                e.add("agent.workers", "is 1 to 16");
            }
            if c.opencode_model.as_deref().is_some_and(|m| !has_text(m)) {
                e.add("agent.opencodeModel", "name a model alias, or leave it out");
            }
            match &c.references {
                Some(ReferencesForm::ConfigMap { name, key }) => {
                    if !has_text(name) {
                        e.add(
                            "agent.references.name",
                            "name a ConfigMap of this namespace",
                        );
                    }
                    if !is_secret_key_name(key) {
                        e.add(
                            "agent.references.key",
                            "is the name of the file in the pod: 1 to 253 letters, digits, `-`, `_` and `.`, not `.` or `..`, not starting with `..`",
                        );
                    }
                }
                Some(ReferencesForm::Secret { secret }) => {
                    check_pick(&mut e, "agent.references.secret", secret, offered);
                }
                None => {}
            }
            if let Some(class) = c.run_pod_size_class.as_deref()
                && !is_size_class(class)
            {
                e.add(
                    "agent.runPodSizeClass",
                    "name a size class (lower-case letters, digits and `-`, at most 63 characters), or leave it out",
                );
            }
        }
        AgentKindForm::Folder(f) => {
            for path in f.files.keys() {
                if path == "mcp.json" || path.ends_with("/mcp.json") {
                    e.add(
                        format!("agent.files[{path}]"),
                        "is not part of the folder: the tools of an agent come from the Tool servers screen",
                    );
                } else if crate::defaults::is_deployment_file(path) {
                    e.add(
                        format!("agent.files[{path}]"),
                        "is the deployment's: a file at the top of the folder whose name starts with `.` comes from the folder defaults",
                    );
                }
            }
        }
        AgentKindForm::A2a(a) => {
            if let Err(why) = images.check(&a.image) {
                e.add("agent.image", why);
            }
            if !(1..=65535).contains(&a.port) {
                e.add("agent.port", "is a port number, 1 to 65535");
            }
            for (field, path) in [
                ("agent.cardPath", a.card_path.as_str()),
                ("agent.healthPath", a.health_path.as_str()),
            ] {
                if !is_url_path(path) {
                    e.add(
                        field,
                        "is an absolute path: it starts with `/` and holds no `?`, `#`, space or backslash",
                    );
                }
            }
            if a.env.len() as u64 > MAX_A2A_ENV {
                e.add(
                    "agent.env",
                    format!(
                        "{} variables: at most {MAX_A2A_ENV} (a schema bound)",
                        a.env.len()
                    ),
                );
            }
            let mut names = BTreeSet::new();
            for (i, v) in a.env.iter().enumerate() {
                let field = format!("agent.env[{i}]");
                if !is_env_name(&v.name) {
                    e.add(
                        format!("{field}.name"),
                        "is a variable name: a letter or `_`, then letters, digits and `_`",
                    );
                } else if !names.insert(v.name.as_str()) {
                    e.add(format!("{field}.name"), "is in the list twice");
                }
                match (&v.value, &v.secret) {
                    (Some(_), None) => {}
                    (None, Some(pick)) => {
                        check_pick(&mut e, &format!("{field}.secret"), pick, offered);
                    }
                    _ => e.add(&field, "has exactly one of value and secret"),
                }
            }
            // The platform gives an A2A image no tools, and it brings its own variables: the form's
            // `toolServers` and `allowInsecureHttp` are the adam-rs agent's.
            if !form.tool_servers.is_empty() {
                e.add(
                    "toolServers",
                    "an A2A image gets no tools from the platform: it brings its own",
                );
            }
            if form.allow_insecure_http {
                e.add(
                    "allowInsecureHttp",
                    "an A2A image gets no tools from the platform",
                );
            }
        }
    }
    e
}

/// The shared objects a form names: each a name, never beside the inline form of the same thing (the CRDs' CEL
/// rules, said by field). Whether the object is there is `aap-domain`'s to say.
fn check_shared(e: &mut Errors, form: &AgentForm, referents: &Referents) {
    let tools_inline = !form.tool_servers.is_empty() || form.allow_insecure_http;
    for (field, name, kind, inline) in [
        (
            "environment",
            &form.environment,
            Kind::AgentEnvironment,
            form.image.is_some().then_some("`image`"),
        ),
        (
            "securityProfile",
            &form.security_profile,
            Kind::SecurityProfile,
            None,
        ),
        (
            "toolUniverse",
            &form.tool_universe,
            Kind::ToolUniverse,
            tools_inline.then_some("`toolServers` and `allowInsecureHttp`"),
        ),
        (
            "policy",
            &form.policy,
            Kind::AccessPolicy,
            form.audience.is_some().then_some("`audience`"),
        ),
    ] {
        let Some(name) = name else { continue };
        if field == "toolUniverse" && matches!(form.agent, AgentKindForm::A2a(_)) {
            e.add(
                field,
                "an A2A image gets no tools from the platform: it brings its own",
            );
        } else if let Some(inline) = inline {
            e.add(field, format!("is exclusive with {inline}: set one"));
        } else if !has_text(name) {
            e.add(field, format!("name the {kind}, or leave it out"));
        } else if let Some(issue) = name_issue(field, name) {
            e.add(field, issue.message);
        } else if referents.unreadable.contains(&(kind, name.clone())) {
            e.add(field, unreadable_message(&kind.to_string(), name));
        }
    }
}

// ------------------------------------------------------------------ mapping

/// Which form an error is about, to name its field.
#[derive(Clone, Copy, Debug)]
pub enum FormTarget<'a> {
    /// An agent form. The agent's tool servers are what `toolServers[name]` names.
    Agent(&'a AgentForm),
    /// A model endpoint form.
    Model,
    /// A tool server form.
    ToolServer,
    /// An environment form.
    Environment,
    /// A security profile form.
    SecurityProfile,
    /// A tool universe form.
    ToolUniverse,
    /// An access policy form.
    Policy,
    /// A route form.
    Route,
}

/// An error of the objects, parsed: whose, and where in it.
enum Place<'a> {
    Service(&'a str),
    Config(&'a str),
    Model {
        name: &'a str,
        path: &'a str,
    },
    Tool {
        name: &'a str,
        path: &'a str,
    },
    /// An object of one of the reusable kinds (and a route): its kind, its name and the path from it.
    Reuse {
        kind: &'a str,
        name: &'a str,
        path: &'a str,
    },
    Other,
}

/// Where an issue of `aap-domain` is: `<Kind> <path>`, and, for a referent, `<Kind> <name> <path>` (its issues name
/// the referent, because an agent has several).
fn place_of_issue(field: &str) -> Place<'_> {
    fn named(rest: &str) -> (&str, &str) {
        rest.split_once(' ').unwrap_or(("", rest))
    }
    if let Some(rest) = field.strip_prefix("AgentService ") {
        Place::Service(rest)
    } else if let Some(rest) = field.strip_prefix("AgentConfig ") {
        Place::Config(rest)
    } else if let Some(rest) = field.strip_prefix("ModelEndpoint ") {
        let (name, path) = named(rest);
        Place::Model { name, path }
    } else if let Some(rest) = field.strip_prefix("ToolProvider ") {
        let (name, path) = named(rest);
        Place::Tool { name, path }
    } else if let Some((kind, rest)) = [
        "AgentEnvironment",
        "SecurityProfile",
        "ToolUniverse",
        "AccessPolicy",
        "AgentRoute",
    ]
    .iter()
    .find_map(|k| Some((*k, field.strip_prefix(k)?.strip_prefix(' ')?)))
    {
        let (name, path) = named(rest);
        Place::Reuse { kind, name, path }
    } else {
        Place::Other
    }
}

/// Where an error of a store is: its kind and the path from the object. A store's error names no referent.
fn place_of_error(error: &FieldError) -> Place<'_> {
    let path = error.path.as_str();
    match error.kind {
        Kind::AgentService => Place::Service(path),
        Kind::AgentConfig => Place::Config(path),
        Kind::ModelEndpoint => Place::Model { name: "", path },
        Kind::ToolProvider => Place::Tool { name: "", path },
        Kind::AgentEnvironment
        | Kind::SecurityProfile
        | Kind::ToolUniverse
        | Kind::AccessPolicy
        | Kind::AgentRoute => Place::Reuse {
            kind: "",
            name: "",
            path,
        },
        // The form of this kind arrives with the kind.
        Kind::AgentRevision => Place::Other,
    }
}

/// The part of `path` after `prefix` when `path` is `prefix`, or `prefix` followed by `.` or `[`.
fn under<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    let rest = path.strip_prefix(prefix)?;
    (rest.is_empty() || rest.starts_with('.') || rest.starts_with('[')).then_some(rest)
}

/// `[…]` at the start of `rest`, with its brackets.
fn index(rest: &str) -> &str {
    if !rest.starts_with('[') {
        return "";
    }
    rest.find(']').map_or("", |end| &rest[..=end])
}

/// The field of `server` among the tool servers of an agent form: they are a set, so an element is
/// named by its name (`toolServers[websearch]`), as a file is (`files[skills/x.md]`) and a header
/// (`headers[Authorization]`), and not by a position the client may not share.
fn server_field(form: &AgentForm, server: &str) -> String {
    if form.tool_servers.contains(server) {
        format!("toolServers[{server}]")
    } else {
        "toolServers".to_owned()
    }
}

/// The server a path `spec.tools.mcpServers[id]…` is about.
fn server_of(path: &str) -> Option<&str> {
    let rest = path.strip_prefix("spec.tools.mcpServers[")?;
    rest.find(']').map(|end| &rest[..end])
}

fn agent_field(form: &AgentForm, issue: &Place<'_>, message: &str) -> (String, String) {
    let mut message = message.to_owned();
    let field = match issue {
        Place::Service(path) => service_field(path),
        Place::Config(path) => config_field(form, path),
        Place::Model { name, path } => {
            message = format!("the ModelEndpoint {name} ({path}) is not valid: {message}");
            "model.endpoint".to_owned()
        }
        Place::Tool { name, path } => {
            message = format!("the ToolProvider {name} ({path}) is not valid: {message}");
            // With a universe the servers are its own, and so is the rule about plain http.
            if form.tool_universe.is_some() {
                "toolUniverse".to_owned()
            // The only fix on this form of the one rule that is about the agent.
            } else if message.contains("allowInsecureHttp") {
                "allowInsecureHttp".to_owned()
            } else {
                server_field(form, name)
            }
        }
        Place::Reuse { kind, name, path } => match shared_field(kind) {
            Some(field) => {
                message = format!("the {kind} {name} ({path}) is not valid: {message}");
                field.to_owned()
            }
            None => String::new(),
        },
        Place::Other => String::new(),
    };
    (field, message)
}

/// The field of an agent form that names an object of `kind`.
fn shared_field(kind: &str) -> Option<&'static str> {
    match kind {
        "AgentEnvironment" => Some("environment"),
        "SecurityProfile" => Some("securityProfile"),
        "ToolUniverse" => Some("toolUniverse"),
        "AccessPolicy" => Some("policy"),
        _ => None,
    }
}

fn service_field(path: &str) -> String {
    const MAP: &[(&str, &str)] = &[
        ("spec.authorization", "policy"),
        ("metadata.name", "name"),
        ("spec.configRef", "name"),
        ("spec.description", "description"),
        ("spec.owner", "owner"),
        ("spec.account", "account"),
        ("spec.suspend", "suspend"),
        ("spec.scaling.idleTimeout", "idleTimeout"),
        ("spec.registry.title", "title"),
        ("spec.registry.tags", "tags"),
        ("spec.access.audience", "audience"),
        ("spec.access.allowFrom", "deployment.allowFrom"),
        (
            "spec.interfaces.a2a.bearerTokensSecretRef",
            "deployment.a2aBearer",
        ),
        ("spec.store", "deployment.store"),
        (
            "spec.interfaces.a2a.push.allowedUrls",
            "a2aPush.allowedUrls",
        ),
        (
            "spec.interfaces.a2a.push.giveUpAfterSecs",
            "a2aPush.giveUpAfterSecs",
        ),
        (
            "spec.interfaces.a2a.push.requestTimeoutSecs",
            "a2aPush.requestTimeoutSecs",
        ),
        ("spec.interfaces.a2a.push", "a2aPush"),
        (
            "spec.interfaces.a2a.cardSigning.privateKeySecretRef",
            "a2aCardSigning.key",
        ),
        (
            "spec.interfaces.a2a.cardSigning.keyId",
            "a2aCardSigning.keyId",
        ),
        ("spec.interfaces.a2a.cardSigning.jku", "a2aCardSigning.jku"),
        ("spec.interfaces.a2a.cardSigning", "a2aCardSigning"),
    ];
    for (prefix, field) in MAP {
        if let Some(rest) = under(path, prefix) {
            return if *field == "audience" || *field == "tags" || *field == "a2aPush.allowedUrls" {
                format!("{field}{}", index(rest))
            } else {
                (*field).to_owned()
            };
        }
    }
    String::new()
}

fn config_field(form: &AgentForm, path: &str) -> String {
    const MAP: &[(&str, &str)] = &[
        (
            "spec.harness.adam.coder.github.app.id",
            "agent.github.appId",
        ),
        (
            "spec.harness.adam.coder.github.app.owners",
            "agent.github.owners",
        ),
        (
            "spec.harness.adam.coder.github.app.privateKeySecretRef",
            "agent.github.privateKey",
        ),
        ("spec.harness.adam.coder.github", "agent.github"),
        (
            "spec.harness.adam.coder.createRepoOwners",
            "agent.createRepoOwners",
        ),
        ("spec.harness.adam.coder.workers", "agent.workers"),
        ("spec.harness.adam.coder.prDraft", "agent.prDraft"),
        (
            "spec.harness.adam.coder.opencodeModel",
            "agent.opencodeModel",
        ),
        (
            "spec.harness.adam.coder.languageServers",
            "agent.languageServers",
        ),
        (
            "spec.harness.adam.coder.maxAccessTier",
            "agent.maxAccessTier",
        ),
        ("spec.harness.adam.coder.runPods", "agent.runPodSizeClass"),
        (
            "spec.harness.adam.coder.references.configMapKeyRef.name",
            "agent.references.name",
        ),
        (
            "spec.harness.adam.coder.references.configMapKeyRef.key",
            "agent.references.key",
        ),
        (
            "spec.harness.adam.coder.references.secretKeyRef",
            "agent.references.secret",
        ),
        ("spec.harness.adam.coder.references", "agent.references"),
        (
            "spec.harness.adam.coder.gitAuthor",
            "deployment.coder.gitAuthor",
        ),
        (
            "spec.harness.adam.coder.allowedRepoHosts",
            "deployment.coder.allowedRepoHosts",
        ),
        (
            "spec.harness.adam.coder.githubApiUrl",
            "deployment.coder.githubApiUrl",
        ),
        (
            "spec.harness.adam.maxParallelToolCalls",
            "maxParallelToolCalls",
        ),
        (
            "spec.harness.adam.uploadsInlineMaxBytes",
            "uploadsInlineMaxBytes",
        ),
        ("spec.harness.adam.maxAccessTier", "agent.maxAccessTier"),
        ("spec.harness.adam.sessions.maxOpen", "sessions.maxOpen"),
        (
            "spec.harness.adam.sessions.maxWorking",
            "sessions.maxWorking",
        ),
        ("spec.harness.adam.sessions.maxRounds", "sessions.maxRounds"),
        ("spec.harness.adam.sessions.idleDays", "sessions.idleDays"),
        ("spec.harness.adam.sessions", "sessions"),
        ("spec.harness.adam.agent.folder.files", "agent.files"),
        ("spec.harness.adam.agent.folder", "agent.files"),
        ("spec.harness.adam", "agent"),
        ("spec.harness.a2a.image", "agent.image"),
        ("spec.harness.a2a.port", "agent.port"),
        ("spec.harness.a2a.cardPath", "agent.cardPath"),
        ("spec.harness.a2a.healthPath", "agent.healthPath"),
        ("spec.harness.a2a.env", "agent.env"),
        ("spec.harness.a2a", "agent"),
        ("spec.model.model", "model.model"),
        ("spec.model.endpointRef", "model.endpoint"),
        ("spec.model.extraBody", "model.extraBody"),
        ("spec.model.echoReasoning", "model.echoReasoning"),
        ("spec.model.contextWindow", "model.contextWindow"),
        ("spec.model.reasoningEffort", "model.reasoningEffort"),
        ("spec.model.auth", "model.auth"),
        ("spec.model.oauth.issuer", "model.oauth.issuer"),
        ("spec.model.oauth.clientId", "model.oauth.clientId"),
        ("spec.model.oauth.scope", "model.oauth.scope"),
        ("spec.model.oauth", "model.oauth"),
        ("spec.model.inputModalities", "model.inputModalities"),
        ("spec.model.promptCacheKey", "model.promptCacheKey"),
        ("spec.model", "model"),
        ("spec.tools.githubMcp", "deployment.githubMcp"),
        ("spec.tools.allowInsecureHttp", "allowInsecureHttp"),
        ("spec.environmentRef", "environment"),
        ("spec.securityRef", "securityProfile"),
        ("spec.toolUniverseRef", "toolUniverse"),
        ("spec.environment.image", "image"),
        ("spec.environment.resources", "deployment.resources"),
        ("spec.environment.volumes", "deployment.volumes"),
        ("spec.security", "deployment.security"),
        ("spec.extraEnv", "deployment.extraEnv"),
        ("spec.secretEnv", "deployment.secretEnv"),
    ];
    // `spec.tools` as a whole: an A2A image is refused any tools (AD-054), and which of the form's fields
    // is the one to change is what the form holds.
    if path == "spec.tools" {
        return if !form.tool_servers.is_empty() {
            "toolServers".to_owned()
        } else if form.allow_insecure_http {
            "allowInsecureHttp".to_owned()
        } else {
            "deployment.githubMcp".to_owned()
        };
    }
    if let Some(server) = server_of(path) {
        return server_field(form, server);
    }
    if path.starts_with("spec.tools.mcpServers") {
        // A header variable that two servers want, and the rules about the map as a whole.
        return "toolServers".to_owned();
    }
    for (prefix, field) in MAP {
        if let Some(rest) = under(path, prefix) {
            let keeps_index = matches!(
                *field,
                "agent.createRepoOwners" | "agent.files" | "agent.github.owners" | "agent.env"
            );
            return if keeps_index {
                format!("{field}{}", index(rest))
            } else {
                (*field).to_owned()
            };
        }
    }
    String::new()
}

fn model_field(path: &str) -> String {
    // ADR 0063: a level of one alias is a field of that alias.
    if let Some(rest) = path.strip_prefix("spec.reasoning[")
        && let Some(end) = rest.find(']')
    {
        let alias = &rest[..end];
        let field = if rest[end..].starts_with("].wire") {
            "reasoningWires"
        } else if rest[end..].starts_with("].budgets") {
            "reasoningBudgets"
        } else {
            "reasoning"
        };
        return format!("{field}[{alias}]");
    }
    for (prefix, field) in [
        ("spec.baseUrl.value", "baseUrl.value"),
        ("spec.baseUrl.secretRef", "baseUrl.secret"),
        ("spec.baseUrl", "baseUrl"),
        ("spec.apiKeySecretRef", "apiKey"),
        ("spec.title", "title"),
        ("spec.models", "models"),
    ] {
        if let Some(rest) = under(path, prefix) {
            return if field == "models" {
                format!("{field}{}", index(rest))
            } else {
                field.to_owned()
            };
        }
    }
    String::new()
}

fn tool_field(path: &str) -> String {
    if under(path, "spec.mcp.url").is_some() {
        return "url".to_owned();
    }
    if let Some(rest) = path.strip_prefix("spec.mcp.headers[")
        && let Some(end) = rest.find(']')
    {
        let name = &rest[..end];
        return match &rest[end + 1..] {
            ".prefix" => format!("headers[{name}].prefix"),
            ".secretRef" => format!("headers[{name}].secret"),
            _ => format!("headers[{name}]"),
        };
    }
    if let Some(rest) = under(path, "spec.mcp.tools") {
        return format!("tools{}", index(rest));
    }
    if let Some(rest) = under(path, "spec.mcp.requireApproval") {
        return format!("requireApproval{}", index(rest));
    }
    if let Some(rest) = under(path, "spec.mcp.when.keywords") {
        return format!("when.keywords{}", index(rest));
    }
    for (prefix, field) in [
        ("spec.mcp.optional", "optional"),
        ("spec.mcp.when", "when"),
        ("spec.mcp.files", "files"),
        ("spec.mcp.headers", "headers"),
        ("spec.title", "title"),
    ] {
        if under(path, prefix).is_some() {
            return field.to_owned();
        }
    }
    String::new()
}

/// The field of a form of the four reusable kinds: the forms say the spec's fields by their names, so the path from the object
/// without `spec.` is the field (`volumes[data].mountPath`, `capabilities.drop`).
fn reuse_field(path: &str) -> String {
    path.strip_prefix("spec.").unwrap_or_default().to_owned()
}

/// Name the form field an error of the objects is about. `object_field` is where it was, in the words of
/// the objects, for the error that has no form field to go to.
fn name_error(
    target: FormTarget<'_>,
    origin: &Place<'_>,
    object_field: &str,
    message: &str,
) -> FormError {
    let (field, message) = match target {
        FormTarget::Agent(form) => agent_field(form, origin, message),
        FormTarget::Model => match origin {
            Place::Model { path, .. } => (model_field(path), message.to_owned()),
            _ => (String::new(), message.to_owned()),
        },
        FormTarget::ToolServer => match origin {
            Place::Tool { path, .. } => (tool_field(path), message.to_owned()),
            // A header variable that two of this server's headers want: the probe agent's rule.
            Place::Config(p) if p.starts_with("spec.tools.mcpServers (header Secret key") => {
                ("headers".to_owned(), message.to_owned())
            }
            _ => (String::new(), message.to_owned()),
        },
        FormTarget::Environment
        | FormTarget::SecurityProfile
        | FormTarget::ToolUniverse
        | FormTarget::Policy
        | FormTarget::Route => match origin {
            Place::Reuse { path, .. } => (reuse_field(path), message.to_owned()),
            _ => (String::new(), message.to_owned()),
        },
    };
    if field.is_empty() && !object_field.is_empty() {
        // Unmapped: say where it was, so no error is ever without its place.
        return FormError::new("", format!("{object_field}: {message}"));
    }
    FormError::new(field, message)
}

/// The form errors for what `aap-domain` found (`ConfigIssue`s).
fn from_issues(target: FormTarget<'_>, issues: &[ConfigIssue]) -> Vec<FormError> {
    issues
        .iter()
        .map(|i| name_error(target, &place_of_issue(&i.field), &i.field, &i.message))
        .collect()
}

/// The form errors for what the store answered `Invalid` (an API server's validation, `422`): the same
/// mapping as for `aap-domain`'s issues, from the kind and the path that the store gave.
pub fn from_object_errors(target: FormTarget<'_>, errors: &[FieldError]) -> Vec<FormError> {
    errors
        .iter()
        .map(|e| {
            name_error(
                target,
                &place_of_error(e),
                &format!("{} {}", e.kind, e.path),
                &e.message,
            )
        })
        .collect()
}

fn merge(mut errors: Errors, more: Vec<FormError>) -> Vec<FormError> {
    for e in more {
        // A field with an error of its own is not reported twice; an error of the form as a whole always is.
        if e.field.is_empty() || !errors.has(&e.field) {
            errors.add(e.field, e.message);
        }
    }
    errors.0
}

/// What an edit may not change (§60a, *Coder*: the name is "fixed after create"): a replace of an agent by a form
/// of another name or of another kind. The route names the agent, so the name is the router's to compare with the
/// path as well; the kind is what only the two forms can tell.
pub fn check_replace(current: &AgentForm, new: &AgentForm) -> Vec<FormError> {
    let mut e = Errors::default();
    if current.name != new.name {
        e.add("name", "is fixed after the create");
    }
    if current.kind() != new.kind() {
        e.add(
            "agent.kind",
            "an agent cannot become another kind: a coder, a folder agent and an A2A image are different agents, so make a new one",
        );
    }
    e.0
}

// ----------------------------------------------------------------- entries

/// Validate an agent form, and give the objects to write.
///
/// The screens' rules, the offered keys, the agent's own image against `images` (a tag or a digest, no
/// credentials, an allowed registry: [`ImagePolicy`]), and then `aap_domain::validate` on the rendered objects with
/// `referents` ([`externals`](crate::externals) builds them from the store's lists): the agent is refused here for what the
/// operator would mark `ConfigInvalid`. Every error names its form field; an error in the deployment's part is
/// `deployment.…` (the person cannot edit it: the API's configuration is wrong, and [`Defaults::check`] would have said so).
///
/// # Errors
///
/// Every error found, form rules first, then the operator's, a field once.
pub fn validate_agent(
    form: &AgentForm,
    deployment: &Deployment,
    namespace: &str,
    referents: &Referents,
    offered: &OfferedKeys,
    images: &ImagePolicy,
) -> Result<Resources, Vec<FormError>> {
    let errors = check_agent(form, offered, images, referents);
    let resources = to_resources(form, deployment, namespace);
    let issues = aap_domain::validate(&resources.service, &resources.config, &referents.externals)
        .err()
        .unwrap_or_default();
    let errors = merge(errors, from_issues(FormTarget::Agent(form), &issues));
    if errors.is_empty() {
        Ok(resources)
    } else {
        Err(errors)
    }
}

/// A folder agent that uses what a probe puts to the test, and the objects it needs. Not an agent anyone
/// runs: the way to ask `aap_domain::validate` about a `ModelEndpoint` or a `ToolProvider` is to ask it
/// about an agent that names it, as the operator does.
fn probe(
    namespace: &str,
    endpoint: &str,
    tool_server: Option<&str>,
) -> (AgentService, AgentConfig) {
    use crate::agent::FolderSettings;
    let form = AgentForm {
        name: "probe".to_owned(),
        title: "Probe".to_owned(),
        description: None,
        tags: Vec::new(),
        owner: None,
        account: None,
        suspend: false,
        model: Some(ModelChoice {
            endpoint: endpoint.to_owned(),
            model: "probe".to_owned(),
            extra_body: None,
            echo_reasoning: None,
            context_window: None,
            auth: None,
            wire: None,
            reasoning_effort: None,
            oauth: None,
            input_modalities: None,
            prompt_cache_key: None,
        }),
        tool_servers: tool_server.iter().map(|s| (*s).to_owned()).collect(),
        environment: None,
        security_profile: None,
        tool_universe: None,
        policy: None,
        // The rule about a plain `http://` server is the agent's, and this is not an agent.
        allow_insecure_http: true,
        image: None,
        audience: None,
        max_parallel_tool_calls: None,
        sessions: None,
        a2a_push: None,
        a2a_card_signing: None,
        uploads_inline_max_bytes: None,
        idle_timeout: None,
        agent: AgentKindForm::Folder(FolderSettings {
            files: [("instructions.md".to_owned(), "probe\n".to_owned())].into(),
            max_access_tier: None,
        }),
    };
    let r = to_resources(&form, &probe_deployment(), namespace);
    (r.service, r.config)
}

fn probe_deployment() -> Deployment {
    use aap_api::{PostgresStore, SecretKeyRef, Security, Store};
    Deployment {
        store: Store {
            postgres: PostgresStore {
                secret_ref: Some(SecretKeyRef {
                    name: "probe-db".to_owned(),
                    key: "uri".to_owned(),
                }),
                cnpg: None,
                shared: None,
                cnpg_ref: None,
            },
        },
        a2a_bearer: Some(SecretKeyRef {
            name: "probe-a2a".to_owned(),
            key: "A2A_BEARER_TOKENS".to_owned(),
        }),
        allow_from: Vec::new(),
        security: Security::default(),
        resources: None,
        volumes: Vec::new(),
        github_mcp: None,
        coder: crate::defaults::CoderDeployment::default(),
        extra_env: std::collections::BTreeMap::new(),
        secret_env: Vec::new(),
        folder_files: std::collections::BTreeMap::new(),
    }
}

/// Validate a model endpoint form, and give the object to write. The operator's rules for an endpoint's
/// address and key are `aap-domain`'s, asked through an agent that names it.
///
/// # Errors
///
/// Every error found, a field once.
pub fn validate_model(
    form: &ModelEndpointForm,
    namespace: &str,
    offered: &OfferedKeys,
) -> Result<ModelEndpoint, Vec<FormError>> {
    let mut e = Errors::default();
    if !is_model_name(&form.name) {
        e.add(
            "name",
            "is 1 to 63 characters: a lower-case letter, then lower-case letters, digits and `-`",
        );
    }
    if !has_text(&form.title) || chars(&form.title) > 128 {
        e.add("title", "is 1 to 128 characters");
    }
    match &form.base_url {
        BaseUrlForm::Value(url) => check_url(&mut e, "baseUrl.value", url),
        BaseUrlForm::Secret(pick) => check_pick(&mut e, "baseUrl.secret", pick, offered),
    }
    if let Some(key) = &form.api_key {
        check_pick(&mut e, "apiKey", key, offered);
    }
    if form.models.len() > 32 {
        e.add("models", "at most 32 aliases");
    }
    for (i, alias) in form.models.iter().enumerate() {
        if !has_text(alias) {
            e.add(
                format!("models[{i}]"),
                "name an alias, or take the line out",
            );
        }
    }
    // ADR 0063: the levels each alias accepts, at most 32 aliases and the seven levels once each.
    if form.reasoning.len() > 32 {
        e.add("reasoning", "at most 32 aliases");
    }
    for (alias, levels) in &form.reasoning {
        let at = format!("reasoning[{alias}]");
        if !has_text(alias) {
            e.add(&at, "name an alias, or take the line out");
        }
        if levels.len() > 7 {
            e.add(&at, "at most 7 levels: the vocabulary has seven");
        }
        let mut seen = std::collections::BTreeSet::new();
        for level in levels {
            if !seen.insert(*level) {
                e.add(&at, "a level is listed twice: the levels are a set");
                break;
            }
        }
    }

    // A wire or a budget belongs to an alias of `reasoning`.
    for alias in form.reasoning_wires.keys() {
        if !form.reasoning.contains_key(alias) {
            e.add(
                format!("reasoningWires[{alias}]"),
                "an alias with a wire needs an entry in reasoning",
            );
        }
    }
    for alias in form.reasoning_budgets.keys() {
        if !form.reasoning.contains_key(alias) {
            e.add(
                format!("reasoningBudgets[{alias}]"),
                "an alias with budgets needs an entry in reasoning",
            );
        }
    }

    let object = form.to_resource(namespace);
    let (service, mut config) = probe(namespace, &form.name, None);
    // No key: the endpoint is for agents that hold none (AD-084), so the agent that asks is one of them.
    if let (None, Some(model)) = (&form.api_key, &mut config.spec.model) {
        model.auth = Some(aap_api::ModelAuth::Injector);
    }
    let externals = Externals::default()
        .with_default_image(DEFAULT_IMAGE_STANDIN)
        .with_model_endpoint(object.clone());
    let mut issues: Vec<ConfigIssue> = aap_domain::validate(&service, &config, &externals)
        .err()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| {
            i.field
                .starts_with(&format!("ModelEndpoint {} ", form.name))
        })
        .collect();
    // The object's own rules, which the operator holds it to too: the profile of a model (a wire, its budgets, ADR 0063).
    if let Err(own) = aap_domain::validate_endpoint(&object) {
        for issue in own {
            if !issues.contains(&issue) {
                issues.push(issue);
            }
        }
    }
    let errors = merge(e, from_issues(FormTarget::Model, &issues));
    if errors.is_empty() {
        Ok(object)
    } else {
        Err(errors)
    }
}

/// Validate a tool server form, and give the object to write.
///
/// # Errors
///
/// Every error found, a field once.
pub fn validate_tool_server(
    form: &ToolServerForm,
    namespace: &str,
    offered: &OfferedKeys,
) -> Result<ToolProvider, Vec<FormError>> {
    let mut e = Errors::default();
    if !is_tool_server_name(&form.name) {
        e.add(
            "name",
            "is 1 to 31 characters: a lower-case letter, then lower-case letters, digits and `-`; it prefixes the tools, `<name>__<tool>`",
        );
    }
    if !has_text(&form.title) || chars(&form.title) > 128 {
        e.add("title", "is 1 to 128 characters");
    }
    check_url(&mut e, "url", &form.url);
    if form.headers.len() > 32 {
        e.add("headers", "at most 32 headers");
    }
    for (name, header) in &form.headers {
        check_pick(
            &mut e,
            &format!("headers[{name}].secret"),
            &header.secret,
            offered,
        );
        // Never quoted: it is where a person pastes a token.
        if header
            .prefix
            .as_deref()
            .is_some_and(|p| !is_scheme_prefix(p))
        {
            e.add(
                format!("headers[{name}].prefix"),
                "is an authentication scheme and one space (`Bearer `, `Basic `), or nothing: the secret itself is picked from the Secret keys, never typed here",
            );
        }
    }
    if form.tools.len() > 32 {
        e.add("tools", "at most 32 tools");
    }
    for (i, tool) in form.tools.iter().enumerate() {
        if !has_text(tool) {
            e.add(format!("tools[{i}]"), "name a tool, or take the line out");
        }
    }

    let object = form.to_resource(namespace);
    let issues: Vec<ConfigIssue> = if is_tool_server_name(&form.name) {
        let (service, config) = probe(namespace, "probe-endpoint", Some(&form.name));
        let externals = Externals::default()
            .with_default_image(DEFAULT_IMAGE_STANDIN)
            .with_model_endpoint(probe_endpoint(namespace))
            .with_tool_provider(object.clone());
        aap_domain::validate(&service, &config, &externals)
            .err()
            .unwrap_or_default()
            .into_iter()
            .filter(|i| {
                i.field.starts_with(&format!("ToolProvider {} ", form.name))
                    || i.field
                        .starts_with("AgentConfig spec.tools.mcpServers (header Secret key")
            })
            .collect()
    } else {
        Vec::new()
    };
    let errors = merge(e, from_issues(FormTarget::ToolServer, &issues));
    if errors.is_empty() {
        Ok(object)
    } else {
        Err(errors)
    }
}

fn probe_endpoint(namespace: &str) -> ModelEndpoint {
    use aap_api::{BaseUrl, ModelEndpointSpec, SecretKeyRef};
    let mut object = ModelEndpoint::new(
        "probe-endpoint",
        ModelEndpointSpec {
            title: "Probe".to_owned(),
            base_url: BaseUrl {
                value: Some("https://probe.invalid/v1".to_owned()),
                secret_ref: None,
            },
            api_key_secret_ref: Some(SecretKeyRef {
                name: "probe-models".to_owned(),
                key: "KEY".to_owned(),
            }),
            models: Vec::new(),
            reasoning: std::collections::BTreeMap::new(),
        },
    );
    object.metadata.namespace = Some(namespace.to_owned());
    object
}

impl Defaults {
    /// What is wrong with the defaults, in words for the log of a Platform API that refuses to start. Empty:
    /// a coder and a folder agent made with them pass `aap_domain::validate`.
    ///
    /// The check is the operator's own: it makes a sample agent of each kind from the defaults and validates it,
    /// so a store with no instances, a bearer reference without a key or an `allowFrom` the operator cannot read
    /// is found when the API starts, not when somebody saves.
    pub fn check(&self) -> Vec<String> {
        use crate::agent::{CoderSettings, FolderSettings, GithubAppForm};
        let mut problems = Vec::new();
        let ns = &self.namespace;
        let label = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        if ns.is_empty()
            || ns.len() > 63
            || !ns.chars().all(label)
            || ns.starts_with('-')
            || ns.ends_with('-')
        {
            problems.push(format!(
                "namespace {ns:?} is not a namespace name (a DNS label)"
            ));
        }
        if !has_text(&self.offer_label) || self.offer_label.contains(char::is_whitespace) {
            problems.push("offerLabel is a label key with no space".to_owned());
        }
        for registry in self.allowed_image_registries.iter().flatten() {
            if !is_host(registry) {
                problems.push(format!(
                    "allowedImageRegistries: {registry:?} is a registry host (`ghcr.io`, `registry.example:5000`), with no scheme and no path"
                ));
            }
        }
        if self.max_agents_per_owner == Some(0) {
            problems.push(
                "maxAgentsPerOwner is at least 1: absent is no limit, and 0 would refuse every owned agent".to_owned(),
            );
        }
        problems.extend(self.folder.problems());
        if let StoreDefault::SecretRef(p) = &self.store
            && !p.name.contains("{name}")
        {
            problems.push(
                "store.secretRef.name has no {name} in it: every agent would share one ledger"
                    .to_owned(),
            );
        }
        if let StoreDefault::CnpgRef(r) = &self.store {
            problems.extend(r.problems());
        }
        let sample = |agent: AgentKindForm| AgentForm {
            name: "sample".to_owned(),
            title: "Sample".to_owned(),
            description: None,
            tags: Vec::new(),
            owner: None,
            account: None,
            suspend: false,
            model: Some(ModelChoice {
                endpoint: "probe-endpoint".to_owned(),
                model: "sample".to_owned(),
                extra_body: None,
                echo_reasoning: None,
                context_window: None,
                auth: None,
                wire: None,
                reasoning_effort: None,
                oauth: None,
                input_modalities: None,
                prompt_cache_key: None,
            }),
            tool_servers: BTreeSet::new(),
            allow_insecure_http: false,
            image: None,
            environment: None,
            security_profile: None,
            tool_universe: None,
            policy: None,
            audience: None,
            max_parallel_tool_calls: None,
            sessions: None,
            a2a_push: None,
            a2a_card_signing: None,
            uploads_inline_max_bytes: None,
            idle_timeout: None,
            agent,
        };
        let mut forms = vec![
            sample(AgentKindForm::Coder(CoderSettings {
                github: GithubAppForm {
                    app_id: "Iv1.sample".to_owned(),
                    private_key: SecretPick::new("sample-github-app", "private-key.pem"),
                    owners: vec!["sample".to_owned()],
                },
                create_repo_owners: Vec::new(),
                workers: None,
                pr_draft: None,
                opencode_model: None,
                language_servers: None,
                max_access_tier: None,
                run_pod_size_class: None,
                references: None,
            })),
            sample(AgentKindForm::Folder(FolderSettings {
                files: [("instructions.md".to_owned(), "sample\n".to_owned())].into(),
                max_access_tier: None,
            })),
        ];
        // An A2A image (K11b): its own image, no model, and the two ways to give it a variable.
        let mut a2a = sample(AgentKindForm::A2a(A2aSettings {
            image: DEFAULT_IMAGE_STANDIN.to_owned(),
            port: aap_api::A2A_PORT,
            card_path: aap_api::A2A_CARD_PATH.to_owned(),
            health_path: aap_api::A2A_HEALTH_PATH.to_owned(),
            env: vec![
                A2aEnvForm {
                    name: "LOG_LEVEL".to_owned(),
                    value: Some("info".to_owned()),
                    secret: None,
                },
                A2aEnvForm {
                    name: "API_TOKEN".to_owned(),
                    value: None,
                    secret: Some(SecretPick::new("sample-secrets", "API_TOKEN")),
                },
            ],
        }));
        a2a.model = None;
        forms.push(a2a);
        let mut externals = Externals::default()
            .with_default_image(DEFAULT_IMAGE_STANDIN)
            .with_model_endpoint(probe_endpoint(ns));
        for class in &self.run_pod_size_classes {
            if !is_size_class(class) {
                problems.push(format!(
                    "runPodSizeClasses: {class:?} is not the name of a class (lower-case letters, digits and `-`, at most 63 characters)"
                ));
            }
        }
        let mut classes: Vec<&str> = self
            .run_pod_size_classes
            .iter()
            .map(String::as_str)
            .collect();
        classes.sort_unstable();
        classes.dedup();
        if classes.len() != self.run_pod_size_classes.len() {
            problems.push("runPodSizeClasses: a class is named twice".to_owned());
        }
        if let Some(first) = classes
            .first()
            .filter(|_| classes.iter().all(|c| is_size_class(c)))
        {
            externals = externals.with_run_pods(RunPodSettings::offering(classes.iter().copied()));
            // With run pods the deployment's coder must be able to have them: the sample of a coder that asks for the first
            // class is valid (it has the work volume run pods mount), or the API would refuse every coder form that does.
            let mut with = forms[0].clone();
            if let AgentKindForm::Coder(c) = &mut with.agent {
                c.run_pod_size_class = Some((*first).to_owned());
            }
            forms.push(with);
        }
        for form in &forms {
            let deployment = self.deployment_for(form.kind(), &form.name);
            let resources = to_resources(form, &deployment, ns);
            if let Err(issues) =
                aap_domain::validate(&resources.service, &resources.config, &externals)
            {
                for issue in issues {
                    let e = name_error(
                        FormTarget::Agent(form),
                        &place_of_issue(&issue.field),
                        &issue.field,
                        &issue.message,
                    );
                    problems.push(format!("{:?} agent: {e}", form.kind()));
                }
            }
        }
        problems
    }
}

// ------------------------------------------------- the four reusable kinds

fn check_name(e: &mut Errors, name: &str) {
    if !is_model_name(name) {
        e.add(
            "name",
            "is 1 to 63 characters: a lower-case letter, then lower-case letters, digits and `-`",
        );
    }
}

fn check_title(e: &mut Errors, title: &str) {
    if !has_text(title) || chars(title) > 128 {
        e.add("title", "is 1 to 128 characters");
    }
}

fn finish<T>(e: Errors, object: T) -> Result<T, Vec<FormError>> {
    if e.0.is_empty() { Ok(object) } else { Err(e.0) }
}

/// Validate an environment form, and give the object to write. The rules are those of an inline `environment`
/// (`aap-domain`), which the operator holds the object to.
///
/// # Errors
///
/// Every error found, a field once.
pub fn validate_environment(
    form: &EnvironmentForm,
    namespace: &str,
) -> Result<AgentEnvironment, Vec<FormError>> {
    let mut e = Errors::default();
    check_name(&mut e, &form.name);
    if form.volumes.len() > aap_api::MAX_ENVIRONMENT_VOLUMES {
        e.add("volumes", "at most 16 volumes");
    }
    if form.audience_tokens.len() > aap_api::MAX_ENVIRONMENT_TOKENS {
        e.add("audienceTokens", "at most 8 audience tokens");
    }
    if form.termination_grace_period_seconds.is_some_and(|s| s < 0) {
        e.add("terminationGracePeriodSeconds", "is not negative");
    }
    let object = form.to_resource(namespace);
    let issues = aap_domain::validate_environment(&object)
        .err()
        .unwrap_or_default();
    let errors = merge(e, from_issues(FormTarget::Environment, &issues));
    if errors.is_empty() {
        Ok(object)
    } else {
        Err(errors)
    }
}

/// Validate a security profile form, and give the object to write. A field of the operator's fixed hardening is refused at
/// any value but the safe one, as the CRD refuses it.
///
/// # Errors
///
/// Every error found, a field once.
pub fn validate_security_profile(
    form: &SecurityProfileForm,
    namespace: &str,
) -> Result<SecurityProfile, Vec<FormError>> {
    let mut e = Errors::default();
    check_name(&mut e, &form.name);
    check_title(&mut e, &form.title);
    for (field, value) in [
        ("runAsUser", form.run_as_user),
        ("runAsGroup", form.run_as_group),
        ("fsGroup", form.fs_group),
    ] {
        if value.is_some_and(|n| n < 1) {
            e.add(field, "is 1 or more: the agent never runs as root");
        }
    }
    if let Some(caps) = &form.capabilities {
        if caps.drop.len() > 1 {
            e.add("capabilities.drop", "at most one value, `ALL`");
        }
        if caps.add.len() > 8 {
            e.add("capabilities.add", "at most 8 values");
        }
    }
    let object = form.to_resource(namespace);
    if let Err(aap_domain::SecurityIssue::Loosened { field, .. }) =
        aap_domain::resolve_security(None, Some(&form.name), Some(&object))
    {
        e.add(
            field,
            "is a value the operator never allows: leave it out, or set the safe one",
        );
    }
    finish(e, object)
}

/// Validate a tool universe form, and give the object to write. `others` are the universes of the namespace: the chain it
/// builds on must exist, must not loop and must stay within the depth and size limits, and so must every universe that builds
/// on this one after the change.
///
/// # Errors
///
/// Every error found, a field once.
pub fn validate_tool_universe(
    form: &ToolUniverseForm,
    namespace: &str,
    others: &[Stored],
) -> Result<ToolUniverse, Vec<FormError>> {
    use std::collections::BTreeMap;
    let mut e = Errors::default();
    check_name(&mut e, &form.name);
    if form.extends.len() > aap_api::MAX_EXTENDS {
        e.add("extends", "at most 8 universes");
    }
    let mut seen = BTreeSet::new();
    for (i, parent) in form.extends.iter().enumerate() {
        if !seen.insert(parent.as_str()) {
            e.add(format!("extends[{i}]"), "is in the list twice");
        }
    }
    if form.mcp_servers.len() > aap_api::MAX_UNIVERSE_SERVERS {
        e.add("mcpServers", "at most 32 servers");
    }
    for (name, server) in &form.mcp_servers {
        let at = format!("mcpServers[{name}]");
        if !is_tool_server_name(name) {
            e.add(
                &at,
                "the name is 1 to 31 characters: a lower-case letter, then lower-case letters, digits and `-`; it prefixes the tools",
            );
        }
        match (&server.provider, &server.url) {
            (Some(p), None) if !is_model_name(p) => {
                e.add(format!("{at}.provider"), "is the name of a tool server")
            }
            (Some(_), None) => {}
            (None, Some(url)) => check_url(&mut e, &format!("{at}.url"), url),
            _ => e.add(&at, "has exactly one of provider and url"),
        }
        if !server.include.is_empty() && server.provider.is_none() {
            e.add(format!("{at}.include"), "needs a provider");
        }
        if server.include.len() > aap_api::MAX_UNIVERSE_SERVERS {
            e.add(format!("{at}.include"), "at most 32 tools");
        }
        for (i, tool) in server.include.iter().enumerate() {
            if !has_text(tool) || chars(tool) > 64 {
                e.add(format!("{at}.include[{i}]"), "is 1 to 64 characters");
            }
        }
        if let Some(when) = &server.when
            && (when.keywords.is_empty()
                || when.keywords.len() > 16
                || when.keywords.iter().any(|k| !has_text(k) || chars(k) > 64))
        {
            e.add(
                format!("{at}.when.keywords"),
                "1 to 16 words, each 1 to 64 characters",
            );
        }
    }

    let object = form.to_resource(namespace);
    // The universes of the namespace that can be read, the one being written in place of any of its name.
    let read = |stored: &Stored| -> Option<ToolUniverse> {
        let spec = serde_json::from_value(stored.spec.clone()).ok()?;
        Some(ToolUniverse::new(&stored.name, spec))
    };
    let before: BTreeMap<String, ToolUniverse> = others
        .iter()
        .filter_map(|s| read(s).map(|u| (s.name.clone(), u)))
        .collect();
    let mut after = before.clone();
    after.insert(form.name.clone(), object.clone());
    if !e.has("extends") && is_model_name(&form.name) {
        if let Err(issue) = aap_domain::flatten(&form.name, &after) {
            let at = match &issue {
                aap_domain::UniverseIssue::NotFound {
                    name,
                    named_by: Some(_),
                } => form
                    .extends
                    .iter()
                    .position(|p| p == name)
                    .map_or_else(|| "extends".to_owned(), |i| format!("extends[{i}]")),
                _ => "extends".to_owned(),
            };
            e.add(at, issue.to_string());
        } else {
            // The universes that build on this one: each must still flatten if it did before.
            for other in before.keys().filter(|n| **n != form.name) {
                if aap_domain::flatten(other, &before).is_ok()
                    && let Err(issue) = aap_domain::flatten(other, &after)
                {
                    e.add(
                        "",
                        format!("the universe {other} would be refused after this change: {issue}"),
                    );
                }
            }
        }
    }
    finish(e, object)
}

/// Validate an access policy form, and give the object to write: the grammar and the bounds of an agent's `audience`.
///
/// # Errors
///
/// Every error found, a field once.
pub fn validate_policy(form: &PolicyForm, namespace: &str) -> Result<AccessPolicy, Vec<FormError>> {
    let mut e = Errors::default();
    check_name(&mut e, &form.name);
    check_title(&mut e, &form.title);
    if form.audience.len() > 32 {
        e.add("audience", "at most 32 values");
    }
    for (i, value) in form.audience.iter().enumerate() {
        if chars(value) > 64 || !is_visible_ascii(value) {
            e.add(
                format!("audience[{i}]"),
                "is 1 to 64 visible ASCII characters, with no space or control character",
            );
        }
    }
    if form.audience.iter().any(|a| a == "*") && form.audience.len() > 1 {
        e.add("audience", "the value `*` is only allowed alone");
    }
    finish(e, form.to_resource(namespace))
}

/// Validate a route form, and give the object to write: the bounds of the CRD, said again so that a save is refused by field.
/// Whether the agent exists, the provider is known, a hostname is free or a public route is allowed is the operator's to judge
/// (the route's `Accepted` condition): it depends on state and on a file this process does not read.
///
/// # Errors
///
/// Every error found, a field once.
pub fn validate_route(
    form: &AgentRouteForm,
    namespace: &str,
) -> Result<AgentRoute, Vec<FormError>> {
    let mut e = Errors::default();
    check_name(&mut e, &form.name);
    let object = form.to_resource(namespace);
    for (path, message) in route_issues(&object.spec) {
        // The form's own words: `agentRef.name` is `agent`, `providerRef.name` is `provider`, `tlsSecretRef.name` is `tlsSecret`.
        let field = match path.as_str() {
            "agentRef.name" => "agent".to_owned(),
            "providerRef.name" => "provider".to_owned(),
            "tlsSecretRef.name" => "tlsSecret".to_owned(),
            other => other.to_owned(),
        };
        e.add(field, message);
    }
    finish(e, object)
}
