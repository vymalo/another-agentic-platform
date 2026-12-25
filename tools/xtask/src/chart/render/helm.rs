//! `helm template` of the chart, and what a check asks of a render.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use regex_lite::Regex;

use crate::util::{Cmd, TempDir, root};

pub const RELEASE: &str = "aap-operator";
pub const NAMESPACE: &str = "another-agentic-system";

pub struct Helm {
    chart: PathBuf,
}

/// The arguments of a render, one word each: `-f <file>` for a file under `deploy/operator` (`tests/api.values.yaml`), `--set-json`
/// for `json:<key>=<value>`, `--set-string` for `string:<key>=<value>`, and `--set` for any other `<key>=<value>`.
fn helm_args(chart: &Path, values: &[&str]) -> Vec<String> {
    let mut args = Vec::new();
    for value in values {
        let (flag, value) = if let Some(json) = value.strip_prefix("json:") {
            ("--set-json", json.to_string())
        } else if let Some(text) = value.strip_prefix("string:") {
            ("--set-string", text.to_string())
        } else if value.ends_with(".yaml") && !value.contains('=') {
            ("-f", chart.join(value).to_string_lossy().into_owned())
        } else {
            ("--set", (*value).to_string())
        };
        args.extend([flag.to_string(), value]);
    }
    args
}

impl Helm {
    /// Helm 4 only (AD-067): the goldens are what Helm 4 renders (each document ends with an empty line, which Helm 3 does not
    /// write). A Helm 3 is refused here, before any check can pass by accident.
    pub fn new() -> Result<Self> {
        let version = Cmd::new("helm")
            .args(["version", "--template", "{{.Version}}"])
            .output()?;
        if !version.starts_with("v4.") {
            bail!(
                "this job needs Helm 4 (AD-067: Helm 4 only, no Helm 3 path); `helm version` says '{version}'"
            );
        }
        Ok(Self {
            chart: root().join("deploy/operator"),
        })
    }

    pub fn chart(&self) -> &Path {
        &self.chart
    }

    /// A copy of the chart in `dir`, for a render of a changed chart: the chart itself is not touched.
    pub fn copy_to(&self, dir: &TempDir) -> Result<PathBuf> {
        let copy = dir.path().join("operator");
        Cmd::new("cp")
            .arg("-R")
            .arg(&self.chart)
            .arg(&copy)
            .output()?;
        Ok(copy)
    }

    /// The text of a file under `deploy/operator`.
    pub fn read(&self, file: &str) -> Result<String> {
        let path = self.chart.join(file);
        std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))
    }

    /// `helm template` of a chart directory: the render, or what helm says.
    pub fn template(
        &self,
        chart: &Path,
        namespace: &str,
        values: &[&str],
        more: &[&str],
    ) -> Result<Result<Render, String>> {
        let (code, out, err) = Cmd::new("helm")
            .args(["template", RELEASE])
            .arg(chart)
            .args(["--namespace", namespace])
            .args(helm_args(&self.chart, values))
            .args(more)
            .capture()?;
        Ok(if code == 0 { Ok(Render(out)) } else { Err(err) })
    }

    /// The chart in a namespace of its own. A render that fails is an error of the job: every check on it would mean nothing.
    pub fn render_in(&self, namespace: &str, values: &[&str]) -> Result<Render> {
        match self.template(&self.chart, namespace, values, &[])? {
            Ok(render) => Ok(render),
            Err(err) => bail!("the chart does not render with {values:?}: {err}"),
        }
    }

    pub fn render(&self, values: &[&str]) -> Result<Render> {
        self.render_in(NAMESPACE, values)
    }

    /// The render fails, and says why.
    pub fn refused(&self, message: &str, values: &[&str]) -> Result<Result<(), String>> {
        Ok(match self.template(&self.chart, NAMESPACE, values, &[])? {
            Ok(_) => Err("it renders".into()),
            Err(err) if err.contains(message) => Ok(()),
            Err(err) => Err(format!("helm says something else: {err}")),
        })
    }
}

/// Whether a line of the text matches, as `grep -E` reads it.
fn matches(text: &str, pattern: &str) -> bool {
    let re = Regex::new(pattern).unwrap_or_else(|e| panic!("the pattern {pattern}: {e}"));
    text.lines().any(|l| re.is_match(l))
}

