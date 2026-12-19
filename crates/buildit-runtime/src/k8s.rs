use async_trait::async_trait;
use buildit_core::{
    ContainerRuntime, ImageBuildSpec, RunOptions, RuntimeError, RuntimeLogLine,
};
use tokio::sync::mpsc;

/// Placeholder Kubernetes Pod runtime backend (Phase 3).
/// Designed to implement the exact same `ContainerRuntime` trait as Docker/BuildKit.
#[derive(Debug, Clone)]
pub struct KubernetesPodRuntime {
    pub namespace: String,
    pub service_account: String,
}

impl Default for KubernetesPodRuntime {
    fn default() -> Self {
        Self {
            namespace: "buildit".into(),
            service_account: "buildit-worker".into(),
        }
    }
}

#[async_trait]
impl ContainerRuntime for KubernetesPodRuntime {
    fn kind(&self) -> &'static str {
        "kubernetes"
    }

    async fn image_exists_local(&self, _image_ref: &str) -> Result<bool, RuntimeError> {
        Err(RuntimeError::Unavailable(
            "kubernetes pod runtime is planned for Phase 3".into(),
        ))
    }

    async fn build_image(
        &self,
        _spec: ImageBuildSpec,
        _log_tx: Option<mpsc::Sender<RuntimeLogLine>>,
    ) -> Result<String, RuntimeError> {
        Err(RuntimeError::Unavailable(
            "kubernetes pod runtime is planned for Phase 3".into(),
        ))
    }

    async fn run_step(
        &self,
        _opts: RunOptions,
        _log_tx: Option<mpsc::Sender<RuntimeLogLine>>,
    ) -> Result<(), RuntimeError> {
        Err(RuntimeError::Unavailable(
            "kubernetes pod runtime is planned for Phase 3".into(),
        ))
    }

    async fn pull_image(&self, _image_ref: &str) -> Result<(), RuntimeError> {
        Err(RuntimeError::Unavailable(
            "kubernetes pod runtime is planned for Phase 3".into(),
        ))
    }

    async fn push_image(&self, _image_ref: &str) -> Result<(), RuntimeError> {
        Err(RuntimeError::Unavailable(
            "kubernetes pod runtime is planned for Phase 3".into(),
        ))
    }

    async fn tag_image(&self, _source: &str, _target: &str) -> Result<(), RuntimeError> {
        Err(RuntimeError::Unavailable(
            "kubernetes pod runtime is planned for Phase 3".into(),
        ))
    }

    async fn remove_image(&self, _image_ref: &str) -> Result<(), RuntimeError> {
        Err(RuntimeError::Unavailable(
            "kubernetes pod runtime is planned for Phase 3".into(),
        ))
    }
}
