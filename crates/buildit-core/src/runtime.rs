use std::path::PathBuf;

use async_trait::async_trait;
use thiserror::Error;
use tokio::sync::mpsc;

use crate::driver::ContainerStep;

#[derive(Debug, Error)]
pub enum RuntimeError {
    #[error("container runtime unavailable: {0}")]
    Unavailable(String),
    #[error("image build failed: {0}")]
    BuildFailed(String),
    #[error("container execution failed (exit={code:?}): {message}")]
    ExecFailed { code: Option<i32>, message: String },
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone)]
pub struct ImageBuildSpec {
    pub tag: String,
    pub context_dir: PathBuf,
    pub dockerfile_content: String,
    pub platform: Option<String>,
    pub timeout_secs: u64,
}

#[derive(Debug, Clone)]
pub struct BindMount {
    pub host_path: PathBuf,
    pub container_path: String,
    pub read_only: bool,
}

/// Read-only secret mount for isolated workloads (e.g. signing private keys).
/// On Kubernetes, mounts `k8s_secret_name` directly into the ephemeral Pod so
/// the controller Pod never needs the private key on its own filesystem.
/// On Docker, mounts `local_path` read-only into the ephemeral container.
#[derive(Debug, Clone)]
pub struct SecretMount {
    pub k8s_secret_name: String,
    pub local_path: Option<PathBuf>,
    pub container_path: String,
}

#[derive(Debug, Clone)]
pub struct RunOptions {
    pub image: String,
    pub step: ContainerStep,
    pub mounts: Vec<BindMount>,
    pub secret_mounts: Vec<SecretMount>,
    pub memory_limit_mb: Option<u64>,
    pub cpus: Option<f32>,
    pub timeout_secs: u64,
    pub platform: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RuntimeLogLine {
    pub stream: String, // "stdout" | "stderr" | "system"
    pub line: String,
}

/// Abstract container runtime backend.
/// Phase 1 implements Docker / BuildKit; Phase 2 plugs in Kubernetes Pod runtime.
#[async_trait]
pub trait ContainerRuntime: Send + Sync {
    fn kind(&self) -> &'static str;

    async fn image_exists_local(&self, image_ref: &str) -> Result<bool, RuntimeError>;

    async fn build_image(
        &self,
        spec: ImageBuildSpec,
        log_tx: Option<mpsc::Sender<RuntimeLogLine>>,
    ) -> Result<String, RuntimeError>;

    async fn run_step(
        &self,
        opts: RunOptions,
        log_tx: Option<mpsc::Sender<RuntimeLogLine>>,
    ) -> Result<(), RuntimeError>;

    async fn pull_image(&self, image_ref: &str) -> Result<(), RuntimeError>;

    async fn push_image(&self, image_ref: &str) -> Result<(), RuntimeError>;

    async fn tag_image(&self, source: &str, target: &str) -> Result<(), RuntimeError>;

    async fn remove_image(&self, image_ref: &str) -> Result<(), RuntimeError>;

    /// Return the local uncompressed OCI image size in bytes when available.
    async fn image_size_bytes(&self, _image_ref: &str) -> Result<u64, RuntimeError> {
        Ok(0)
    }
}
