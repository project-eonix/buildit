use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use buildit_core::{
    ContainerRuntime, ImageBuildSpec, KubernetesRuntimeConfig, PvcAccessMode, RunOptions,
    RuntimeError, RuntimeLogLine,
};
use futures_util::AsyncBufReadExt as FuturesAsyncBufReadExt;
use k8s_openapi::api::core::v1::{
    Capabilities, Container, EnvVar, LocalObjectReference, PersistentVolumeClaimVolumeSource, Pod,
    PodSpec, ResourceRequirements, SeccompProfile, SecretVolumeSource, SecurityContext, Volume,
    VolumeMount,
};
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use kube::api::{Api, DeleteParams, LogParams, PostParams};
use kube::Client;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{OnceCell, mpsc};
use tokio::time::timeout;
use tracing::{info, warn};
use uuid::Uuid;

/// Native Kubernetes Pod runtime implementing `ContainerRuntime` via `kube-rs`.
///
/// - **Stage 1 (`build_image`)**: builds & pushes OCI images via an unprivileged
///   rootless `buildkitd` service using `buildctl --addr`. Zero DinD and zero
///   `privileged: true`.
/// - **Stage 0 / Stage 2 / Signer (`run_step`)**: spawns an isolated ephemeral
///   Pod (`restartPolicy: Never`, `hostNetwork/PID/IPC: false`,
///   `automountServiceAccountToken: false`, non-root `securityContext`,
///   optional `runtimeClassName`, `buildit.io/network-isolated: "true"` label)
///   mounting `BindMount`s as `subPath`s on the shared work PVC (with RWO node
///   affinity or RWX free scheduling) and `SecretMount`s directly from K8s
///   Secrets.
pub struct KubernetesPodRuntime {
    pub cfg: KubernetesRuntimeConfig,
    client: OnceCell<Client>,
}

impl std::fmt::Debug for KubernetesPodRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KubernetesPodRuntime")
            .field("cfg", &self.cfg)
            .finish()
    }
}

impl KubernetesPodRuntime {
    pub fn from_config(cfg: &KubernetesRuntimeConfig) -> Self {
        Self {
            cfg: cfg.resolved(),
            client: OnceCell::new(),
        }
    }

    async fn client(&self) -> Result<&Client, RuntimeError> {
        self.client
            .get_or_try_init(|| async {
                Client::try_default().await.map_err(|e| {
                    RuntimeError::Unavailable(format!(
                        "failed to initialize Kubernetes client: {e}"
                    ))
                })
            })
            .await
    }

