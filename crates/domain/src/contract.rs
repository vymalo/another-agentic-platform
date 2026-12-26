//! The env contract of `adam-coder` and `adam-agent`: every variable name, path and default the
//! operator knows about adam, and the only place that does (§59a, "What each field becomes").
//!
//! Read at adam-rs revision `0391809` (*verified 2026-10-05*, `bin/adam-coder/README.md`,
//! `bin/adam-agent/README.md`, `docker/coder/Dockerfile`, `deploy/coder/templates`). The parity
//! goldens (`tests/golden/`) hold it equal to what the chart renders.

/// The members of a chat request the runtime owns: `MODEL_EXTRA_BODY` may not set them (the process
/// refuses it with exit 78, as the coder chart does at render time). Held equal to adam-rs's
/// `MODEL_EXTRA_BODY_OWNED` (K1).
pub const MODEL_EXTRA_BODY_OWNED: [&str; 5] =
    ["model", "messages", "tools", "tool_choice", "stream"];

/// Variable names.
pub mod env {
    /// Where the process listens.
    pub const LISTEN_ADDR: &str = "LISTEN_ADDR";
    /// The profile `adam-agent` runs (adam-rs ADR 0109): `coder` here. Unset, the default profile, `chat`, serves a folder.
    /// The adam-rs chart writes it first (*verified 2026-12-12*, `deploy/coder/templates/_config.tpl` at v0.29.0).
    pub const ADAM_PROFILE: &str = "ADAM_PROFILE";
    /// `all` (unset), `control-plane` or `worker`.
    pub const ROLE: &str = "ROLE";
    /// Where clients reach the JSON-RPC endpoint (the card).
    pub const PUBLIC_URL: &str = "PUBLIC_URL";
    /// Comma-separated bearer tokens of the A2A server (a Secret).
    pub const A2A_BEARER_TOKENS: &str = "A2A_BEARER_TOKENS";
    /// The Postgres run store (a Secret).
    pub const DATABASE_URL: &str = "DATABASE_URL";
    /// The OpenAI-compatible gateway, with its `/v1`.
    pub const MODEL_BASE_URL: &str = "MODEL_BASE_URL";
    /// Its key (a Secret).
    pub const MODEL_API_KEY: &str = "MODEL_API_KEY";
    /// The model alias.
    pub const MODEL: &str = "MODEL";
    /// A JSON object merged into every chat request (not a secret).
    pub const MODEL_EXTRA_BODY: &str = "MODEL_EXTRA_BODY";
    /// `reasoning_content` or `reasoning`: send earlier reasoning back under that name.
    pub const MODEL_ECHO_REASONING: &str = "MODEL_ECHO_REASONING";
    /// The model's context window, in tokens: what each usage report says as its window.
    pub const DEFAULT_MODEL_CONTEXT_WINDOW: &str = "DEFAULT_MODEL_CONTEXT_WINDOW";
    /// Runs advanced at once, per process.
    pub const WORKERS: &str = "WORKERS";
    /// Failed checks before the coder stops.
    pub const MAX_CHECK_CYCLES: &str = "MAX_CHECK_CYCLES";
    /// Time limit of one check.
    pub const CHECK_TIMEOUT_SECS: &str = "CHECK_TIMEOUT_SECS";
    /// How often finished workspaces are swept.
    pub const WORKSPACE_SWEEP_SECS: &str = "WORKSPACE_SWEEP_SECS";
    /// Mirrors and worktrees.
    pub const WORKSPACE_ROOT: &str = "WORKSPACE_ROOT";
    /// `shared`, `affinity` or `isolated`.
    pub const WORKSPACE_PLACEMENT: &str = "WORKSPACE_PLACEMENT";
    /// The lease identity of a worker; the pod name when placement pins runs.
    pub const WORKER_ID: &str = "WORKER_ID";
    /// Let a folder's `mcp.json` start local processes.
    pub const MCP_ALLOW_STDIO: &str = "MCP_ALLOW_STDIO";
    /// Let it reach plain-http MCP servers on other machines.
    pub const MCP_ALLOW_INSECURE: &str = "MCP_ALLOW_INSECURE";
    /// The file of extra MCP servers.
    pub const ADAM_EXTRA_MCP_FILE: &str = "ADAM_EXTRA_MCP_FILE";
    /// The file of references the coder reads and never writes (adam-rs `crates/adam-coder`, *verified 2026-12-05*: `ADAM_REFERENCES_FILE`
    /// is read by `bin/adam-coder` at `b5d1c7e`, the revision of the parity goldens, and on `main`; the coder chart renders it only from
    /// `main` on, as `config.references`, so no golden holds it).
    pub const ADAM_REFERENCES_FILE: &str = "ADAM_REFERENCES_FILE";
    /// The agent folder (`adam-agent`).
    pub const ADAM_AGENT_DIR: &str = "ADAM_AGENT_DIR";
    /// Where the GitHub MCP sidecar is.
    pub const GITHUB_MCP_URL: &str = "GITHUB_MCP_URL";
    /// Hosts repositories may live on, comma-joined.
    pub const ALLOWED_REPO_HOSTS: &str = "ALLOWED_REPO_HOSTS";
    /// The GitHub REST API root.
    pub const GITHUB_API_URL: &str = "GITHUB_API_URL";
    /// Owners `create_repository` may create for, comma-joined.
    pub const CREATE_REPO_OWNERS: &str = "CREATE_REPO_OWNERS";
    /// The highest access tier a person may pick (`plan`, `edits`, `auto`, `bypass`).
    pub const MAX_ACCESS_TIER: &str = "MAX_ACCESS_TIER";
    /// The largest file the agent sends inline (`uploads/v1`), in bytes (`harness.adam.uploadsInlineMaxBytes`).
    pub const UPLOADS_INLINE_MAX_BYTES: &str = "UPLOADS_INLINE_MAX_BYTES";
    /// The per-model profiles file (adam-rs ADR 0063 and 0064): where the operator mounts the one it writes from the
    /// `ModelEndpoint` of the agent's model.
    pub const MODEL_ALIASES_FILE: &str = "MODEL_ALIASES_FILE";
    /// `none`: the coder has no GitHub account. Absent beside an App or a token.
    pub const GITHUB_AUTH: &str = "GITHUB_AUTH";
    /// GitHub App mode: the App's id.
    pub const GITHUB_APP_ID: &str = "GITHUB_APP_ID";
    /// App mode: one pinned installation.
    pub const GITHUB_APP_INSTALLATION_ID: &str = "GITHUB_APP_INSTALLATION_ID";
    /// App mode: the accounts the App may act for, comma-joined.
    pub const GITHUB_APP_OWNERS: &str = "GITHUB_APP_OWNERS";
    /// App mode: the key's file.
    pub const GITHUB_APP_PRIVATE_KEY_PATH: &str = "GITHUB_APP_PRIVATE_KEY_PATH";
    /// Token mode (a Secret).
    pub const GITHUB_TOKEN: &str = "GITHUB_TOKEN";
    /// Open pull requests as drafts.
    pub const PR_DRAFT: &str = "PR_DRAFT";
    /// The commits' author name.
    pub const GIT_AUTHOR_NAME: &str = "GIT_AUTHOR_NAME";
    /// The commits' author email.
    pub const GIT_AUTHOR_EMAIL: &str = "GIT_AUTHOR_EMAIL";
    /// `GITHUB_HOST` of the sidecar (GitHub Enterprise).
    pub const GITHUB_HOST: &str = "GITHUB_HOST";

