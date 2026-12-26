//! `spec.coder`, its folder and its run pods.

use aap_api::AgentConfig;

use super::standalone::{check_file_key, check_references};
use super::{Issues, secret_ref};
use crate::contract::{self};
use crate::plan;
use crate::syntax::{
    is_dns_label, is_mount_path, is_relative_file_path, parse_http_url, paths_overlap, shown_url,
};

pub(super) fn check_folder(v: &mut Issues, folder: &aap_api::Folder) {
    let me = "AgentConfig";
    match (&folder.files, &folder.config_map_ref) {
        (Some(files), None) => {
            let mut size = 0usize;
            for (path, content) in files {
                size += path.len() + content.len();
                if !is_relative_file_path(path) {
                    v.add(
                        format!("{me} spec.harness.adam.agent.folder.files[{path}]"),
                        "not a relative path inside the folder (no leading `/`, no `.` or `..`, no empty segment)",
                    );
                }
            }
            if size > contract::FOLDER_LIMIT_BYTES {
                v.add(
                    format!("{me} spec.harness.adam.agent.folder.files"),
                    format!("{size} bytes: a ConfigMap holds 1 MiB, which is the folder's size limit in v0 (use configMapRef with a ConfigMap you manage, or a smaller folder)"),
                );
            }
            let has_instructions = files.keys().any(|p| {
                p == "instructions.md"
                    || p == "agent/instructions.md"
                    || (p.starts_with("agents/") && p.ends_with("/instructions.md"))
            });
            if !has_instructions {
                v.add(
                    format!("{me} spec.harness.adam.agent.folder.files"),
                    "no instructions.md: adam-agent finds an agent by its instructions (verified 2026-10-05, docs/authoring.md at 0391809, \"Discovery rules\")",
                );
            }
        }
        (None, Some(r)) => {
            if r.name.trim().is_empty() {
                v.add(
                    format!("{me} spec.harness.adam.agent.folder.configMapRef.name"),
                    "the name is empty",
                );
            }
        }
        _ => v.add(
            format!("{me} spec.harness.adam.agent.folder"),
            "exactly one of files and configMapRef",
        ),
    }
}