    /// Resolve a `BindMount.host_path` relative to `cfg.work_dir` for PVC `subPath`.
    pub fn resolve_pvc_subpath(&self, host_path: &Path) -> Result<Option<String>, RuntimeError> {
        let work_dir = &self.cfg.work_dir;
        if work_dir.as_os_str().is_empty() {
            return Err(RuntimeError::ExecFailed {
                code: None,
                message: "runtime.kubernetes.work_dir must be configured for PVC subPath mounts"
                    .into(),
            });
        }
        let rel = host_path.strip_prefix(work_dir).map_err(|_| {
            RuntimeError::ExecFailed {
                code: None,
                message: format!(
                    "mount path '{}' is outside runtime.kubernetes.work_dir '{}'",
                    host_path.display(),
                    work_dir.display()
                ),
            }
        })?;
        let cleaned = rel
            .components()
            .filter_map(|c| match c {
                std::path::Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("/");
        if cleaned.is_empty() {
            Ok(None)
        } else {
            Ok(Some(cleaned))
        }
    }

    /// Construct a strongly-typed Kubernetes Pod for a build/prep/signer step.
    pub fn build_step_pod(&self, pod_name: &str, opts: &RunOptions) -> Result<Pod, RuntimeError> {
        let mut labels = BTreeMap::new();
        labels.insert("app.kubernetes.io/managed-by".into(), "buildit".into());
        labels.insert("buildit.io/step".into(), sanitize_k8s_label(&opts.step.name));
        if !opts.step.network_enabled {
            labels.insert("buildit.io/network-isolated".into(), "true".into());
        }

        let env: Vec<EnvVar> = opts
            .step
            .env
            .iter()
            .map(|(k, v)| EnvVar {
                name: k.clone(),
                value: Some(v.clone()),
                ..Default::default()
            })
            .collect();

        let mut limits = BTreeMap::new();
        if let Some(mem_mb) = opts.memory_limit_mb {
            limits.insert("memory".into(), Quantity(format!("{mem_mb}Mi")));
        }
        if let Some(cpus) = opts.cpus {
            limits.insert("cpu".into(), Quantity(format!("{cpus:.2}")));
        }

        let mut volumes = Vec::new();
        let mut volume_mounts = Vec::new();

        if !opts.mounts.is_empty() {
            if self.cfg.work_pvc.trim().is_empty() {
                return Err(RuntimeError::ExecFailed {
                    code: None,
                    message: "runtime.kubernetes.work_pvc is empty; cannot mount step workspaces"
                        .into(),
                });
            }
            volumes.push(Volume {
                name: "work".into(),
                persistent_volume_claim: Some(PersistentVolumeClaimVolumeSource {
                    claim_name: self.cfg.work_pvc.clone(),
                    read_only: Some(false),
                }),
                ..Default::default()
            });
            for mount in &opts.mounts {
                let sub_path = self.resolve_pvc_subpath(&mount.host_path)?;
                volume_mounts.push(VolumeMount {
                    name: "work".into(),
                    mount_path: mount.container_path.clone(),
                    sub_path,
                    read_only: Some(mount.read_only),
                    ..Default::default()
                });
            }
        }

        for (idx, secret) in opts.secret_mounts.iter().enumerate() {
            if secret.k8s_secret_name.trim().is_empty() {
                return Err(RuntimeError::ExecFailed {
                    code: None,
                    message: format!(
                        "secret mount '{}' missing k8s_secret_name",
                        secret.container_path
                    ),
                });
            }
            let vol_name = format!("secret-{idx}");
            volumes.push(Volume {
                name: vol_name.clone(),
                secret: Some(SecretVolumeSource {
                    secret_name: Some(secret.k8s_secret_name.clone()),
                    default_mode: Some(0o444),
                    ..Default::default()
                }),
                ..Default::default()
            });
            volume_mounts.push(VolumeMount {
                name: vol_name,
                mount_path: secret.container_path.clone(),
                read_only: Some(true),
                ..Default::default()
            });
        }

        let (run_as_user, run_as_group) =
            parse_k8s_user(opts.step.user.as_deref(), opts.step.user_uid);
        let security_context = SecurityContext {
            run_as_non_root: Some(true),
            run_as_user: Some(run_as_user),
            run_as_group,
            allow_privilege_escalation: Some(false),
            capabilities: Some(Capabilities {
                drop: Some(vec!["ALL".into()]),
                ..Default::default()
            }),
            seccomp_profile: Some(SeccompProfile {
                type_: "RuntimeDefault".into(),
                ..Default::default()
            }),
            ..Default::default()
        };

        let container = Container {
            name: "step".into(),
            image: Some(opts.image.clone()),
            working_dir: Some(opts.step.workdir.clone()),
            command: Some(opts.step.command.clone()),
            env: (!env.is_empty()).then_some(env),
            resources: (!limits.is_empty()).then_some(ResourceRequirements {
                limits: Some(limits),
                ..Default::default()
            }),
            volume_mounts: (!volume_mounts.is_empty()).then_some(volume_mounts),
            security_context: Some(security_context),
            ..Default::default()
        };

        let node_name = match self.cfg.pvc_access_mode {
            PvcAccessMode::Rwo => self.cfg.node_name.clone(),
            PvcAccessMode::Rwx => None,
        };

        let image_pull_secrets = (!self.cfg.image_pull_secrets.is_empty()).then(|| {
            self.cfg
                .image_pull_secrets
                .iter()
                .map(|name| LocalObjectReference { name: name.clone() })
                .collect()
        });

        Ok(Pod {
            metadata: ObjectMeta {
                name: Some(pod_name.to_string()),
                namespace: Some(self.cfg.namespace.clone()),
                labels: Some(labels),
                ..Default::default()
            },
            spec: Some(PodSpec {
                restart_policy: Some("Never".into()),
                service_account_name: Some(self.cfg.service_account.clone()),
                automount_service_account_token: Some(false),
                host_network: Some(false),
                host_pid: Some(false),
                host_ipc: Some(false),
                active_deadline_seconds: Some(opts.timeout_secs.max(60) as i64),
                runtime_class_name: self.cfg.runtime_class.clone(),
                node_name,
                image_pull_secrets,
                volumes: (!volumes.is_empty()).then_some(volumes),
                containers: vec![container],
                ..Default::default()
            }),
            ..Default::default()
        })
    }

    /// Construct `buildctl` CLI arguments for building & pushing via rootless `buildkitd`.
    pub fn build_buildctl_args(&self, spec: &ImageBuildSpec) -> Result<Vec<String>, RuntimeError> {
        let addr = self
            .cfg
            .buildkit_addr
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                RuntimeError::Unavailable(
                    "runtime.kubernetes.buildkit_addr is required for Kubernetes image builds"
                        .into(),
                )
            })?;

        let ctx_str = spec.context_dir.to_string_lossy().to_string();
        let mut args = vec![
            "--addr".into(),
            addr.into(),
            "build".into(),
            "--frontend".into(),
            "dockerfile.v0".into(),
            "--local".into(),
            format!("context={ctx_str}"),
            "--local".into(),
            format!("dockerfile={ctx_str}"),
            "--opt".into(),
            "filename=Dockerfile.buildit".into(),
            "--output".into(),
            format!("type=image,name={},push=true", spec.tag),
        ];
        if let Some(platform) = &spec.platform {
            args.push("--opt".into());
            args.push(format!("platform={platform}"));
        }
        Ok(args)
    }