    /// Where the activity listener binds (adam-rs ADR 0083, ANR-1030a). Only on that address: the A2A server refuses
    /// the activity tokens and the listener refuses the A2A ones.
    pub const ACTIVITY_LISTEN_ADDR: &str = "ACTIVITY_LISTEN_ADDR";
    /// Comma-separated bearer tokens of the activity listener (a Secret), a list of its own.
    pub const ACTIVITY_BEARER_TOKENS: &str = "ACTIVITY_BEARER_TOKENS";

    /// The variable that names adam's configuration file. The operator never sets it (the file is at adam's default path).
    pub const ADAM_CONFIG: &str = "ADAM_CONFIG";
    /// The wire of the model gateway. The operator never sets it either: `model.wire` is a key of the file (AD-083).
    pub const MODEL_WIRE: &str = "MODEL_WIRE";

    /// How adam authenticates to the model. The operator never sets it: `model.auth` is a key of the file (AD-084).
    pub const MODEL_AUTH: &str = "MODEL_AUTH";

    /// The sign-in of `model.auth: device`: the issuer, the public client and the scope. The operator never sets them
    /// either: `model.oauth` is a key of the file (#72). Neither is a secret.
    pub const MODEL_OAUTH_ISSUER: &str = "MODEL_OAUTH_ISSUER";
    /// See [`MODEL_OAUTH_ISSUER`].
    pub const MODEL_OAUTH_CLIENT_ID: &str = "MODEL_OAUTH_CLIENT_ID";
    /// See [`MODEL_OAUTH_ISSUER`].
    pub const MODEL_OAUTH_SCOPE: &str = "MODEL_OAUTH_SCOPE";

    /// The variables the operator does not set because it renders the setting into `adam.yaml` instead (AD-083), and
    /// that `extraEnv` may not name: the environment beats the file in adam, so such a variable would silently
    /// override what the config says. Not part of [`OPERATOR_SET`], which is what the operator sets.
    pub const FILE_OWNED: &[&str] = &[
        ADAM_CONFIG,
        MODEL_WIRE,
        MODEL_AUTH,
        MODEL_OAUTH_ISSUER,
        MODEL_OAUTH_CLIENT_ID,
        MODEL_OAUTH_SCOPE,
    ];

