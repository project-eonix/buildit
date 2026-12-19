use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use buildit_core::{
    ContainerRuntime, ImageBuildSpec, RunOptions, RuntimeError, RuntimeLogLine,
};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio::time::timeout;
use tracing::{debug, info};

#[derive(Debug, Clone)]
pub struct DockerBuildKitRuntime {
    pub docker_bin: String,
    pub use_buildx: bool,
}

impl Default for DockerBuildKitRuntime {
    fn default() -> Self {
        Self {
            docker_bin: "docker".into(),
            use_buildx: false,
        }
    }
}

impl DockerBuildKitRuntime {
    pub fn new(docker_bin: impl Into<String>, use_buildx: bool) -> Self {
        Self {
            docker_bin: docker_bin.into(),
            use_buildx,
        }
    }

    /// Pure helper to construct `docker run` CLI arguments (unit-testable without daemon).
    pub fn build_run_args(opts: &RunOptions, container_name: &str) -> Vec<String> {
        let mut args = vec![
            "run".into(),
            "--rm".into(),
            "--name".into(),
            container_name.into(),
        ];

        // Enforce strict network isolation unless explicitly permitted (Stage 2 is always false).
        if !opts.step.network_enabled {
            args.push("--network".into());
            args.push("none".into());
        }

        if let Some(platform) = &opts.platform {
            args.push("--platform".into());
            args.push(platform.clone());
        }
        if let Some(mem_mb) = opts.memory_limit_mb {
            args.push("--memory".into());
            args.push(format!("{mem_mb}m"));
        }
        if let Some(cpus) = opts.cpus {
            args.push("--cpus".into());
            args.push(format!("{cpus:.2}"));
        }
        if let Some(user) = &opts.step.user {
            args.push("--user".into());
            args.push(user.clone());
        }

        args.push("--workdir".into());
        args.push(opts.step.workdir.clone());

        for (k, v) in &opts.step.env {
            args.push("-e".into());
            args.push(format!("{k}={v}"));
        }
        for mount in &opts.mounts {
            let mode = if mount.read_only { "ro" } else { "rw" };
            args.push("-v".into());
            args.push(format!(
                "{}:{}:{mode}",
                mount.host_path.to_string_lossy(),
                mount.container_path
            ));
        }

        args.push(opts.image.clone());
        args.extend(opts.step.command.iter().cloned());
        args
    }

    async fn stream_command(
        &self,
        mut cmd: Command,
        timeout_secs: u64,
        log_tx: Option<mpsc::Sender<RuntimeLogLine>>,
    ) -> Result<(Option<i32>, String), RuntimeError> {
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd
            .spawn()
            .map_err(|e| RuntimeError::Unavailable(format!("failed to spawn docker: {e}")))?;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let tx_out = log_tx.clone();
        let tx_err = log_tx;

        let out_handle = tokio::spawn(async move {
            let mut collected = String::new();
            if let Some(stream) = stdout {
                let mut lines = BufReader::new(stream).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    collected.push_str(&line);
                    collected.push('\n');
                    if let Some(tx) = &tx_out {
                        let _ = tx
                            .send(RuntimeLogLine {
                                stream: "stdout".into(),
                                line,
                            })
                            .await;
                    }
                }
            }
            collected
        });

        let err_handle = tokio::spawn(async move {
            let mut collected = String::new();
            if let Some(stream) = stderr {
                let mut lines = BufReader::new(stream).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    collected.push_str(&line);
                    collected.push('\n');
                    if let Some(tx) = &tx_err {
                        let _ = tx
                            .send(RuntimeLogLine {
                                stream: "stderr".into(),
                                line,
                            })
                            .await;
                    }
                }
            }
            collected
        });

        let wait_fut = child.wait();
        let status = if timeout_secs > 0 {
            match timeout(Duration::from_secs(timeout_secs), wait_fut).await {
                Ok(res) => res.map_err(RuntimeError::Io)?,
                Err(_) => {
                    let _ = child.kill().await;
                    return Err(RuntimeError::ExecFailed {
                        code: None,
                        message: format!("timed out after {timeout_secs}s"),
                    });
                }
            }
        } else {
            wait_fut.await.map_err(RuntimeError::Io)?
        };

        let stdout_text = out_handle.await.unwrap_or_default();
        let stderr_text = err_handle.await.unwrap_or_default();

        if status.success() {
            Ok((status.code(), stdout_text))
        } else {
            let snippet = stderr_text
                .lines()
                .rev()
                .take(15)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("\n");
            Ok((status.code(), snippet))
        }
    }

    async fn run_simple(&self, args: &[&str]) -> Result<String, RuntimeError> {
        let output = Command::new(&self.docker_bin)
            .args(args)
            .output()
            .await
            .map_err(|e| RuntimeError::Unavailable(format!("docker exec error: {e}")))?;
        if !output.status.success() {
            return Err(RuntimeError::ExecFailed {
                code: output.status.code(),
                message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
            });
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }
}