fn count(text: &str, pattern: &str) -> usize {
    let re = Regex::new(pattern).unwrap_or_else(|e| panic!("the pattern {pattern}: {e}"));
    text.lines().filter(|l| re.is_match(l)).count()
}

/// Everything the chart rendered.
pub struct Render(pub String);

impl Render {
    /// Every pattern matches a line of the whole render.
    pub fn has(&self, patterns: &[&str]) -> bool {
        patterns.iter().all(|p| matches(&self.0, p))
    }

    /// No line of the whole render matches. An empty render has nothing to lack, so it does not count.
    pub fn lacks(&self, pattern: &str) -> bool {
        !self.0.trim().is_empty() && !matches(&self.0, pattern)
    }

    /// Every document of one kind.
    pub fn kind(&self, kind: &str) -> Vec<Doc> {
        let line = format!("kind: {kind}");
        self.0
            .split("---\n")
            .filter(|doc| doc.lines().any(|l| l == line))
            .map(|doc| Doc(doc.to_string()))
            .collect()
    }

    /// The document(s) of one kind and name, joined.
    pub fn doc(&self, kind: &str, name: &str) -> Doc {
        let (kind, name) = (format!("kind: {kind}"), format!("  name: {name}"));
        let mut found = String::new();
        let mut doc = String::new();
        for line in self.0.lines().chain(["---"]) {
            if line == "---" {
                if doc.lines().any(|l| l == kind) && doc.lines().any(|l| l == name) {
                    found.push_str(&doc);
                }
                doc.clear();
            } else {
                doc.push_str(line);
                doc.push('\n');
            }
        }
        Doc(found)
    }

    /// The egress rules of a NetworkPolicy, in order.
    pub fn egress(&self, name: &str) -> Vec<Doc> {
        self.doc("NetworkPolicy", name).items("  egress:")
    }
}

/// The documents of one kind and name. They may not exist: then it neither has nor lacks anything.
pub struct Doc(pub String);

impl Doc {
    /// Every pattern matches a line of it.
    pub fn has(&self, patterns: &[&str]) -> bool {
        !self.0.is_empty() && patterns.iter().all(|p| matches(&self.0, p))
    }

    /// It holds every one of these texts, as they are.
    pub fn says(&self, texts: &[&str]) -> bool {
        !self.0.is_empty() && texts.iter().all(|t| self.0.contains(t))
    }

    /// Each of these is a whole line of it.
    pub fn lines(&self, lines: &[&str]) -> bool {
        lines.iter().all(|line| self.0.lines().any(|l| l == *line))
    }

    /// It exists, and no pattern matches a line of it.
    pub fn lacks(&self, patterns: &[&str]) -> bool {
        !self.0.is_empty() && !patterns.iter().any(|p| matches(&self.0, p))
    }

    /// How many lines match.
    pub fn count(&self, pattern: &str) -> usize {
        count(&self.0, pattern)
    }

    /// The lines after `start` that are indented deeper than it, without those of any later block.
    pub fn block(&self, start: &str) -> Vec<&str> {
        let depth = |l: &str| l.len() - l.trim_start().len();
        self.0
            .lines()
            .skip_while(|l| *l != start)
            .skip(1)
            .take_while(|l| depth(l) > depth(start))
            .collect()
    }

    /// The same lines, as a document of their own.
    pub fn part(&self, start: &str) -> Doc {
        Doc(self.block(start).iter().flat_map(|l| [l, "\n"]).collect())
    }

    /// The entries of the list under `start`, each a document of its own.
    pub fn items(&self, start: &str) -> Vec<Doc> {
        let mut items: Vec<Doc> = Vec::new();
        let mut dash = None;
        for line in self.block(start) {
            let depth = line.len() - line.trim_start().len();
            let first = *dash.get_or_insert(depth);
            if depth == first && line.trim_start().starts_with("- ") {
                items.push(Doc(String::new()));
            }
            if let Some(item) = items.last_mut() {
                item.0.push_str(line);
                item.0.push('\n');
            }
        }
        items
    }

    pub fn exists(&self) -> bool {
        !self.0.is_empty()
    }

    /// The namespaces it is in, sorted.
    pub fn namespaces(&self) -> Vec<&str> {
        let mut all: Vec<_> = self
            .0
            .lines()
            .filter_map(|l| l.strip_prefix("  namespace: "))
            .collect();
        all.sort_unstable();
        all
    }