    /// The most tool calls of one model turn that run at once (`harness.adam.maxParallelToolCalls`).
    pub const MAX_PARALLEL_TOOL_CALLS: &str = "MAX_PARALLEL_TOOL_CALLS";
    /// The limits of the sessions of one conversation (`harness.adam.sessions`): every role reads them.
    pub const SESSION_MAX_OPEN: &str = "SESSION_MAX_OPEN";
    /// See [`SESSION_MAX_OPEN`].
    pub const SESSION_MAX_WORKING: &str = "SESSION_MAX_WORKING";
    /// See [`SESSION_MAX_OPEN`].
    pub const SESSION_MAX_ROUNDS: &str = "SESSION_MAX_ROUNDS";
    /// See [`SESSION_MAX_OPEN`].
    pub const SESSION_IDLE_DAYS: &str = "SESSION_IDLE_DAYS";
    /// `off` or `conversation` (`model.promptCacheKey`).
    pub const MODEL_PROMPT_CACHE_KEY: &str = "MODEL_PROMPT_CACHE_KEY";
    /// `text` or `text,image` (`model.inputModalities`).
    pub const MODEL_INPUT_MODALITIES: &str = "MODEL_INPUT_MODALITIES";
    /// `on` or `off`: the coder's language-server tools (`coder.languageServers`).
    pub const LANGUAGE_SERVERS: &str = "LANGUAGE_SERVERS";
    /// Push notifications (`interfaces.a2a.push`, adam-rs ADR 0030): the webhooks a client may name, comma-joined. On
    /// when set.
    pub const A2A_PUSH_ALLOWED_URLS: &str = "A2A_PUSH_ALLOWED_URLS";
    /// Seconds a notification may keep failing before the webhook is abandoned.
    pub const A2A_PUSH_GIVE_UP_AFTER_SECS: &str = "A2A_PUSH_GIVE_UP_AFTER_SECS";
    /// Seconds one request to a webhook may take.
    pub const A2A_PUSH_REQUEST_TIMEOUT_SECS: &str = "A2A_PUSH_REQUEST_TIMEOUT_SECS";
    /// Webhooks on private and loopback addresses, and `http`: development only. **The operator never sets it, and
    /// `extraEnv` may not**: a cluster must not turn the server into a way to reach its own network.
    pub const A2A_PUSH_ALLOW_PRIVATE: &str = "A2A_PUSH_ALLOW_PRIVATE";
    /// The card signing key's file (`interfaces.a2a.cardSigning`), mounted read-only from a Secret.
    pub const A2A_CARD_SIGNING_KEY_FILE: &str = "A2A_CARD_SIGNING_KEY_FILE";
    /// The signature's `kid`.
    pub const A2A_CARD_SIGNING_KEY_ID: &str = "A2A_CARD_SIGNING_KEY_ID";
    /// The signature's `jku`.
    pub const A2A_CARD_SIGNING_JKU: &str = "A2A_CARD_SIGNING_JKU";

    /// Variables that `extraEnv` may not name although the operator never sets them: each is a switch that makes the
    /// agent less safe than the fields of its config say.
    pub const NEVER: &[&str] = &[A2A_PUSH_ALLOW_PRIVATE];

    /// The tools that wait for the person's yes (`requireApproval` of the MCP servers), comma-joined. Folder agents alone.
    pub const APPROVAL_TOOLS: &str = "APPROVAL_TOOLS";

    /// Every variable the operator can set on an agent container. `extraEnv` may name none of them,
    /// whether or not the operator sets it for this agent.
    pub const OPERATOR_SET: &[&str] = &[
        ADAM_PROFILE,
        LISTEN_ADDR,
        ROLE,
        PUBLIC_URL,
        A2A_BEARER_TOKENS,
        DATABASE_URL,
        MODEL_BASE_URL,
        MODEL_API_KEY,
        MODEL,
        MODEL_EXTRA_BODY,
        MODEL_ECHO_REASONING,
        DEFAULT_MODEL_CONTEXT_WINDOW,
        WORKERS,
        MAX_CHECK_CYCLES,
        CHECK_TIMEOUT_SECS,
        WORKSPACE_SWEEP_SECS,
        WORKSPACE_ROOT,
        WORKSPACE_PLACEMENT,
        WORKER_ID,
        MCP_ALLOW_STDIO,
        MCP_ALLOW_INSECURE,
        ADAM_EXTRA_MCP_FILE,
        ADAM_REFERENCES_FILE,
        ADAM_AGENT_DIR,
        GITHUB_MCP_URL,
        ALLOWED_REPO_HOSTS,
        GITHUB_API_URL,
        CREATE_REPO_OWNERS,
        MAX_ACCESS_TIER,
        UPLOADS_INLINE_MAX_BYTES,
        MODEL_ALIASES_FILE,
        GITHUB_AUTH,
        GITHUB_APP_ID,
        GITHUB_APP_INSTALLATION_ID,
        GITHUB_APP_OWNERS,
        GITHUB_APP_PRIVATE_KEY_PATH,
        GITHUB_TOKEN,
        PR_DRAFT,
        GIT_AUTHOR_NAME,
        GIT_AUTHOR_EMAIL,
        ACTIVITY_LISTEN_ADDR,
        ACTIVITY_BEARER_TOKENS,
        MAX_PARALLEL_TOOL_CALLS,
        SESSION_MAX_OPEN,
        SESSION_MAX_WORKING,
        SESSION_MAX_ROUNDS,
        SESSION_IDLE_DAYS,
        MODEL_PROMPT_CACHE_KEY,
        MODEL_INPUT_MODALITIES,
        LANGUAGE_SERVERS,
        A2A_PUSH_ALLOWED_URLS,
        A2A_PUSH_GIVE_UP_AFTER_SECS,
        A2A_PUSH_REQUEST_TIMEOUT_SECS,
        A2A_CARD_SIGNING_KEY_FILE,
        A2A_CARD_SIGNING_KEY_ID,
        A2A_CARD_SIGNING_JKU,
        APPROVAL_TOOLS,
    ];
}

/// The port the A2A server and a worker's `/healthz` listen on.
pub const PORT: u16 = 8080;

/// `LISTEN_ADDR`.
pub const LISTEN_ADDR: &str = "0.0.0.0:8080";

/// The health route (`adam-service`), for the startup, liveness and readiness probes.
pub const HEALTHZ: &str = "/healthz";

/// The agent container's name in the pod.
pub const AGENT_CONTAINER: &str = "agent";

/// The value of `ADAM_PROFILE` that runs the coder (adam-rs ADR 0109; *verified 2026-12-12*: `docker/coder/Dockerfile` at v0.29.0 says
/// "`ADAM_PROFILE=coder` runs the coder" and "There is no `adam-coder` binary").
pub const PROFILE_CODER: &str = "coder";

