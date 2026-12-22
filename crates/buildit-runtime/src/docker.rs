use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use buildit_core::{
    ContainerRuntime, DockerMountMode, DockerRuntimeConfig, ImageBuildSpec, RunOptions,
    RuntimeError, RuntimeLogLine,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio::time::timeout;
use tracing::{debug, info};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct DockerBuildKitRuntime {
    pub docker_bin: String,
    pub use_buildx: bool,
    pub mount_mode: DockerMountMode,
}

impl Default for DockerBuildKitRuntime {
    fn default() -> Self {
        Self {
            docker_bin: "docker".into(),
            use_buildx: false,
            mount_mode: DockerMountMode::Auto,
        }
    }
}

impl DockerBuildKitRuntime {
    pub fn new(docker_bin: impl Into<String>, use_buildx: bool) -> Self {
        Self {
            docker_bin: docker_bin.into(),
            use_buildx,
            mount_mode: DockerMountMode::Auto,
        }
    }

    pub fn from_config(cfg: &DockerRuntimeConfig) -> Self {
        Self {
            docker_bin: cfg.binary.clone(),
            use_buildx: cfg.use_buildx,
            mount_mode: cfg.mount_mode,
        }
    }

    /// Resolve `Auto` mount mode: use `Copy` inside containers (DooD where
    /// `/.dockerenv` exists) and zero-copy `Bind` on bare-metal hosts.
    pub fn effective_mount_mode(&self) -> DockerMountMode {
        match self.mount_mode {
            DockerMountMode::Auto => {
                if Path::new("/.dockerenv").exists() {
                    DockerMountMode::Copy
                } else {
                    DockerMountMode::Bind
                }
            }
            explicit => explicit,
        }
    }

    /// Pure helper to construct `docker run` CLI arguments for `bind` mode
    /// (unit-testable without a Docker daemon).
    pub fn build_run_args(opts: &RunOptions, container_name: &str) -> Vec<String> {
        let mut args = vec![
            "run".into(),
            "--rm".into(),
            "--name".into(),
            container_name.into(),
        ];
        Self::push_common_container_args(&mut args, opts);

        for mount in &opts.mounts {
            let mode = if mount.read_only { "ro" } else { "rw" };
            args.push("-v".into());
            args.push(format!(
                "{}:{}:{mode}",
                mount.host_path.to_string_lossy(),
                mount.container_path
            ));
        }
        for secret in &opts.secret_mounts {
            if let Some(local_path) = &secret.local_path {
                args.push("-v".into());
                args.push(format!(
                    "{}:{}:ro",
                    local_path.to_string_lossy(),
                    secret.container_path
                ));
            }
        }

        args.push(opts.image.clone());
        args.extend(opts.step.command.iter().cloned());
        args
    }

    /// Pure helper to construct `docker create` CLI arguments for `copy` mode
    /// (no host `-v` bind mounts; files are streamed via `docker cp`).
    pub fn build_create_args(opts: &RunOptions, container_name: &str) -> Vec<String> {
        let mut args = vec!["create".into(), "--name".into(), container_name.into()];
        Self::push_common_container_args(&mut args, opts);
        args.push(opts.image.clone());
        args.extend(opts.step.command.iter().cloned());
        args
    }

    fn push_common_container_args(args: &mut Vec<String>, opts: &RunOptions) {
        // Enforce strict network isolation unless explicitly permitted.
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

    /// Stream a local directory into `<container>:/` at `<container_path>` via
    /// `docker cp - <container>:/`, ensuring all parent directories exist and
    /// writable mount roots are owned by and accessible to non-root build users.
    async fn copy_dir_into_container(
        &self,
        container: &str,
        host_dir: &Path,
        container_path: &str,
        writable: bool,
        owner_uid: Option<u32>,
    ) -> Result<(), RuntimeError> {
        let host_dir = host_dir.to_path_buf();
        let target_rel = container_path.trim_start_matches('/').to_string();
        if target_rel.is_empty() {
            return Err(RuntimeError::ExecFailed {
                code: None,
                message: "container mount path cannot be '/'".into(),
            });
        }

        let tar_bytes = tokio::task::spawn_blocking(move || {
            pack_dir_for_copy(&host_dir, &target_rel, writable, owner_uid)
        })
        .await
        .map_err(|e| RuntimeError::ExecFailed {
            code: None,
            message: format!("failed to pack tar for docker cp: {e}"),
        })?
        .map_err(RuntimeError::Io)?;

        let mut child = Command::new(&self.docker_bin)
            .args(["cp", "-", &format!("{container}:/")])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| RuntimeError::Unavailable(format!("docker cp spawn failed: {e}")))?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(&tar_bytes).await?;
        }
        let out = child.wait_with_output().await?;
        if !out.status.success() {
            return Err(RuntimeError::ExecFailed {
                code: out.status.code(),
                message: format!(
                    "docker cp into {container}:{container_path} failed: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ),
            });
        }
        Ok(())
    }

    async fn run_step_copy(
        &self,
        opts: &RunOptions,
        container_name: &str,
        log_tx: Option<mpsc::Sender<RuntimeLogLine>>,
    ) -> Result<(), RuntimeError> {
        let create_args = Self::build_create_args(opts, container_name);
        let create_out = Command::new(&self.docker_bin)
            .args(&create_args)
            .output()
            .await
            .map_err(|e| RuntimeError::Unavailable(format!("docker create failed: {e}")))?;
        if !create_out.status.success() {
            return Err(RuntimeError::ExecFailed {
                code: create_out.status.code(),
                message: String::from_utf8_lossy(&create_out.stderr).trim().to_string(),
            });
        }

        let exec_res: Result<(), RuntimeError> = async {
            for mount in &opts.mounts {
                let writable = !mount.read_only;
                let owner_uid = if writable { opts.step.user_uid } else { None };
                self.copy_dir_into_container(
                    container_name,
                    &mount.host_path,
                    &mount.container_path,
                    writable,
                    owner_uid,
                )
                .await?;
            }
            for secret in &opts.secret_mounts {
                if let Some(local_path) = &secret.local_path {
                    self.copy_dir_into_container(
                        container_name,
                        local_path,
                        &secret.container_path,
                        false,
                        None,
                    )
                    .await?;
                }
            }

            let mut start_cmd = Command::new(&self.docker_bin);
            start_cmd.args(["start", "-a", container_name]);
            let (code, output) = self
                .stream_command(start_cmd, opts.timeout_secs, log_tx)
                .await?;
            if code != Some(0) {
                return Err(RuntimeError::ExecFailed {
                    code,
                    message: output,
                });
            }

            for mount in &opts.mounts {
                if mount.read_only {
                    continue;
                }
                tokio::fs::create_dir_all(&mount.host_path).await?;
                let src = format!(
                    "{container_name}:{}/.",
                    mount.container_path.trim_end_matches('/')
                );
                let out = Command::new(&self.docker_bin)
                    .args(["cp", &src])
                    .arg(&mount.host_path)
                    .output()
                    .await
                    .map_err(|e| RuntimeError::Unavailable(format!("docker cp out failed: {e}")))?;
                if !out.status.success() {
                    return Err(RuntimeError::ExecFailed {
                        code: out.status.code(),
                        message: format!(
                            "docker cp from {src} failed: {}",
                            String::from_utf8_lossy(&out.stderr).trim()
                        ),
                    });
                }
            }
            Ok(())
        }
        .await;

        let _ = Command::new(&self.docker_bin)
            .args(["rm", "-f", container_name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;

        exec_res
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
        let timeout_secs = if spec.timeout_secs == 0 {
            1800
        } else {
            spec.timeout_secs
        };
        let (code, output) = self.stream_command(cmd, timeout_secs, log_tx).await?;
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
        let suffix = &Uuid::new_v4().simple().to_string()[..8];
        let step_clean: String = opts
            .step
            .name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' })
            .take(40)
            .collect();
        let name = format!("buildit-{step_clean}-{suffix}");

        if self.effective_mount_mode() == DockerMountMode::Copy {
            return self.run_step_copy(&opts, &name, log_tx).await;
        }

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

pub(crate) fn pack_dir_for_copy(
    host_dir: &Path,
    target_rel: &str,
    writable: bool,
    owner_uid: Option<u32>,
) -> std::io::Result<Vec<u8>> {
    let mut builder = tar::Builder::new(Vec::new());
    let uid = if writable {
        owner_uid.unwrap_or(0) as u64
    } else {
        0
    };
    let parts: Vec<&str> = target_rel.split('/').filter(|s| !s.is_empty()).collect();
    let mut acc = PathBuf::new();
    for (idx, part) in parts.iter().enumerate() {
        acc.push(part);
        let is_target_root = idx + 1 == parts.len();
        let mut hdr = tar::Header::new_gnu();
        hdr.set_entry_type(tar::EntryType::Directory);
        hdr.set_size(0);
        hdr.set_mode(if is_target_root && writable {
            0o777
        } else {
            0o755
        });
        hdr.set_uid(if is_target_root { uid } else { 0 });
        hdr.set_gid(if is_target_root { uid } else { 0 });
        hdr.set_cksum();
        builder.append_data(&mut hdr, &acc, std::io::empty())?;
    }
    if host_dir.exists() {
        append_dir_normalized(&mut builder, host_dir, Path::new(target_rel), writable, uid)?;
    }
    builder.into_inner()
}

fn append_dir_normalized(
    builder: &mut tar::Builder<Vec<u8>>,
    src_dir: &Path,
    dst_rel: &Path,
    writable: bool,
    uid: u64,
) -> std::io::Result<()> {
    for entry in std::fs::read_dir(src_dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)?;
        let target = dst_rel.join(entry.file_name());
        if meta.is_dir() {
            let mut hdr = tar::Header::new_gnu();
            hdr.set_entry_type(tar::EntryType::Directory);
            hdr.set_size(0);
            hdr.set_mode(if writable { 0o777 } else { 0o755 });
            hdr.set_uid(uid);
            hdr.set_gid(uid);
            hdr.set_cksum();
            builder.append_data(&mut hdr, &target, std::io::empty())?;
            append_dir_normalized(builder, &path, &target, writable, uid)?;
        } else if meta.file_type().is_symlink() {
            let link_target = std::fs::read_link(&path)?;
            let mut hdr = tar::Header::new_gnu();
            hdr.set_entry_type(tar::EntryType::Symlink);
            hdr.set_size(0);
            hdr.set_mode(0o777);
            hdr.set_uid(uid);
            hdr.set_gid(uid);
            builder.append_link(&mut hdr, &target, &link_target)?;
        } else if meta.is_file() {
            let data = std::fs::read(&path)?;
            #[cfg(unix)]
            let is_exec = {
                use std::os::unix::fs::PermissionsExt;
                meta.permissions().mode() & 0o111 != 0
            };
            #[cfg(not(unix))]
            let is_exec = false;
            let mode = match (writable, is_exec) {
                (true, true) => 0o777,
                (true, false) => 0o666,
                (false, true) => 0o755,
                (false, false) => 0o644,
            };
            let mut hdr = tar::Header::new_gnu();
            hdr.set_entry_type(tar::EntryType::Regular);
            hdr.set_size(data.len() as u64);
            hdr.set_mode(mode);
            hdr.set_uid(uid);
            hdr.set_gid(uid);
            hdr.set_cksum();
            builder.append_data(&mut hdr, &target, data.as_slice())?;
        }
    }
    Ok(())
}
