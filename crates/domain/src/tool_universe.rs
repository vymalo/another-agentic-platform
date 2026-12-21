//! Composing tool universes (AD-089): `flatten` folds the chain a config names into one `Tools`, and `narrow`
//! applies a server's `include` to its provider's own tool list.
//!
//! Both are pure: they read the universes they are given and nothing else, and the same input gives the same
//! output. The reader of a config's references calls `flatten` first and the provider step second, so a server
//! that names a `providerRef` is read as it is today; a test of the reader holds that order.
//!
//! The rules:
//! - Parents come first, in the order `extends` lists them; a later parent wins over an earlier one; the
//!   universe itself wins over all of them.
//! - A server is replaced as a whole entry by name: no field of a replaced entry is kept, so a URL never meets
//!   another entry's headers. The same holds for `githubMcp`.
//! - The universe a config names counts as depth 1; the chain is at most [`MAX_UNIVERSE_DEPTH`] deep and reads
//!   at most [`MAX_UNIVERSES_PER_RESOLUTION`] distinct universes. A cycle is refused, with its path.
//! - `allowInsecureHttp` is read only from the universe the config names.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use aap_api::{
    MAX_UNIVERSE_DEPTH, MAX_UNIVERSES_PER_RESOLUTION, ToolProvider, ToolUniverse, Tools,
    UniverseMcpServer,
};

/// What `flatten` gives: the tools, and what has no inline field.
#[derive(Clone, Debug, PartialEq)]
pub struct Flattened {
    /// The tools, in the shape of the inline `AgentConfig.spec.tools`.
    pub tools: Tools,
    /// The `include` of each server whose winning entry has one, by server name. Not empty lists. The provider step
    /// applies it with [`narrow`], because only it knows the provider's own list.
    pub includes: BTreeMap<String, Vec<String>>,
    /// The universes read, each once, parents before the universes that extend them, the named one last. The
    /// objects whose edit rolls the config, for the `usedBy` of each.
    pub read: Vec<String>,
}

/// Why a chain of universes cannot be flattened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UniverseIssue {
    /// A universe is not there. `named_by` is the universe that lists it, absent for the one the config names.
    NotFound {
        /// The missing universe.
        name: String,
        /// The universe whose `extends` lists it.
        named_by: Option<String>,
    },
    /// A universe is its own ancestor. `path` runs from the one the config names to the repeat, which ends it.
    Cycle {
        /// The loop, for example `a, b, a`.
        path: Vec<String>,
    },
    /// The chain is deeper than [`MAX_UNIVERSE_DEPTH`]. `path` runs from the one the config names to the first link
    /// past the limit.
    TooDeep {
        /// The chain.
        path: Vec<String>,
    },
    /// The chain reads more than [`MAX_UNIVERSES_PER_RESOLUTION`] distinct universes.
    TooMany,
    /// An `include` leaves no tool of a provider that lists some (see [`narrow`]).
    NothingLeft {
        /// The server of the universe.
        server: String,
    },
}

impl fmt::Display for UniverseIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound {
                name,
                named_by: None,
            } => {
                write!(
                    f,
                    "ToolUniverse {name:?} was not found: create it, or name another"
                )
            }
            Self::NotFound {
                name,
                named_by: Some(by),
            } => write!(
                f,
                "ToolUniverse {name:?} was not found, and ToolUniverse {by:?} extends it: create it, or remove it from extends"
            ),
            Self::Cycle { path } => write!(
                f,
                "tool universes extend each other in a loop: {}",
                path.join(" -> ")
            ),
            Self::TooDeep { path } => write!(
                f,
                "tool universes are chained more than {MAX_UNIVERSE_DEPTH} deep: {}",
                path.join(" -> ")
            ),
            Self::TooMany => write!(
                f,
                "one config reaches more than {MAX_UNIVERSES_PER_RESOLUTION} tool universes through extends"
            ),
            Self::NothingLeft { server } => write!(
                f,
                "mcpServers.{server}: include names no tool the provider lists, so no tool would be left"
            ),
        }
    }
}

impl std::error::Error for UniverseIssue {}

/// The universe `name` with every universe it extends folded in, in the rules of the module.
///
/// `universes` is the namespace's universes by name; nothing here reads a namespace.
///
/// # Errors
/// [`UniverseIssue`] for a missing universe, a cycle, a chain over the depth limit, or too many universes.
pub fn flatten(
    name: &str,
    universes: &BTreeMap<String, ToolUniverse>,
) -> Result<Flattened, UniverseIssue> {
    let mut walk = Walk {
        universes,
        read: Vec::new(),
        seen: BTreeSet::new(),
    };
    let mut path = Vec::new();
    let folded = walk.fold(name, None, &mut path)?;
    let root = universes
        .get(name)
        .map(|u| u.spec.allow_insecure_http)
        .unwrap_or_default();
    let mut tools = Tools {
        github_mcp: folded.github_mcp,
        mcp_servers: BTreeMap::new(),
        allow_insecure_http: root,
    };
    let mut includes = BTreeMap::new();
    for (server_name, entry) in folded.servers {
        if !entry.include.is_empty() {
            includes.insert(server_name.clone(), entry.include.clone());
        }
        tools.mcp_servers.insert(server_name, entry.to_server());
    }
    Ok(Flattened {
        tools,
        includes,
        read: walk.read,
    })
}

/// A universe with its parents folded in. `allowInsecureHttp` is not part of it: only the named universe's counts.
struct Folded {
    github_mcp: Option<aap_api::GithubMcp>,
    servers: BTreeMap<String, UniverseMcpServer>,
}

struct Walk<'a> {
    universes: &'a BTreeMap<String, ToolUniverse>,
    read: Vec<String>,
    seen: BTreeSet<String>,
}