/// The command of a folder agent. The image's entrypoint is `tini -- adam-agent` since adam-rs v0.18 (*verified 2026-12-12*,
/// `docker/coder/Dockerfile` at v0.29.0), so the command repeats it; it was `tini -- adam-coder` before adam-rs v0.18, which
/// is why a folder agent overrides it. The coder profile sets no command: it runs the image's entrypoint, as the chart does.
pub const ADAM_AGENT_COMMAND: [&str; 3] = ["tini", "--", "adam-agent"];

/// Where a folder is mounted, and `ADAM_AGENT_DIR`: the directory that is `agent/` itself.
pub const AGENT_DIR: &str = "/etc/adam/agent";

/// The volume of the folder.
pub const AGENT_FOLDER_VOLUME: &str = "agent-folder";

/// Where the extra MCP file is mounted.
pub const EXTRA_MCP_DIR: &str = "/etc/adam/extra-mcp";

/// `ADAM_EXTRA_MCP_FILE`.
pub const EXTRA_MCP_FILE: &str = "/etc/adam/extra-mcp/mcp.json";

/// The file name inside the mount.
pub const EXTRA_MCP_FILE_NAME: &str = "mcp.json";

/// The volume of the extra MCP file.
pub const EXTRA_MCP_VOLUME: &str = "extra-mcp";

/// Where adam reads its configuration file when nothing names another (adam-rs ADR 0099, *verified 2026-11-29*:
/// `crates/adam-config/README.md` at tag `v0.9.0`: `--config`, else `ADAM_CONFIG`, else this path; never the working
/// directory or the agent folder). The operator mounts its file here as one file (`subPath`), so the mounts below
/// `/etc/adam` stay as they are and no variable names the file.
pub const ADAM_CONFIG_FILE: &str = "/etc/adam/adam.yaml";

/// The file's name in its ConfigMap.
pub const ADAM_CONFIG_FILE_NAME: &str = "adam.yaml";

/// The volume of the file.
pub const ADAM_CONFIG_VOLUME: &str = "adam-config";

/// Where the coder's references file is mounted: one key of a ConfigMap or a Secret as one file, named by the key.
/// `ADAM_REFERENCES_FILE` is this directory and the key.
pub const REFERENCES_DIR: &str = "/etc/adam/references";

/// The volume of the references file.
pub const REFERENCES_VOLUME: &str = "references";

/// Where the coder's private CA certificates are mounted: one key of a ConfigMap as one file, named by the key.
pub const CA_BUNDLE_DIR: &str = "/etc/adam/ca";

/// The volume of the private CA certificates.
pub const CA_BUNDLE_VOLUME: &str = "ca-bundle";

/// Where the model profiles are mounted, as one file, in the pods that run workers (the chart's
/// `coder.modelProfilesFile`); `MODEL_ALIASES_FILE` is this path.
pub const MODEL_PROFILES_FILE: &str = "/etc/adam/model-profiles.json";

/// The file's name in its ConfigMap.
pub const MODEL_PROFILES_FILE_NAME: &str = "model-profiles.json";

/// The volume of the file.
pub const MODEL_PROFILES_VOLUME: &str = "model-profiles";

/// Where the GitHub App key is mounted, as one file.
pub const GITHUB_APP_DIR: &str = "/var/run/secrets/github-app";

/// The key's file name, and `GITHUB_APP_PRIVATE_KEY_PATH` is `GITHUB_APP_DIR/GITHUB_APP_KEY_FILE`.
pub const GITHUB_APP_KEY_FILE: &str = "private-key.pem";

/// The volume of the key.
pub const GITHUB_APP_VOLUME: &str = "github-app";

/// Where the agent card's signing key is mounted, as one file, read-only, in the pods that serve A2A (adam-rs
/// `a2a.cardSigning`, ADR 0030: the chart's `coder.a2aCardSigningDir`).
pub const CARD_SIGNING_DIR: &str = "/var/run/secrets/card-signing";

/// The key's file name, and `A2A_CARD_SIGNING_KEY_FILE` is `CARD_SIGNING_DIR/CARD_SIGNING_KEY_FILE`.
pub const CARD_SIGNING_KEY_FILE: &str = "private-key.pem";

/// The volume of the card signing key (the chart's name for it).
pub const CARD_SIGNING_VOLUME: &str = "card-signing";

/// The volume the coder's workspace is. `WORKSPACE_ROOT` is where it is mounted.
pub const WORK_VOLUME: &str = "work";

/// The volume of the shared package cache (`environment.cache`), and where it is mounted: the image keeps the
/// caches of npm, pnpm and cargo under this path (adam-rs ADR 0040).
pub const CACHE_VOLUME: &str = "cache";

/// Where the package cache is mounted.
pub const CACHE_DIR: &str = "/cache";

/// Volume names the operator uses itself.
pub const RESERVED_VOLUMES: &[&str] = &[
    AGENT_FOLDER_VOLUME,
    EXTRA_MCP_VOLUME,
    GITHUB_APP_VOLUME,
    CARD_SIGNING_VOLUME,
    ADAM_CONFIG_VOLUME,
    REFERENCES_VOLUME,
    CA_BUNDLE_VOLUME,
    MODEL_PROFILES_VOLUME,
];

/// Mount paths the operator uses itself.
pub const RESERVED_MOUNTS: &[&str] = &[
    AGENT_DIR,
    EXTRA_MCP_DIR,
    REFERENCES_DIR,
    CA_BUNDLE_DIR,
    GITHUB_APP_DIR,
    CARD_SIGNING_DIR,
    ADAM_CONFIG_FILE,
    MODEL_PROFILES_FILE,
];

