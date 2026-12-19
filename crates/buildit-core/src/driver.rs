use std::collections::BTreeMap;
use std::path::PathBuf;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::env_key::{BaseEnvCacheSpec, EnvCacheSpec};
use crate::model::{DistroFamily, DistroProfile};

#[derive(Debug, Error)]
pub enum DriverError {
    #[error("invalid profile: {0}")]
    InvalidProfile(String),
    #[error("unsupported arch '{arch}' for profile '{profile}'")]
    UnsupportedArch { arch: String, profile: String },
    #[error("missing required field: {0}")]
    MissingField(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContainerStep {
    pub name: String,
    pub command: Vec<String>,
    pub workdir: String,
    pub user: Option<String>,
    pub env: BTreeMap<String, String>,
    /// Stage 2 builds MUST keep this false (`--network=none`).
    pub network_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildContext {
    pub build_id: String,
    pub arch: String,
    pub package_name: String,
    pub source_dir: PathBuf,
    pub output_dir: PathBuf,
    pub repo_snapshot_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignRequest {
    pub artifacts_dir: PathBuf,
    pub key_ref: String,
    pub key_passphrase_env: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoIndexRequest {
    pub repo_dir: PathBuf,
    pub arch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenderedCommand {
    pub program: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

#[async_trait]
pub trait DistroDriver: Send + Sync {
    fn family(&self) -> DistroFamily;
    fn driver_version(&self) -> &'static str;

    /// Stage 0: sandboxed dependency extraction step (never runs on hub host).
    fn prepare_source_plan(&self, ctx: &BuildContext, profile: &DistroProfile) -> ContainerStep;

    /// Stage 1a: render Dockerfile for L2 base buildroot image.
    /// In `repo-scratch` mode this bootstraps from repositories into `FROM scratch`.
    fn render_l2_dockerfile(
        &self,
        spec: &BaseEnvCacheSpec,
        profile: &DistroProfile,
    ) -> Result<String, DriverError>;

    /// Stage 1b: render Dockerfile for L1 package-specific buildroot image,
    /// layered directly on top of the cached L2 base image reference.
    fn render_l1_dockerfile(
        &self,
        base_image_ref: &str,
        spec: &EnvCacheSpec,
        profile: &DistroProfile,
    ) -> Result<String, DriverError>;

    /// Stage 2: isolated offline (`network_enabled = false`) package build step.
    fn build_package_plan(&self, ctx: &BuildContext, profile: &DistroProfile) -> ContainerStep;

    /// Parse raw stdout from Stage 0 dep extraction into normalized dependency strings.
    fn parse_dep_output(&self, raw_stdout: &str) -> Vec<String>;

    /// Command specification used by isolated `buildit-signer` to sign built artifacts.
    fn sign_command(&self, req: &SignRequest, profile: &DistroProfile) -> Option<RenderedCommand>;

    /// Command specification used by `buildit-signer` to generate/update repository metadata.
    fn index_command(&self, req: &RepoIndexRequest, profile: &DistroProfile) -> RenderedCommand;
}
