//! `cargo xtask chart <job>`: the operator's Helm chart, `deploy/operator`: the image pins of its values file, and the
//! configuration file it renders for the Platform API.

mod api_config;
mod bump_tag;
mod release_pin;
mod render;
mod values;

use std::path::PathBuf;

use anyhow::Result;
use clap::Subcommand;

#[derive(Subcommand)]
pub enum Cmd {
    /// Set the image tag of one component in a values file, that one line only (CI writes the tags in git with it)
    BumpTag {
        /// The values file
        file: PathBuf,
        /// sha-<7 hex digits>
        tag: String,
        /// operator is image.tag, api is api.image.tag
        #[arg(value_enum, default_value_t = bump_tag::Component::Operator)]
        component: bump_tag::Component,
    },
    /// Pin both images by tag and digest in a COPY of the chart's values file, for a release (refuses a file git tracks)
    ReleasePin {
        /// The values file of the copy
        file: PathBuf,
        /// X.Y.Z, without a leading v
        version: String,
        /// sha256:<64 hex digits>, the operator's image
        operator_digest: String,
        /// sha256:<64 hex digits>, the Platform API's image
        api_digest: String,
    },
    /// Write the configuration file the API's pod would read to a file (needs helm)
    ApiConfig {
        /// The file to write
        out: PathBuf,
        /// Arguments of `helm template`, such as -f values.yaml
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        helm_args: Vec<String>,
    },
    /// Write that file for every shape of values the API is tested in, for `api --check` (needs helm)
    ApiShapes {
        /// The directory to write to: one <shape>.yaml each, and refused/ for the ones the binary must refuse
        dir: PathBuf,
    },
    /// The rendered chart keeps its guarantees: the goldens, the operator, the Platform API, run pods, refused values (needs helm 4, AAP_OPERATOR_BIN)
    RenderChecks {
        /// Rewrite tests/golden/*.yaml first, for a deliberate change
        #[arg(long)]
        update: bool,
    },
}

pub fn run(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::BumpTag {
            file,
            tag,
            component,
        } => bump_tag::run(&file, &tag, component),
        Cmd::ReleasePin {
            file,
            version,
            operator_digest,
            api_digest,
        } => release_pin::run(&file, &version, &operator_digest, &api_digest),
        Cmd::ApiConfig { out, helm_args } => api_config::run(&out, &helm_args),
        Cmd::ApiShapes { dir } => api_config::shapes(&dir),
        Cmd::RenderChecks { update } => render::run(update),
    }
}