/// The permission bits of mounted ConfigMap files: readable by the runtime user whatever `fsGroup`.
pub const FILES_MODE: u32 = 0o444;

/// The permission bits of the key: group-readable by the runtime user (`fsGroup`), for the coder alone.
pub const KEY_MODE: u32 = 0o440;

/// The user, group and `fsGroup` of the adam image (the `agent` user of the workspace image).
pub const DEFAULT_ID: i64 = 10001;

/// The folder's size limit in v0: a ConfigMap holds 1 MiB.
pub const FOLDER_LIMIT_BYTES: usize = 1024 * 1024;

/// Probe periods of the chart (`deploy/coder/templates/statefulset.yaml`).
pub mod probes {
    /// Startup: seconds between probes.
    pub const STARTUP_PERIOD: u32 = 3;
    /// Startup: failures allowed.
    pub const STARTUP_FAILURES: u32 = 40;
    /// Liveness: seconds between probes.
    pub const LIVENESS_PERIOD: u32 = 15;
    /// Liveness: seconds a probe may take.
    pub const LIVENESS_TIMEOUT: u32 = 3;
    /// Liveness: failures allowed.
    pub const LIVENESS_FAILURES: u32 = 4;
    /// Readiness: seconds between probes.
    pub const READINESS_PERIOD: u32 = 5;
    /// Readiness: seconds a probe may take.
    pub const READINESS_TIMEOUT: u32 = 3;
}

/// The GitHub MCP server sidecar (`ADR 0017, D4` of adam-rs; the chart's `githubMcp`).
pub mod sidecar {
    /// The container's name.
    pub const NAME: &str = "github-mcp";
    /// Startup probe period of the sidecar.
    pub const STARTUP_PERIOD: u32 = 2;
    /// Startup probe failures allowed.
    pub const STARTUP_FAILURES: u32 = 30;
    /// Default port.
    pub const DEFAULT_PORT: u16 = 8082;
    /// Its own small defaults (the chart's `githubMcp.resources`).
    pub const REQUEST_CPU: &str = "50m";
    /// Memory request.
    pub const REQUEST_MEMORY: &str = "64Mi";
    /// Memory limit.
    pub const LIMIT_MEMORY: &str = "256Mi";

    /// The command: `tini -- github-mcp-server http …`, read-only, four toolsets, on loopback, with
    /// no credential: the coder sends the credentials of each call.
    pub fn command_and_args(port: u16) -> (Vec<String>, Vec<String>) {
        let command = ["tini", "--", "github-mcp-server"]
            .map(str::to_owned)
            .to_vec();
        let args = [
            "http",
            "--read-only",
            "--toolsets",
            "context,repos,issues,pull_requests",
            "--listen-host",
            "127.0.0.1",
            "--port",
        ]
        .map(str::to_owned)
        .into_iter()
        .chain([port.to_string()])
        .collect();
        (command, args)
    }

    /// An `exec` probe, not a TCP one: the kubelet's TCP probe connects to the pod IP and the server
    /// listens on loopback only (adam-rs #86).
    pub fn startup_probe_command(port: u16) -> Vec<String> {
        vec![
            "bash".to_owned(),
            "-c".to_owned(),
            format!("exec 3<>/dev/tcp/127.0.0.1/{port}"),
        ]
    }
}

/// The front of `split` (`deploy/coder/templates/front-deployment.yaml`).
pub mod front {
    /// Seconds a front pod has to stop.
    pub const TERMINATION_GRACE_SECS: u32 = 30;
    /// Requested CPU.
    pub const REQUEST_CPU: &str = "100m";
    /// Requested memory.
    pub const REQUEST_MEMORY: &str = "256Mi";
    /// Memory limit.
    pub const LIMIT_MEMORY: &str = "512Mi";
    /// Pods that must stay up when the front has more than one replica.
    pub const MIN_AVAILABLE: u32 = 1;
}