pub(super) fn check_coder(v: &mut Issues, cfg: &AgentConfig, coder: &aap_api::Coder) {
    let me = "AgentConfig";
    let base = "spec.harness.adam.coder";

    let placement = plan::placement(cfg);
    if placement == "a2a-only" {
        v.add(
            format!("{me} {base}.workspacePlacement"),
            "a2a-only is refused: every tool of the coder needs a workspace. Use shared, affinity or isolated",
        );
    } else if !matches!(placement.as_str(), "" | "shared" | "affinity" | "isolated") {
        v.add(
            format!("{me} {base}.workspacePlacement"),
            format!("{placement:?}: one of shared, affinity or isolated (or empty for the single-worker default)"),
        );
    }
    let work = plan::work_volume(cfg);
    let persistent = work.map(|w| &w.source.persistent);
    match placement.as_str() {
        "shared" | "affinity" => match persistent {
            Some(p) if !p.per_replica => {}
            Some(_) => v.add(
                format!("{me} spec.environment.volumes[{}]", contract::WORK_VOLUME),
                format!("placement {placement} mounts one ReadWriteMany volume for every worker: the volume `work` needs perReplica: false"),
            ),
            None => v.add(
                format!("{me} spec.environment.volumes"),
                format!("placement {placement} needs a volume named `work`, one ReadWriteMany claim (perReplica: false), whose class supports ReadWriteMany"),
            ),
        },
        "isolated" => match persistent {
            Some(p) if p.per_replica => {}
            Some(_) => v.add(
                format!("{me} spec.environment.volumes[{}]", contract::WORK_VOLUME),
                "placement isolated gives every worker a volume of its own: the volume `work` needs perReplica: true",
            ),
            None => v.add(
                format!("{me} spec.environment.volumes"),
                "placement isolated needs a volume named `work` with perReplica: true",
            ),
        },
        _ => {}
    }

    for (field, ok, what) in [
        (
            "workers",
            coder.workers.is_none_or(|n| n >= 1),
            "at least 1",
        ),
        (
            "maxCheckCycles",
            coder.max_check_cycles.is_none_or(|n| n >= 0),
            "0 or more",
        ),
        (
            "checkTimeoutSecs",
            coder.check_timeout_secs.is_none_or(|n| n >= 1),
            "at least 1",
        ),
        (
            "workspaceSweepSecs",
            coder.workspace_sweep_secs.is_none_or(|n| n >= 1),
            "at least 1",
        ),
    ] {
        if !ok {
            v.add(format!("{me} {base}.{field}"), what);
        }
    }

    if let Some(url) = coder.github_api_url.as_deref()
        && let Err(why) = parse_http_url(url, false)
    {
        v.add(
            format!("{me} {base}.githubApiUrl"),
            format!("{:?}: {why}", shown_url(url)),
        );
    }
    if let Some(a) = &coder.git_author
        && (a.name.trim().is_empty() || a.email.trim().is_empty())
    {
        v.add(
            format!("{me} {base}.gitAuthor"),
            "name and email are both needed",
        );
    }
    for (field, list) in [
        ("allowedRepoHosts", &coder.allowed_repo_hosts),
        ("createRepoOwners", &coder.create_repo_owners),
    ] {
        for (i, item) in list.iter().enumerate() {
            if item.trim().is_empty() || item.contains(|c: char| c == ',' || c.is_whitespace()) {
                v.add(
                    format!("{me} {base}.{field}[{i}]"),
                    format!("{item:?}: a name with no comma or space (the variable is a list joined with commas)"),
                );
            }
        }
    }

    if let Some(asked) = &coder.run_pods {
        check_run_pods(v, cfg, asked);
    }

    // The references file (adam-rs `ADAM_REFERENCES_FILE`): one key of a ConfigMap or a Secret, mounted as a file named by the key, so the
    // key is a file name and the object a name. The content is adam's to refuse at start (exit 78), and is never read here.
    if let Some(references) = &coder.references {
        check_references(v, &format!("{me} {base}.references"), references);
    }

    if let Some(ca) = &coder.ca_bundle {
        check_file_key(v, &format!("{me} {base}.caBundle"), &ca.name, &ca.key);
    }

    let github = &coder.github;
    match (&github.app, &github.token, &github.identity, &github.none) {
        // Left by materialize only when no App was found: it says so, and there is nothing more to check here.
        (None, None, Some(_), None) => {}
        // No account: a list of owners to create repositories for, or a server that reads GitHub, has nobody to act as.
        (None, None, None, Some(_)) => {
            if !coder.create_repo_owners.is_empty() {
                v.add(
                    format!("{me} {base}.createRepoOwners"),
                    "refused with github.none: a coder with no GitHub account creates no repository",
                );
            }
            if cfg
                .spec
                .tools
                .github_mcp
                .as_ref()
                .is_some_and(|g| g.sidecar)
            {
                v.add(
                    format!("{me} spec.tools.githubMcp.sidecar"),
                    "refused with github.none: a coder with no GitHub account has no github tools",
                );
            }
        }
        (Some(app), None, None, None) => {
            if app.id.trim().is_empty() {
                v.add(
                    format!("{me} {base}.github.app.id"),
                    "the App's id is empty",
                );
            }
            match (&app.owners, app.installation_id) {
                (Some(owners), None) => {
                    let names: Vec<&str> = owners.iter().map(|o| o.trim()).collect();
                    if names.is_empty()
                        || names.iter().any(|o| o.is_empty() || o.contains([',', ' ']))
                    {
                        v.add(
                            format!("{me} {base}.github.app.owners"),
                            "names with no comma or space, and at least one",
                        );
                    }
                    if names.contains(&"*") && names.len() > 1 {
                        v.add(
                            format!("{me} {base}.github.app.owners"),
                            "`*` (every account the App is installed on) is refused beside other names",
                        );
                    }
                }
                (None, Some(id)) => {
                    if id < 1 {
                        v.add(
                            format!("{me} {base}.github.app.installationId"),
                            "a positive integer",
                        );
                    }
                }
                _ => v.add(
                    format!("{me} {base}.github.app"),
                    "exactly one of installationId and owners",
                ),
            }
            secret_ref(
                v,
                &format!("{me} {base}.github.app.privateKeySecretRef"),
                &app.private_key_secret_ref,
            );
        }
        (None, Some(token), None, None) => secret_ref(
            v,
            &format!("{me} {base}.github.token.secretRef"),
            &token.secret_ref,
        ),
        _ => v.add(
            format!("{me} {base}.github"),
            "exactly one of app, token, identity and none",
        ),
    }
}

