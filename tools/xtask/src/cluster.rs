//! Tests that ask a real cluster, with the `kubectl` and the context of whoever runs them. Point them at a throwaway cluster, or at the
//! one you mean to check.

mod admission;
pub mod e2e;
mod limits_canary;

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use serde_json::Value;

use crate::util;

#[derive(Subcommand)]
pub enum Cmd {
    /// What the admission policy of run pods lets an agent's account make: a dry run of each case against the API server
    RunPodsAdmission {
        /// The namespace of the agent
        namespace: String,
        /// The agent's service, which has run pods on
        service: String,
    },
    /// Whether a sandboxed runtime class still enforces a memory limit. Exit 0: it does. 1: it does not, or was not checked. 2: this cluster cannot tell
    LimitsCanary {
        /// A namespace that exists, and whose admission policy does not guard your own account
        namespace: String,
        /// The RuntimeClass you mean to name in runPods.runtimeClassName
        runtime_class: String,
    },
    /// Leader election: two replicas of the operator in a throwaway kind cluster, one Lease, a killed holder and a stopped one
    LeaderE2e,
    /// One operator watches two namespaces of a throwaway kind cluster, with one Role in each and none for the cluster
    NamespacesE2e,
    /// The Platform API in a throwaway kind cluster: it creates an agent and the operator makes it Ready; also a tool provider and aapctl
    ApiE2e,
    /// The whole chain in a throwaway kind cluster: a coder made through the Platform API, the registry, a pinned orchestrator, and traces
    ChainE2e,
    /// The real coder image in a throwaway kind cluster: Ready, its card, the registry, and a deletion that keeps its claim (3 GB to pull)
    CoderE2e,
    /// The real coder with an idle timeout in a throwaway kind cluster: it goes to sleep, and the annotation wakes it (3 GB to pull)
    SleepE2e,
    /// A folder agent calls the tool catalogue's Kubernetes server in a throwaway kind cluster, through a ToolProvider (3 GB to pull)
    #[command(name = "k10-e2e")]
    K10E2e,
    /// Run pods with the real coder in a throwaway kind cluster: isolation, the quota, the git sandbox and the network (3 GB to pull)
    RunPodsE2e,
    /// The pod-minute meter of the operator in a throwaway kind cluster: the minutes of a run pod reach a stub collector
    MeterE2e,
    /// One agent in a throwaway kind cluster that reads an AgentEnvironment, a SecurityProfile, a ToolUniverse and an AccessPolicy, and an AgentRoute
    SharedKindsE2e,
    /// The CPU guard of run pods in a throwaway kind cluster with metrics-server: its one rule, and what the coder's account reads
    CpuguardE2e,
    /// The CPU guard with the real coder in a throwaway kind cluster: the coder flags the run pod that burns (3 GB to pull, 12 minutes)
    CpuguardCoderE2e,
    /// A run pod under gVisor's runsc, in a k3d cluster that this job makes and deletes: that it runs, and what it costs, measured
    #[command(name = "gvisor-k3d")]
    GvisorK3d {
        /// How the job runs its second half: not for you
        #[arg(long, hide = true)]
        in_the_cluster: bool,
    },
    /// Two agents with a database each on one PostgreSQL server of a throwaway kind cluster: neither may read the other's
    SharedPostgresE2e,
}

pub fn run(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::RunPodsAdmission { namespace, service } => admission::run(&namespace, &service),
        Cmd::LimitsCanary {
            namespace,
            runtime_class,
        } => limits_canary::run(&namespace, &runtime_class),
        Cmd::LeaderE2e => e2e::leader::run(),
        Cmd::NamespacesE2e => e2e::namespaces::run(),
        Cmd::ApiE2e => e2e::api::run(),
        Cmd::ChainE2e => e2e::chain::run(),
        Cmd::CoderE2e => e2e::coder::run(),
        Cmd::SleepE2e => e2e::sleep::run(),
        Cmd::K10E2e => e2e::k10::run(),
        Cmd::RunPodsE2e => e2e::run_pods::run(),
        Cmd::MeterE2e => e2e::meter::run(),
        Cmd::SharedKindsE2e => e2e::shared_kinds::run(),
        Cmd::CpuguardE2e => e2e::cpu_guard::run(),
        Cmd::CpuguardCoderE2e => e2e::cpu_guard_coder::run(),
        Cmd::GvisorK3d {
            in_the_cluster: false,
        } => e2e::gvisor::run(),
        Cmd::GvisorK3d {
            in_the_cluster: true,
        } => e2e::gvisor::in_the_cluster(),
        Cmd::SharedPostgresE2e => e2e::shared_postgres::run(),
    }
}

fn kubectl(args: &[&str]) -> util::Cmd {
    util::Cmd::new("kubectl").args(args)
}

/// An object, or nothing when the API server says that it is not there. Any other failure is an error: "it cannot be asked" is not
/// "it is absent".
fn find(args: &[&str]) -> Result<Option<Value>> {
    let (code, out, err) = kubectl(&[&["get"], args, &["-o", "json"]].concat()).capture()?;
    if code == 0 {
        return serde_json::from_str(&out)
            .map(Some)
            .with_context(|| format!("read what kubectl says of {args:?}"));
    }
    if err.contains("NotFound") {
        return Ok(None);
    }
    bail!(
        "cannot tell whether {args:?} is there: {}",
        err.trim().chars().take(300).collect::<String>()
    )
}

/// What a job takes back when it ends, and when a person or CI stops it. It reads from the cluster what there is to take back, so it
/// may run twice, and at any moment.
struct Cleanup<F: Fn()>(F);

impl<F: Fn() + Clone + Send + 'static> Cleanup<F> {
    /// One for each run of xtask: a process has one handler of its signals.
    fn new(take_back: F) -> Result<Self> {
        let on_signal = take_back.clone();
        ctrlc::set_handler(move || {
            on_signal();
            std::process::exit(130);
        })
        .context("listen for the signals that stop this job")?;
        Ok(Self(take_back))
    }
}

impl<F: Fn()> Drop for Cleanup<F> {
    fn drop(&mut self) {
        (self.0)();
    }
}

/// Runs a command of a cleanup. A failure is said, and does not stop the rest.
fn undo(command: &util::Cmd) {
    let failure = match command.capture() {
        Ok((0, _, _)) => return,
        Ok((_, _, err)) => err,
        Err(err) => err.to_string(),
    };
    eprintln!(
        "not cleaned up: `{}`: {}",
        command.line().trim_start_matches("+ "),
        failure.trim()
    );
}