/// Run pods: the variables the coder reads to put the commands of a run in pods of their own, the template it
/// reads, and the labels it puts on the pods (slice D15; adam-rs ADR 0019 and 0041, read at `3f714d0`, *verified
/// 2026-10-26*: `bin/adam-coder/README.md` "Where the processes of a run run", `docs/reference/environment.md`,
/// `crates/adam-env-kubernetes/src/names.rs`, `deploy/coder/templates/_runpods.tpl` and `statefulset.yaml`; the egress
/// proxy, slice D15c, adam-rs ADR 0042, at `7598255`, *verified 2026-10-27*: `deploy/coder/templates/_runpods.tpl` and
/// `run-pods-egress-*.yaml`, `bin/adam-egress/README.md`; the git sandbox, slice D15d, adam-rs ADR 0041 open decision 6, at
/// `581aeed`, *verified 2026-10-27*: `deploy/coder/templates/statefulset.yaml` and `_runpods.tpl`,
/// `crates/adam-git-sandbox/README.md`; adam-rs ADR 0038 at `b5d1c7e`, *verified 2026-11-27*: a run pod reads no Secret at all
/// (no `secretKeyRef`, no `MODEL_API_KEY`) and names no pull secret, the wait for a slot is 1020 s and the init container copies
/// `adam-exec` alone). The parity goldens (`tests/golden/coder-run-pods*.json`) hold it equal to what the chart renders.
pub mod run_pods {
    /// `local` or `kubernetes`.
    pub const RUN_ENVIRONMENT: &str = "RUN_ENVIRONMENT";
    /// The Pod every run pod is made from (YAML or JSON).
    pub const RUN_POD_TEMPLATE_FILE: &str = "RUN_POD_TEMPLATE_FILE";
    /// The namespace of the run pods.
    pub const RUN_POD_NAMESPACE: &str = "RUN_POD_NAMESPACE";
    /// The release's `app.kubernetes.io/instance`, which finds this deployment's pods.
    pub const RUN_POD_INSTANCE: &str = "RUN_POD_INSTANCE";
    /// The template container the commands run in.
    pub const RUN_POD_CONTAINER: &str = "RUN_POD_CONTAINER";
    /// How long a pod may take to be ready.
    pub const RUN_POD_READY_TIMEOUT_SECS: &str = "RUN_POD_READY_TIMEOUT_SECS";
    /// Idle time before a pod is deleted.
    pub const RUN_POD_IDLE_SECS: &str = "RUN_POD_IDLE_SECS";
    /// How long a run retries for a pod the cluster cannot give now.
    pub const RUN_POD_WAIT_SECS: &str = "RUN_POD_WAIT_SECS";
    /// The image prefixes a repository's `devcontainer.json` may name for its own run pod (adam-rs ADR 0052, `use_repository_environment`),
    /// comma-joined, each ending in `/` or `:`. Set only when the deployment names some (`runPods.repositoryImages.allowedPrefixes`),
    /// *verified 2026-12-05*: `bin/adam-coder/src/config.rs` at `b5d1c7e` and `crates/adam-coder/src/config.rs` on `main` read it, and the
    /// coder chart at `b5d1c7e` renders it after `RUN_POD_WAIT_SECS` from the same value that its admission policy reads.
    pub const RUN_POD_REPOSITORY_IMAGES: &str = "RUN_POD_REPOSITORY_IMAGES";

    /// The CPU guard of run pods (draft, mining detection; adam-rs PR 990, *verified 2026-12-15*: `deploy/coder/templates/_config.tpl`).
    /// Set only when the deployment turns the guard on (`runPods.cpuGuard.enabled`), and then all nine.
    pub const RUN_POD_CPU_GUARD: &str = "RUN_POD_CPU_GUARD";
    /// `flag` or `stop`.
    pub const RUN_POD_CPU_GUARD_ACTION: &str = "RUN_POD_CPU_GUARD_ACTION";
    /// Where the CPU is read: `metrics-api`.
    pub const RUN_POD_CPU_GUARD_SOURCE: &str = "RUN_POD_CPU_GUARD_SOURCE";
    /// Seconds between looks at a pod.
    pub const RUN_POD_CPU_GUARD_SAMPLE_SECS: &str = "RUN_POD_CPU_GUARD_SAMPLE_SECS";
    /// The fraction of the CPU limit that counts as high.
    pub const RUN_POD_CPU_GUARD_HIGH_FRACTION: &str = "RUN_POD_CPU_GUARD_HIGH_FRACTION";
    /// Seconds with no tool activity that make a pod quiet.
    pub const RUN_POD_CPU_GUARD_QUIET_SECS: &str = "RUN_POD_CPU_GUARD_QUIET_SECS";
    /// Seconds a pod must be high and quiet to be flagged.
    pub const RUN_POD_CPU_GUARD_SUSTAINED_SECS: &str = "RUN_POD_CPU_GUARD_SUSTAINED_SECS";
    /// Seconds after a pod is ready whose samples are ignored.
    pub const RUN_POD_CPU_GUARD_WARMUP_SECS: &str = "RUN_POD_CPU_GUARD_WARMUP_SECS";
    /// Rule R2: seconds of high CPU that are only logged; 0 is off.
    pub const RUN_POD_CPU_GUARD_WARN_SECS: &str = "RUN_POD_CPU_GUARD_WARN_SECS";

    /// Every variable the operator sets for run pods (`WORKER_ID` is set already for pinned runs). With run pods
    /// on, `extraEnv` may name none of them. Not part of [`super::env::OPERATOR_SET`]: that would make an
    /// `extraEnv` that names one invalid for every agent, run pods or not.
    pub const SET: &[&str] = &[
        RUN_ENVIRONMENT,
        RUN_POD_TEMPLATE_FILE,
        RUN_POD_NAMESPACE,
        RUN_POD_INSTANCE,
        RUN_POD_CONTAINER,
        RUN_POD_READY_TIMEOUT_SECS,
        RUN_POD_IDLE_SECS,
        RUN_POD_WAIT_SECS,
        RUN_POD_REPOSITORY_IMAGES,
        RUN_POD_CPU_GUARD,
        RUN_POD_CPU_GUARD_ACTION,
        RUN_POD_CPU_GUARD_SOURCE,
        RUN_POD_CPU_GUARD_SAMPLE_SECS,
        RUN_POD_CPU_GUARD_HIGH_FRACTION,
        RUN_POD_CPU_GUARD_QUIET_SECS,
        RUN_POD_CPU_GUARD_SUSTAINED_SECS,
        RUN_POD_CPU_GUARD_WARMUP_SECS,
        RUN_POD_CPU_GUARD_WARN_SECS,
        git_sandbox::SOCKET_ENV,
    ];

    /// The volume of the account's credentials (the token, the cluster's CA and the namespace) in the coder pod. With run
    /// pods the pod does not automount them: this volume is mounted in the coder container alone (adam-rs `581aeed`,
    /// the chart's `kube-api-access`).
    pub const ACCOUNT_VOLUME: &str = "kube-api-access";
    /// Where an in-cluster client reads them.
    pub const ACCOUNT_DIR: &str = "/var/run/secrets/kubernetes.io/serviceaccount";