impl Walk<'_> {
    fn fold(
        &mut self,
        name: &str,
        named_by: Option<&str>,
        path: &mut Vec<String>,
    ) -> Result<Folded, UniverseIssue> {
        if path.iter().any(|p| p == name) {
            let mut loop_path = path.clone();
            loop_path.push(name.to_owned());
            return Err(UniverseIssue::Cycle { path: loop_path });
        }
        if path.len() >= MAX_UNIVERSE_DEPTH {
            let mut deep = path.clone();
            deep.push(name.to_owned());
            return Err(UniverseIssue::TooDeep { path: deep });
        }
        let Some(universe) = self.universes.get(name) else {
            return Err(UniverseIssue::NotFound {
                name: name.to_owned(),
                named_by: named_by.map(str::to_owned),
            });
        };
        if self.seen.insert(name.to_owned()) && self.seen.len() > MAX_UNIVERSES_PER_RESOLUTION {
            return Err(UniverseIssue::TooMany);
        }
        path.push(name.to_owned());
        let mut out = Folded {
            github_mcp: None,
            servers: BTreeMap::new(),
        };
        for parent in &universe.spec.extends {
            let folded = self.fold(&parent.name, Some(name), path)?;
            if folded.github_mcp.is_some() {
                out.github_mcp = folded.github_mcp;
            }
            out.servers.extend(folded.servers);
        }
        path.pop();
        if let Some(github) = &universe.spec.github_mcp {
            out.github_mcp = Some(github.clone());
        }
        for (server_name, entry) in &universe.spec.mcp_servers {
            out.servers.insert(server_name.clone(), entry.clone());
        }
        // Read order: a universe is listed after the parents it read, once.
        if !self.read.iter().any(|r| r == name) {
            self.read.push(name.to_owned());
        }
        Ok(out)
    }
}

/// What `narrow` gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Narrowed {
    /// The tools to write as the server's allow-list. Never empty when `include` was not: an empty list means "every
    /// tool" to adam, so a result that would be empty is an error and not this.
    pub tools: Vec<String>,
    /// The names of `include` the provider does not list, sorted, each once. An issue of the universe, not a refusal:
    /// the provider may add the tool later.
    pub unknown: Vec<String>,
}

/// The tools a server offers: the provider's own list intersected with the universe's `include`.
///
/// - `include` empty: no narrowing; the provider's list as it is (which may be empty, meaning every tool).
/// - The provider's list empty (every tool) and `include` set: `include` is the whole allow-list; nothing is unknown.
/// - Both set: the provider's tools that `include` names, in the provider's order; the names of `include` the
///   provider does not list are `unknown`.
///
/// # Errors
/// [`UniverseIssue::NothingLeft`] when the provider lists tools, `include` is set and no name of it is listed.
/// Writing the empty result would widen the server to every tool.
pub fn narrow(
    server: &str,
    provider_tools: &[String],
    include: &[String],
) -> Result<Narrowed, UniverseIssue> {
    if include.is_empty() {
        return Ok(Narrowed {
            tools: provider_tools.to_vec(),
            unknown: Vec::new(),
        });
    }
    if provider_tools.is_empty() {
        let mut tools = Vec::new();
        for name in include {
            if !tools.contains(name) {
                tools.push(name.clone());
            }
        }
        return Ok(Narrowed {
            tools,
            unknown: Vec::new(),
        });
    }
    let mut tools: Vec<String> = Vec::new();
    for name in provider_tools {
        if include.contains(name) && !tools.contains(name) {
            tools.push(name.clone());
        }
    }
    let unknown: BTreeSet<String> = include
        .iter()
        .filter(|n| !provider_tools.contains(n))
        .cloned()
        .collect();
    if tools.is_empty() {
        return Err(UniverseIssue::NothingLeft {
            server: server.to_owned(),
        });
    }
    Ok(Narrowed {
        tools,
        unknown: unknown.into_iter().collect(),
    })
}

/// The problem with the `extends` chain of `universe`, read against the universes of its own namespace: a parent that is
/// not there (a parent of another namespace is not there either), a loop, a chain over the depth limit or one that reads
/// too many universes. `universes` is the namespace's universes by name; `universe` itself is read as given.
///
/// This is what a universe's own status says (`Accepted`): the same fault otherwise shows only on the agents that use it.
///
/// # Errors
/// The [`UniverseIssue`] that `flatten` finds first.
pub fn check_chain(
    universe: &ToolUniverse,
    universes: &BTreeMap<String, ToolUniverse>,
) -> Result<Flattened, UniverseIssue> {
    let name = universe.metadata.name.clone().unwrap_or_default();
    let mut all = universes.clone();
    all.insert(name.clone(), universe.clone());
    flatten(&name, &all)
}

/// The names of each server's `include` that its provider does not list, by server, sorted, each once. Only servers with
/// something unknown are in it. A server whose provider is not in `providers`, or lists no tool (every tool), has none:
/// nothing can be said about it. It is a report, never a refusal (`narrow` drops these names without a message).
#[must_use]
pub fn unknown_includes(
    flat: &Flattened,
    providers: &BTreeMap<String, ToolProvider>,
) -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    for (server, include) in &flat.includes {
        let Some(provider) = flat
            .tools
            .mcp_servers
            .get(server)
            .and_then(|s| s.provider_ref.as_ref())
            .and_then(|r| providers.get(&r.name))
        else {
            continue;
        };
        let listed = &provider.spec.mcp.tools;
        let unknown: BTreeSet<String> = if listed.is_empty() {
            BTreeSet::new()
        } else {
            include
                .iter()
                .filter(|n| !listed.contains(n))
                .cloned()
                .collect()
        };
        if !unknown.is_empty() {
            out.insert(server.clone(), unknown.into_iter().collect());
        }
    }
    out
}