    async fn wait_and_stream_pod(
        &self,
        pods: &Api<Pod>,
        pod_name: &str,
        timeout_secs: u64,
        log_tx: Option<mpsc::Sender<RuntimeLogLine>>,
    ) -> Result<(), RuntimeError> {
        let wait_fut = async {
            // Returns `(completed_cleanly, streamed_line_count)` so fallback full-log
            // retrieval never re-emits lines that were already streamed.
            let mut log_task: Option<tokio::task::JoinHandle<(bool, usize)>> = None;

            loop {
                let pod = pods.get(pod_name).await.map_err(|e| {
                    RuntimeError::ExecFailed {
                        code: None,
                        message: format!("failed to get pod '{pod_name}': {e}"),
                    }
                })?;

                let phase = pod
                    .status
                    .as_ref()
                    .and_then(|s| s.phase.as_deref())
                    .unwrap_or("Pending");

                // Detect image pull or container config errors early so we don't hang.
                if let Some(statuses) = pod
                    .status
                    .as_ref()
                    .and_then(|s| s.container_statuses.as_ref())
                {
                    for cs in statuses {
                        if let Some(waiting) = cs.state.as_ref().and_then(|s| s.waiting.as_ref()) {
                            if let Some(reason) = waiting.reason.as_deref() {
                                if matches!(
                                    reason,
                                    "ErrImagePull"
                                        | "ImagePullBackOff"
                                        | "CreateContainerConfigError"
                                        | "CreateContainerError"
                                        | "InvalidImageName"
                                ) {
                                    let msg = waiting.message.as_deref().unwrap_or(reason);
                                    return Err(RuntimeError::ExecFailed {
                                        code: Some(1),
                                        message: format!(
                                            "pod '{pod_name}' failed to start ({reason}): {msg}"
                                        ),
                                    });
                                }
                            }
                        }
                    }
                }

                // Start live follow log stream ONLY while Running (avoid kubelet fsnotify
                // watcher errors on already-terminated Pods).
                if log_task.is_none() && phase == "Running" && log_tx.is_some() {
                    let pods_clone = pods.clone();
                    let name_clone = pod_name.to_string();
                    let tx_clone = log_tx.clone().unwrap();
                    log_task = Some(tokio::spawn(async move {
                        let lp = LogParams {
                            follow: true,
                            ..Default::default()
                        };
                        let mut streamed_lines = 0usize;
                        match pods_clone.log_stream(&name_clone, &lp).await {
                            Ok(stream) => {
                                let mut lines = stream.lines();
                                loop {
                                    match futures_util::TryStreamExt::try_next(&mut lines).await {
                                        Ok(Some(line)) => {
                                            if line.contains("failed to create fsnotify watcher") {
                                                warn!(
                                                    pod = %name_clone,
                                                    streamed_lines,
                                                    "kubelet fsnotify limit hit on follow stream; will fetch remaining logs on exit"
                                                );
                                                return (false, streamed_lines);
                                            }
                                            streamed_lines += 1;
                                            let _ = tx_clone
                                                .send(RuntimeLogLine {
                                                    stream: "stdout".into(),
                                                    line,
                                                })
                                                .await;
                                        }
                                        Ok(None) => return (true, streamed_lines),
                                        Err(e) => {
                                            warn!(
                                                pod = %name_clone,
                                                streamed_lines,
                                                error = %e,
                                                "pod log stream interrupted; will fetch remaining logs on exit"
                                            );
                                            return (false, streamed_lines);
                                        }
                                    }
                                }
                            }
                            Err(e) => {
                                warn!(pod = %name_clone, error = %e, "pod log stream ended with error");
                                (false, 0)
                            }
                        }
                    }));
                }

                match phase {
                    "Succeeded" => {
                        let (streamed_ok, streamed_lines) = if let Some(handle) = log_task.take() {
                            timeout(Duration::from_secs(10), handle)
                                .await
                                .ok()
                                .and_then(|r| r.ok())
                                .unwrap_or((false, 0))
                        } else {
                            (false, 0)
                        };
                        if !streamed_ok
                            && let Some(tx) = &log_tx
                            && let Ok(full_logs) = pods.logs(pod_name, &LogParams::default()).await
                        {
                            for line in full_logs.lines().skip(streamed_lines) {
                                let _ = tx
                                    .send(RuntimeLogLine {
                                        stream: "stdout".into(),
                                        line: line.to_string(),
                                    })
                                    .await;
                            }
                        }
                        return Ok(());
                    }
                    "Failed" => {
                        let (streamed_ok, streamed_lines) = if let Some(handle) = log_task.take() {
                            timeout(Duration::from_secs(10), handle)
                                .await
                                .ok()
                                .and_then(|r| r.ok())
                                .unwrap_or((false, 0))
                        } else {
                            (false, 0)
                        };
                        let full_logs = pods
                            .logs(pod_name, &LogParams::default())
                            .await
                            .unwrap_or_default();
                        if !streamed_ok && let Some(tx) = &log_tx {
                            for line in full_logs.lines().skip(streamed_lines) {
                                let _ = tx
                                    .send(RuntimeLogLine {
                                        stream: "stdout".into(),
                                        line: line.to_string(),
                                    })
                                    .await;
                            }
                        }
                        let exit_code = pod
                            .status
                            .as_ref()
                            .and_then(|s| s.container_statuses.as_ref())
                            .and_then(|v| v.first())
                            .and_then(|cs| cs.state.as_ref())
                            .and_then(|st| st.terminated.as_ref())
                            .map(|t| t.exit_code);
                        let tail: String = full_logs
                            .lines()
                            .rev()
                            .take(25)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect::<Vec<_>>()
                            .join("\n");
                        return Err(RuntimeError::ExecFailed {
                            code: exit_code.or(Some(1)),
                            message: if tail.trim().is_empty() {
                                format!("kubernetes pod '{pod_name}' failed")
                            } else {
                                tail.trim().to_string()
                            },
                        });
                    }
                    _ => tokio::time::sleep(Duration::from_secs(1)).await,
                }
            }
        };

        let res = timeout(Duration::from_secs(timeout_secs.max(60)), wait_fut).await;

        let _ = pods.delete(pod_name, &DeleteParams::default()).await;

        match res {
            Ok(inner) => inner,
            Err(_) => Err(RuntimeError::ExecFailed {
                code: None,
                message: format!("kubernetes pod '{pod_name}' timed out after {timeout_secs}s"),
            }),
        }
    }
}