#[async_trait]
impl ContainerRuntime for DockerBuildKitRuntime {
    fn kind(&self) -> &'static str {
        "docker"
    }

    async fn image_exists_local(&self, image_ref: &str) -> Result<bool, RuntimeError> {
        let output = Command::new(&self.docker_bin)
            .args(["image", "inspect", image_ref])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .map_err(|e| RuntimeError::Unavailable(format!("docker inspect failed: {e}")))?;
        Ok(output.success())
    }

    async fn build_image(
        &self,
        spec: ImageBuildSpec,
        log_tx: Option<mpsc::Sender<RuntimeLogLine>>,
    ) -> Result<String, RuntimeError> {
        let df_path = spec.context_dir.join("Dockerfile.buildit");
        tokio::fs::write(&df_path, &spec.dockerfile_content).await?;

        let mut cmd = Command::new(&self.docker_bin);
        cmd.env("DOCKER_BUILDKIT", "1");
        if self.use_buildx {
            cmd.args(["buildx", "build", "--load"]);
        } else {
            cmd.arg("build");
        }
        cmd.args(["-t", &spec.tag, "-f"]);
        cmd.arg(&df_path);
        if let Some(platform) = &spec.platform {
            cmd.args(["--platform", platform]);
        }
        cmd.arg(&spec.context_dir);

        info!(tag = %spec.tag, "building buildroot image with BuildKit");
        let (code, output) = self.stream_command(cmd, 1800, log_tx).await?;
        if code != Some(0) {
            return Err(RuntimeError::BuildFailed(output));
        }
        let id = self
            .run_simple(&["image", "inspect", "--format", "{{.Id}}", &spec.tag])
            .await?;
        debug!(tag = %spec.tag, id = %id, "built image");
        Ok(id)
    }

    async fn run_step(
        &self,
        opts: RunOptions,
        log_tx: Option<mpsc::Sender<RuntimeLogLine>>,
    ) -> Result<(), RuntimeError> {
        let name = format!("buildit-{}", opts.step.name.replace('/', "-"));
        let args = Self::build_run_args(&opts, &name);
        let mut cmd = Command::new(&self.docker_bin);
        cmd.args(&args);

        let result = self
            .stream_command(cmd, opts.timeout_secs, log_tx)
            .await;
        if let Err(err) = &result {
            let _ = Command::new(&self.docker_bin)
                .args(["rm", "-f", &name])
                .status()
                .await;
            return Err(RuntimeError::ExecFailed {
                code: None,
                message: err.to_string(),
            });
        }
        let (code, output) = result?;
        if code != Some(0) {
            return Err(RuntimeError::ExecFailed {
                code,
                message: output,
            });
        }
        Ok(())
    }

    async fn pull_image(&self, image_ref: &str) -> Result<(), RuntimeError> {
        self.run_simple(&["pull", image_ref]).await?;
        Ok(())
    }

    async fn push_image(&self, image_ref: &str) -> Result<(), RuntimeError> {
        self.run_simple(&["push", image_ref]).await?;
        Ok(())
    }

    async fn tag_image(&self, source: &str, target: &str) -> Result<(), RuntimeError> {
        self.run_simple(&["tag", source, target]).await?;
        Ok(())
    }

    async fn remove_image(&self, image_ref: &str) -> Result<(), RuntimeError> {
        self.run_simple(&["rmi", "-f", image_ref]).await?;
        Ok(())
    }

    async fn image_size_bytes(&self, image_ref: &str) -> Result<u64, RuntimeError> {
        let out = self
            .run_simple(&["image", "inspect", "--format", "{{.Size}}", image_ref])
            .await?;
        out.trim().parse::<u64>().map_err(|e| {
            RuntimeError::ExecFailed {
                code: None,
                message: format!("failed to parse image size '{out}': {e}"),
            }
        })
    }
}