    /// The rules of a Role, one line each: `<groups> <resources> <verbs>`, as the READMEs of the crates list them.
    pub fn rules(&self) -> Vec<String> {
        let after = |line: &str, key: &str| {
            line.split_once(key)
                .map(|(_, v)| v.trim_start().to_string())
        };
        let (mut groups, mut resources) = (String::new(), String::new());
        let mut rules = Vec::new();
        for line in self.0.lines().filter(|l| !l.trim_start().starts_with('#')) {
            if let Some(v) = after(line, "apiGroups:") {
                groups = v;
            }
            if let Some(v) = after(line, "resources:") {
                resources = v;
            }
            if let Some(verbs) = after(line, "verbs:") {
                rules.push(format!("{groups} {resources} {verbs}"));
            }
        }
        rules
    }
}

/// The literal blocks `config.yaml: |` of a render of one template, unindented: the file a pod mounts, joined over its documents.
pub fn config_files(render: &str) -> String {
    let mut inside = false;
    let mut file = String::new();
    for line in render.lines() {
        if line == "  config.yaml: |" {
            inside = true;
        } else if line == "---" {
            inside = false;
        } else if let Some(line) = line.strip_prefix("    ").filter(|_| inside) {
            file.push_str(line);
            file.push('\n');
        }
    }
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO: &str = "---\nkind: Role\nmetadata:\n  name: a\n  namespace: y\nrules:\n  - apiGroups: [x]\n    resources: [r]\n    # verbs: [no]\n    verbs: [get]\n---\nkind: Role\nmetadata:\n  name: ab\n---\nkind: Role\nmetadata:\n  name: a\n  namespace: b\n";

    #[test]
    fn a_document_is_found_by_its_whole_kind_and_name() {
        let render = Render(TWO.into());
        let doc = render.doc("Role", "a");
        assert_eq!(doc.count("^kind: Role$"), 2);
        assert_eq!(doc.namespaces(), ["b", "y"]);
        assert_eq!(render.kind("Role").len(), 3);
        assert!(doc.says(&["[x]", "name: a\n"]) && !doc.says(&["[z]"]));
        assert!(doc.lines(&["  name: a", "rules:"]) && !doc.lines(&["name: a"]));
        assert_eq!(doc.rules(), ["[x] [r] [get]"]);
        assert!(doc.has(&["^kind", "name: a$"]) && !doc.has(&["^kind", "name: ab"]));
        assert_eq!(doc.block("metadata:")[0], "  name: a");
        assert!(doc.part("metadata:").has(&["name: a"]) && doc.part("metadata:").lacks(&["kind"]));
    }

    #[test]
    fn the_entries_of_a_list_are_read_one_by_one() {
        let doc = Doc("spec:\n  egress:\n    # why\n    - ports:\n        - port: 1\n      to:\n        - x: y\n    - ports:\n        - port: 2\n  next: z\n".into());
        let rules = doc.items("  egress:");
        assert_eq!(rules.len(), 2);
        assert!(rules[0].has(&["port: 1$", "x: y"]) && rules[0].lacks(&["port: 2"]));
        assert!(rules[1].has(&["port: 2$"]) && rules[1].lacks(&["port: 1", "next"]));
        assert!(doc.items("  ingress:").is_empty());
    }

    #[test]
    fn what_does_not_exist_neither_has_nor_lacks() {
        let none = Render(TWO.into()).doc("Service", "a");
        assert!(!none.has(&[]) && !none.lacks(&["x"]));
        assert!(!Render(String::new()).lacks("x"));
        assert!(Render(TWO.into()).lacks("^kind: Secret$"));
    }

    #[test]
    fn a_word_is_a_file_json_or_a_value() {
        let args = helm_args(
            Path::new("/c"),
            &[
                "tests/a.values.yaml",
                "json:a=[1]",
                "b=x.yaml",
                "string:c=1",
            ],
        );
        assert_eq!(
            args,
            [
                "-f",
                "/c/tests/a.values.yaml",
                "--set-json",
                "a=[1]",
                "--set",
                "b=x.yaml",
                "--set-string",
                "c=1"
            ]
        );
    }

    #[test]
    fn a_config_file_is_read_from_every_document() {
        let render = "kind: ConfigMap\ndata:\n  config.yaml: |\n    a: 1\n---\nx: |\n    no: 1\n---\n  config.yaml: |\n    b:\n      c: 2\n";
        assert_eq!(config_files(render), "a: 1\nb:\n  c: 2\n");
    }
}