/// Map `ContainerStep.user` / `ContainerStep.user_uid` to numeric
/// `(runAsUser, runAsGroup)` for Kubernetes `securityContext`.
fn parse_k8s_user(user: Option<&str>, user_uid: Option<u32>) -> (i64, Option<i64>) {
    if let Some(uid) = user_uid
        && uid > 0
    {
        let gid = user.and_then(|u| {
            u.split_once(':')
                .and_then(|(_, g)| g.trim().parse::<i64>().ok())
        });
        return (i64::from(uid), gid);
    }
    let Some(u) = user.map(str::trim).filter(|s| !s.is_empty()) else {
        return (1000, None);
    };
    if let Some((uid_s, gid_s)) = u.split_once(':')
        && let Ok(uid) = uid_s.parse::<i64>()
    {
        let gid = gid_s.parse::<i64>().ok();
        return (if uid == 0 { 1000 } else { uid }, gid);
    }
    if let Ok(uid) = u.parse::<i64>() {
        return (if uid == 0 { 1000 } else { uid }, None);
    }
    (1000, None)
}

fn sanitize_k8s_label(input: &str) -> String {
    let s: String = input
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(50)
        .collect();
    let trimmed = s.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    if trimmed.is_empty() {
        "step".into()
    } else {
        trimmed.to_string()
    }
}