    /// The git sandbox (slice D15d; adam-rs ADR 0041 open decision 6, `crates/adam-git-sandbox` and the chart's
    /// `statefulset.yaml` at `581aeed`, *verified 2026-10-27*): a native sidecar of the coder pod, from the coder's own
    /// image, in which the coder's local git runs, because git runs what a repository's configuration names (a filter, an
    /// fsmonitor) and some repositories are the run's own. What makes it a sandbox is what it does not have: no Secret
    /// volume, no variable from a Secret, no service-account token, a pid namespace of its own, a read-only root file system.
    pub mod git_sandbox {
        /// The sidecar's name.
        pub const CONTAINER: &str = "git-sandbox";
        /// What it runs: `tini` reaps, `adam-git-sandbox` serves a Unix socket.
        pub const COMMAND: [&str; 3] = ["tini", "--", "adam-git-sandbox"];
        /// The emptyDir that holds the socket: shared by the coder container and the sidecar, and nothing else is.
        pub const SOCKET_VOLUME: &str = "git-sandbox";
        /// Where both mount it.
        pub const SOCKET_DIR: &str = "/run/git-sandbox";
        /// The socket the server makes in it (`GIT_SANDBOX_LISTEN`), and the coder's `GIT_SANDBOX_SOCKET`.
        pub const SOCKET: &str = "/run/git-sandbox/git.sock";
        /// The sidecar's own `/tmp`: in memory and sized.
        pub const TMP_VOLUME: &str = "git-sandbox-tmp";
        /// Where the sidecar mounts it.
        pub const TMP_DIR: &str = "/tmp";
        /// The socket to listen on (the sidecar).
        pub const LISTEN: &str = "GIT_SANDBOX_LISTEN";
        /// The directory commands may run below: the work volume (the sidecar).
        pub const ROOT: &str = "GIT_SANDBOX_ROOT";
        /// Commands run at once (the sidecar).
        pub const MAX_COMMANDS: &str = "GIT_SANDBOX_MAX_COMMANDS";
        /// The socket the coder sends its local git commands to (the coder container). Unset: no sandbox.
        pub const SOCKET_ENV: &str = "GIT_SANDBOX_SOCKET";
        /// Startup probe: seconds between probes, seconds a probe may take, failures allowed.
        pub const STARTUP_PERIOD: u32 = 2;
        /// Seconds a startup probe may take.
        pub const STARTUP_TIMEOUT: u32 = 5;
        /// Failures the startup probe allows.
        pub const STARTUP_FAILURES: u32 = 30;
        /// Liveness: seconds between probes.
        pub const LIVENESS_PERIOD: u32 = 30;
        /// Liveness: seconds a probe may take.
        pub const LIVENESS_TIMEOUT: u32 = 10;
        /// Liveness: failures allowed.
        pub const LIVENESS_FAILURES: u32 = 6;

        /// The probe: the server has no health endpoint, so it is a real command through the relay (`adam-git` in the
        /// root, a directory the server accepts) and it is the server that answers. `root` is the work volume's path,
        /// quoted for the shell if it needs it.
        pub fn probe_command(root: &str) -> Vec<String> {
            vec![
                "sh".to_owned(),
                "-c".to_owned(),
                format!(
                    "cd {} && exec env {SOCKET_ENV}={SOCKET} adam-git --version",
                    shell_word(root)
                ),
            ]
        }

        /// A word for `sh -c`: as it is when it holds nothing the shell reads, else in single quotes.
        fn shell_word(word: &str) -> String {
            if !word.is_empty()
                && word
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/._-+=:@%,".contains(&b))
            {
                word.to_owned()
            } else {
                format!("'{}'", word.replace('\'', "'\\''"))
            }
        }

        #[cfg(test)]
        mod tests {
            use super::*;

            #[test]
            fn a_plain_path_is_left_alone_and_any_other_is_one_word() {
                assert_eq!(
                    probe_command("/work")[2],
                    "cd /work && exec env GIT_SANDBOX_SOCKET=/run/git-sandbox/git.sock adam-git --version"
                );
                assert_eq!(shell_word("/my work"), "'/my work'");
                assert_eq!(shell_word("/it's"), "'/it'\\''s'");
                assert_eq!(shell_word("/a;b"), "'/a;b'");
                assert_eq!(shell_word("/$HOME"), "'/$HOME'");
            }
        }
    }

    /// The value of `RUN_ENVIRONMENT`.
    pub const KUBERNETES: &str = "kubernetes";

    /// The volume of the template in the coder pod.
    pub const TEMPLATE_VOLUME: &str = "run-pod";
    /// Where the template is mounted.
    pub const TEMPLATE_DIR: &str = "/etc/adam/run-pod";
    /// The template's file name in the mount.
    pub const TEMPLATE_FILE_NAME: &str = "pod.yaml";
    /// `RUN_POD_TEMPLATE_FILE`.
    pub const TEMPLATE_FILE: &str = "/etc/adam/run-pod/pod.yaml";

    /// The value of `app.kubernetes.io/managed-by` on a run pod: the coder sets it, and the policy and the
    /// network policy select by it.
    pub const MANAGED_BY: &str = "adam-agent";
    /// The label whose presence marks a pod as a run's.
    pub const RUN_LABEL: &str = "adam.vymalo.com/run";
    /// The annotation of the template that carries the class's size weight (ANR-660, AD-066), in the operator's own domain.
    pub const SIZE_WEIGHT_ANNOTATION: &str = "agents.vymalo.com/size-weight";