/// The rules of `coder.runPods` that need the config alone (the deployment's side is `check_run_pods_offered`).
fn check_run_pods(v: &mut Issues, cfg: &AgentConfig, asked: &aap_api::RunPods) {
    let me = "AgentConfig";
    let at = "spec.harness.adam.coder.runPods";
    if !is_dns_label(&asked.size_class) {
        v.add(
            format!("{me} {at}.sizeClass"),
            format!(
                "{:?} is not the name of a class (lower case letters, digits and -, at most 63 characters)",
                asked.size_class
            ),
        );
    }
    // The run pod mounts the coder's work volume, whole, at the same path (the coder replaces that mount by the
    // run's own directory), and the guard allows its claim and no other.
    if plan::work_volume(cfg).is_none() {
        v.add(
            format!("{me} spec.environment.volumes"),
            format!(
                "run pods mount the coder's work volume, and there is none: add a volume named `{}` (the chart's `workspace`)",
                contract::WORK_VOLUME
            ),
        );
    }
    for name in cfg.spec.extra_env.keys() {
        if contract::run_pods::SET.contains(&name.as_str()) {
            v.add(
                format!("{me} spec.extraEnv.{name}"),
                "the operator sets this variable itself when run pods are on (runPods)",
            );
        }
    }
    if cfg
        .spec
        .extra_env
        .get("DEVCONTAINER_RUNTIME")
        .is_some_and(|r| r.trim().eq_ignore_ascii_case("podman"))
    {
        v.add(
            format!("{me} spec.extraEnv.DEVCONTAINER_RUNTIME"),
            "podman: the commands of a run run in a pod of their own or in the repository's devcontainer, not both, and the coder refuses to start (exit 78) with RUN_ENVIRONMENT=kubernetes and DEVCONTAINER_RUNTIME=podman",
        );
    }
    // The volumes and directories the operator makes the coder pod of a coder with run pods from: the template, the
    // account's credentials and the git sandbox's socket and `/tmp` (a user volume of those names would be a second volume of the
    // same name in the pod; one mounted over them would hide them). Of the person's volumes the sandbox mounts only the
    // work volume, beside its own `/tmp`, so only that one may not overlap `/tmp`.
    use contract::run_pods as rp;
    for vol in &cfg.spec.environment.volumes {
        if [
            rp::TEMPLATE_VOLUME,
            rp::ACCOUNT_VOLUME,
            rp::git_sandbox::SOCKET_VOLUME,
            rp::git_sandbox::TMP_VOLUME,
        ]
        .contains(&vol.name.as_str())
        {
            v.add(
                format!("{me} spec.environment.volumes[{}]", vol.name),
                "the operator uses this volume name itself when run pods are on",
            );
        }
        if is_mount_path(&vol.mount_path) {
            let sandbox_tmp =
                (vol.name == contract::WORK_VOLUME).then_some(rp::git_sandbox::TMP_DIR);
            for dir in [
                rp::TEMPLATE_DIR,
                rp::ACCOUNT_DIR,
                rp::git_sandbox::SOCKET_DIR,
            ]
            .into_iter()
            .chain(sandbox_tmp)
            {
                if paths_overlap(&vol.mount_path, dir) {
                    v.add(
                        format!("{me} spec.environment.volumes[{}].mountPath", vol.name),
                        format!(
                            "overlaps {dir}, which the operator mounts itself when run pods are on"
                        ),
                    );
                }
            }
        }
    }
}