fn sanitize_k8s_name(input: &str) -> String {
    let s: String = input
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(36)
        .collect();
    let trimmed = s.trim_matches('-');
    if trimmed.is_empty() {
        "step".into()
    } else {
        trimmed.to_string()
    }
}

#[async_trait]
impl ContainerRuntime for KubernetesPodRuntime {
    fn kind(&self) -> &'static str {
        "kubernetes"
    }

    async fn image_exists_local(&self, _image_ref: &str) -> Result<bool, RuntimeError> {
        // K8s nodes pull from the shared OCI registry; rely on OciRegistryClient HEAD.
        Ok(false)
    }

    async fn build_image(
        &self,
        spec: ImageBuildSpec,
        log_tx: Option<mpsc::Sender<RuntimeLogLine>>,
    ) -> Result<String, RuntimeError> {
        let df_path = spec.context_dir.join("Dockerfile.buildit");
        tokio::fs::write(&df_path, &spec.dockerfile_content).await?;

        let args = self.build_buildctl_args(&spec)?;
        info!(
            tag = %spec.tag,
            addr = ?self.cfg.buildkit_addr,
            "building and pushing OCI image via rootless buildkitd"
        );

        let mut cmd = Command::new(&self.cfg.buildctl_bin);
        cmd.args(&args).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| {
            RuntimeError::Unavailable(format!(
                "failed to spawn '{}' for rootless BuildKit: {e}",
                self.cfg.buildctl_bin
            ))
        })?;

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

        let build_timeout = if spec.timeout_secs == 0 {
            1800
        } else {
            spec.timeout_secs
        };
        let status = timeout(Duration::from_secs(build_timeout), child.wait())
            .await
            .map_err(|_| {
                RuntimeError::BuildFailed(format!(
                    "rootless BuildKit build timed out after {build_timeout}s"
                ))
            })?
            .map_err(RuntimeError::Io)?;

        let _ = out_handle.await;
        let stderr_text = err_handle.await.unwrap_or_default();

        if !status.success() {
            let tail = stderr_text
                .lines()
                .rev()
                .take(20)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("\n");
            return Err(RuntimeError::BuildFailed(tail));
        }

        Ok(spec.tag)
    }

    async fn run_step(
        &self,
        opts: RunOptions,
        log_tx: Option<mpsc::Sender<RuntimeLogLine>>,
    ) -> Result<(), RuntimeError> {
        let suffix = &Uuid::new_v4().simple().to_string()[..8];
        let pod_name = format!("buildit-{}-{suffix}", sanitize_k8s_name(&opts.step.name));
        let pod = self.build_step_pod(&pod_name, &opts)?;

        info!(
            pod = %pod_name,
            namespace = %self.cfg.namespace,
            network_enabled = opts.step.network_enabled,
            runtime_class = ?self.cfg.runtime_class,
            pvc = %self.cfg.work_pvc,
            "launching isolated Kubernetes step Pod"
        );

        let client = self.client().await?;
        let pods: Api<Pod> = Api::namespaced(client.clone(), &self.cfg.namespace);
        pods.create(&PostParams::default(), &pod)
            .await
            .map_err(|e| RuntimeError::ExecFailed {
                code: None,
                message: format!("failed to create pod '{pod_name}': {e}"),
            })?;

        self.wait_and_stream_pod(&pods, &pod_name, opts.timeout_secs, log_tx)
            .await
    }

    async fn pull_image(&self, _image_ref: &str) -> Result<(), RuntimeError> {
        // Handled by kubelet on Pod scheduling.
        Ok(())
    }

    async fn push_image(&self, _image_ref: &str) -> Result<(), RuntimeError> {
        // Rootless BuildKit pushes directly to OCI registry during build_image.
        Ok(())
    }

    async fn tag_image(&self, _source: &str, _target: &str) -> Result<(), RuntimeError> {
        Ok(())
    }

    async fn remove_image(&self, _image_ref: &str) -> Result<(), RuntimeError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use buildit_core::{BindMount, ContainerStep, SecretMount};

    use super::*;

    fn sample_k8s_cfg(mode: PvcAccessMode) -> KubernetesRuntimeConfig {
        KubernetesRuntimeConfig {
            namespace: "buildit-prod".into(),
            service_account: "buildit-worker".into(),
            runtime_class: Some("kata".into()),
            work_pvc: "work-buildit-worker-0".into(),
            work_dir: PathBuf::from("/var/lib/buildit-worker"),
            pvc_access_mode: mode,
            node_name: Some("node-1".into()),
            buildkit_addr: Some("tcp://buildkitd.buildit.svc.cluster.local:1234".into()),
            buildctl_bin: "buildctl".into(),
            image_pull_secrets: vec!["regcred".into()],
        }
    }

    #[test]
    fn k8s_stage2_pod_enforces_isolation_pvc_subpath_and_rwo_node_pin() {
        let rt = KubernetesPodRuntime::from_config(&sample_k8s_cfg(PvcAccessMode::Rwo));
        let opts = RunOptions {
            image: "registry.local:5000/buildit-env/alpine-3.24/aarch64:abc".into(),
            step: ContainerStep {
                name: "stage2-build".into(),
                workdir: "/workspace/src".into(),
                user: Some("builder".into()),
                user_uid: Some(1000),
                command: vec!["sh".into(), "-c".into(), "abuild -r".into()],
                env: BTreeMap::from([("SOURCE_DATE_EPOCH".into(), "1700000000".into())]),
                network_enabled: false,
            },
            mounts: vec![
                BindMount {
                    host_path: PathBuf::from("/var/lib/buildit-worker/jobs/t1/src"),
                    container_path: "/workspace/src".into(),
                    read_only: true,
                },
                BindMount {
                    host_path: PathBuf::from("/var/lib/buildit-worker/jobs/t1/out"),
                    container_path: "/workspace/out".into(),
                    read_only: false,
                },
            ],
            secret_mounts: vec![],
            memory_limit_mb: Some(4096),
            cpus: Some(2.0),
            timeout_secs: 1800,
            platform: Some("linux/arm64".into()),
        };

        let pod = rt.build_step_pod("buildit-step-test", &opts).unwrap();
        let meta = &pod.metadata;
        assert_eq!(meta.namespace.as_deref(), Some("buildit-prod"));
        assert_eq!(
            meta.labels
                .as_ref()
                .unwrap()
                .get("buildit.io/network-isolated")
                .map(String::as_str),
            Some("true")
        );

        let spec = pod.spec.as_ref().unwrap();
        assert_eq!(spec.runtime_class_name.as_deref(), Some("kata"));
        assert_eq!(spec.node_name.as_deref(), Some("node-1"));
        assert_eq!(spec.host_network, Some(false));
        assert_eq!(spec.automount_service_account_token, Some(false));

        let c = &spec.containers[0];
        let sc = c.security_context.as_ref().unwrap();
        assert_eq!(sc.run_as_non_root, Some(true));
        assert_eq!(sc.run_as_user, Some(1000));
        assert_eq!(sc.allow_privilege_escalation, Some(false));

        let vms = c.volume_mounts.as_ref().unwrap();
        assert_eq!(vms.len(), 2);
        assert_eq!(vms[0].sub_path.as_deref(), Some("jobs/t1/src"));
        assert_eq!(vms[0].read_only, Some(true));
        assert_eq!(vms[1].sub_path.as_deref(), Some("jobs/t1/out"));
        assert_eq!(vms[1].read_only, Some(false));
    }

    #[test]
    fn k8s_rwx_mode_omits_node_pin_and_mounts_signer_secret() {
        let rt = KubernetesPodRuntime::from_config(&sample_k8s_cfg(PvcAccessMode::Rwx));
        let opts = RunOptions {
            image: "registry.local/buildit-signer:0.1.0".into(),
            step: ContainerStep {
                name: "sign-rpm".into(),
                workdir: "/signing".into(),
                user: Some("1000:1000".into()),
                user_uid: Some(1000),
                command: vec!["bash".into(), "-lc".into(), "true".into()],
                env: BTreeMap::new(),
                network_enabled: false,
            },
            mounts: vec![BindMount {
                host_path: PathBuf::from("/var/lib/buildit-worker/repos/f44"),
                container_path: "/repo".into(),
                read_only: false,
            }],
            secret_mounts: vec![SecretMount {
                k8s_secret_name: "buildit-signer-gpg".into(),
                local_path: None,
                container_path: "/gpgkeys".into(),
            }],
            memory_limit_mb: Some(1024),
            cpus: None,
            timeout_secs: 300,
            platform: None,
        };

        let pod = rt.build_step_pod("buildit-sign-1", &opts).unwrap();
        let spec = pod.spec.as_ref().unwrap();
        assert_eq!(spec.node_name, None);
        let vols = spec.volumes.as_ref().unwrap();
        assert_eq!(vols.len(), 2);
        assert_eq!(
            vols[1].secret.as_ref().unwrap().secret_name.as_deref(),
            Some("buildit-signer-gpg")
        );
    }

    #[test]
    fn k8s_buildctl_args_target_remote_rootless_buildkitd() {
        let rt = KubernetesPodRuntime::from_config(&sample_k8s_cfg(PvcAccessMode::Rwo));
        let args = rt
            .build_buildctl_args(&ImageBuildSpec {
                tag: "registry.buildit.svc.cluster.local:5000/buildit-env/fedora-44/x86_64:abc"
                    .into(),
                context_dir: PathBuf::from("/var/lib/buildit-worker/ctx"),
                dockerfile_content: "FROM scratch".into(),
                platform: Some("linux/amd64".into()),
                timeout_secs: 1800,
            })
            .unwrap();
        assert_eq!(args[0], "--addr");
        assert_eq!(args[1], "tcp://buildkitd.buildit.svc.cluster.local:1234");
        assert!(args.iter().any(|a| a.contains("push=true")));
        assert!(args.iter().any(|a| a == "platform=linux/amd64"));
    }
}