    /// The name label of the run pods of a service: not the workloads', so that no selector of the service
    /// ever matches them.
    pub fn name_label(service: &str) -> String {
        format!("{service}-run")
    }

    /// The init container that copies the coder's tools into the directory the run container mounts.
    pub const TOOLS_CONTAINER: &str = "tools";
    /// The volume of those tools, and where the init container mounts it.
    pub const TOOLS_VOLUME: &str = "tools";
    /// Where the init container writes the tools.
    pub const TOOLS_COPY_DIR: &str = "/tools";
    /// Where the run container mounts them, read-only: the layout of a devcontainer's tools directory.
    pub const TOOLS_DIR: &str = "/opt/adam/bin";
    /// What the init container runs.
    pub const TOOLS_COMMAND: [&str; 3] = [
        "sh",
        "-c",
        "cp -L /opt/adam/bin/adam-exec /tools/ && chmod 0755 /tools/adam-exec",
    ];
    /// What the run container runs: `tini` reaps what a killed command leaves; the commands are `exec`ed into the
    /// container.
    pub const RUN_COMMAND: [&str; 4] = ["tini", "--", "sleep", "infinity"];
    /// The seconds a run pod has to stop.
    pub const TERMINATION_GRACE_SECS: u32 = 5;
    /// The init container's own small resources (the chart's, not configurable).
    pub const TOOLS_REQUEST_CPU: &str = "10m";
    /// Memory request.
    pub const TOOLS_REQUEST_MEMORY: &str = "32Mi";
    /// Memory limit.
    pub const TOOLS_LIMIT_MEMORY: &str = "256Mi";
    /// CPU limit (AD-061): the admission policy of run pods refuses a container without a CPU limit, the init container's included.
    /// The coder chart's template has none: this is the one place the operator's template differs from it.
    pub const TOOLS_LIMIT_CPU: &str = "500m";
    /// Ephemeral-storage request (AD-061).
    pub const TOOLS_REQUEST_EPHEMERAL_STORAGE: &str = "64Mi";
    /// Ephemeral-storage limit (AD-061): the copy of the tools goes to an `emptyDir`, which counts against the pod's.
    pub const TOOLS_LIMIT_EPHEMERAL_STORAGE: &str = "1Gi";

    /// The labels of the pods of a workload, which a run pod's affinity selects (`aap-runtime-kubernetes` puts
    /// them on, `tests/run_pods.rs` there holds the two equal).
    pub const AFFINITY_NAME_LABEL: &str = "app.kubernetes.io/name";
    /// The service label of the same.
    pub const AFFINITY_INSTANCE_LABEL: &str = "app.kubernetes.io/instance";

    /// The egress proxy (slice D15c; adam-rs ADR 0042 and `bin/adam-egress`): the one way out of a run pod to the
    /// internet. It runs the agent's own coder image.
    pub mod egress {
        /// The port the proxy serves, and the run pods' policy names (`coder.egressProxyPort`).
        pub const PORT: u16 = 3128;
        /// The path that answers 200 while it serves (its probes).
        pub const HEALTH_PATH: &str = "/healthz";
        /// What the proxy runs: `tini` reaps, `adam-egress` serves.
        pub const COMMAND: [&str; 3] = ["tini", "--", "adam-egress"];
        /// The address it listens on.
        pub const LISTEN: &str = "EGRESS_LISTEN";
        /// The allow-list file it reads at start.
        pub const ALLOW_FILE: &str = "EGRESS_ALLOW_FILE";
        /// The ports a `CONNECT` may name, comma separated.
        pub const PORTS: &str = "EGRESS_PORTS";
        /// The ranges it never connects to, comma separated.
        pub const DENY_CIDRS: &str = "EGRESS_DENY_CIDRS";
        /// Where the allow-list's directory is mounted.
        pub const ALLOW_DIR: &str = "/etc/adam-egress";
        /// The allow-list's file name in it.
        pub const ALLOW_FILE_NAME: &str = "allow.txt";
        /// The user the proxy runs as: the coder image's.
        pub const USER: i64 = 10001;
        /// The first line of the allow-list file.
        pub const ALLOW_HEADER: &str = "# The hosts a run pod may reach through the egress proxy: runPods.egressProxy.allow and extraAllow.";
        /// The names the run container's proxy variables have, which `runPods.extraEnv` may not set: the chart sets them
        /// from `runPods.egressProxy`.
        pub const PROXY_ENV: [&str; 6] = [
            "HTTPS_PROXY",
            "https_proxy",
            "HTTP_PROXY",
            "http_proxy",
            "NO_PROXY",
            "no_proxy",
        ];
        /// What a run pod never sends to the proxy.
        pub const NO_PROXY: [&str; 2] = ["localhost", "127.0.0.1"];

        /// The proxy's Deployment, Service, ServiceAccount, PodDisruptionBudget and NetworkPolicy:
        /// `<service>-egress` (`coder.egressProxyName`), and the name label of its pods.
        pub fn name(service: &str) -> String {
            format!("{service}-egress")
        }

        /// The ConfigMap that holds the allow-list: `<service>-egress-allow`.
        pub fn allow_name(service: &str) -> String {
            format!("{service}-egress-allow")
        }

        /// What `HTTPS_PROXY` and `HTTP_PROXY` of a run pod say: `http://<name>.<namespace>.svc:<port>`.
        pub fn url(service: &str, namespace: &str) -> String {
            format!("http://{}.{namespace}.svc:{PORT}", name(service))
        }
    }
}
