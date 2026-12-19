use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use buildit_core::{
    ContainerRuntime, ImageBuildSpec, RunOptions, RuntimeError, RuntimeLogLine,
};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio::time::timeout;
use tracing::info;

/// Kubernetes Pod runtime backend implementing `ContainerRuntime`.
/// Supports rootless BuildKit image builds and isolated Stage 2 Pods with
/// optional Kata Containers or gVisor `runtimeClassName` plus strict
/// deny-all egress NetworkPolicy labeling.
#[derive(Debug, Clone)]
pub struct KubernetesPodRuntime {
    pub namespace: String,
    pub service_account: String,
    /// Optional K8s RuntimeClass (e.g. `"kata"` or `"gvisor"`).
    pub runtime_class_name: Option<String>,
    /// Rootless BuildKit image used for building base/buildroot OCI images.
    pub buildkit_image: String,
    pub kubectl_bin: String,
}

impl Default for KubernetesPodRuntime {
    fn default() -> Self {
        Self {
            namespace: "buildit".into(),
            service_account: "buildit-worker".into(),
            runtime_class_name: None,
            buildkit_image: "moby/buildkit:rootless".into(),
            kubectl_bin: "kubectl".into(),
        }
    }
}

impl KubernetesPodRuntime {
    pub fn new(
        namespace: impl Into<String>,
        service_account: impl Into<String>,
        runtime_class_name: Option<String>,
    ) -> Self {
        Self {
            namespace: namespace.into(),
            service_account: service_account.into(),
            runtime_class_name,
            ..Self::default()
        }
    }

    /// Build a Kubernetes Pod manifest for running a build step (e.g. Stage 2
    /// offline package build). Enforces `hostNetwork: false`,
    /// `automountServiceAccountToken: false`, non-root `securityContext`,
    /// resource limits, and `buildit.io/network-isolated: "true"` label.
    pub fn build_step_pod_manifest(&self, pod_name: &str, opts: &RunOptions) -> Value {
        let env_list: Vec<Value> = opts
            .step
            .env
            .iter()
            .map(|(k, v)| json!({ "name": k, "value": v }))
            .collect();

        let mut limits = serde_json::Map::new();
        if let Some(mem_mb) = opts.memory_limit_mb {
            limits.insert("memory".into(), json!(format!("{mem_mb}Mi")));
        }
        if let Some(cpus) = opts.cpus {
            limits.insert("cpu".into(), json!(format!("{cpus:.2}")));
        }

        let mut labels = serde_json::Map::new();
        labels.insert("app.kubernetes.io/managed-by".into(), json!("buildit"));
        labels.insert("buildit.io/step".into(), json!(sanitize_k8s_label(&opts.step.name)));
        if !opts.step.network_enabled {
            labels.insert("buildit.io/network-isolated".into(), json!("true"));
        }

        let mut spec = json!({
            "restartPolicy": "Never",
            "serviceAccountName": self.service_account,
            "automountServiceAccountToken": false,
            "hostNetwork": false,
            "hostPID": false,
            "hostIPC": false,
            "activeDeadlineSeconds": opts.timeout_secs.max(60),
            "containers": [
                {
                    "name": "builder",
                    "image": opts.image,
                    "workingDir": opts.step.workdir,
                    "command": opts.step.command,
                    "env": env_list,
                    "resources": {
                        "limits": limits,
                    },
                    "securityContext": {
                        "runAsNonRoot": true,
                        "allowPrivilegeEscalation": false,
                        "capabilities": { "drop": ["ALL"] },
                        "seccompProfile": { "type": "RuntimeDefault" }
                    }
                }
            ]
        });

        if let Some(rc) = &self.runtime_class_name {
            spec["runtimeClassName"] = json!(rc);
        }

        json!({
            "apiVersion": "v1",
            "kind": "Pod",
            "metadata": {
                "name": pod_name,
                "namespace": self.namespace,
                "labels": labels,
            },
            "spec": spec,
        })
    }

    /// Build a rootless BuildKit Pod manifest to build and push an OCI image
    /// without requiring a privileged Docker daemon.
    pub fn build_buildkit_pod_manifest(&self, pod_name: &str, spec: &ImageBuildSpec) -> Value {
        let mut args = vec![
            "build".to_string(),
            "--frontend".into(),
            "dockerfile.v0".into(),
            "--local".into(),
            "context=/workspace/ctx".into(),
            "--local".into(),
            "dockerfile=/workspace/ctx".into(),
            "--opt".into(),
            "filename=Dockerfile.buildit".into(),
            "--output".into(),
            format!("type=image,name={},push=true", spec.tag),
        ];
        if let Some(platform) = &spec.platform {
            args.push("--opt".into());
            args.push(format!("platform={platform}"));
        }

        let mut pod_spec = json!({
            "restartPolicy": "Never",
            "serviceAccountName": self.service_account,
            "automountServiceAccountToken": false,
            "containers": [
                {
                    "name": "buildkit",
                    "image": self.buildkit_image,
                    "command": ["buildctl-daemonless.sh"],
                    "args": args,
                    "env": [
                        { "name": "BUILDKITD_FLAGS", "value": "--oci-worker-no-process-sandbox" }
                    ],
                    "securityContext": {
                        "runAsUser": 1000,
                        "runAsGroup": 1000,
                        "runAsNonRoot": true,
                        "seccompProfile": { "type": "Unconfined" }
                    }
                }
            ]
        });
        if let Some(rc) = &self.runtime_class_name {
            pod_spec["runtimeClassName"] = json!(rc);
        }

        json!({
            "apiVersion": "v1",
            "kind": "Pod",
            "metadata": {
                "name": pod_name,
                "namespace": self.namespace,
                "labels": {
                    "app.kubernetes.io/managed-by": "buildit",
                    "buildit.io/role": "buildkit-rootless"
                }
            },
            "spec": pod_spec
        })
    }

    async fn kubectl_apply_json(&self, manifest: &Value) -> Result<(), RuntimeError> {
        let payload = serde_json::to_vec(manifest).map_err(|e| {
            RuntimeError::BuildFailed(format!("failed to serialize k8s manifest: {e}"))
        })?;
        let mut child = Command::new(&self.kubectl_bin)
            .args(["apply", "-n", &self.namespace, "-f", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| RuntimeError::Unavailable(format!("kubectl spawn failed: {e}")))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(&payload).await?;
        }
        let out = child.wait_with_output().await?;
        if !out.status.success() {
            return Err(RuntimeError::ExecFailed {
                code: out.status.code(),
                message: String::from_utf8_lossy(&out.stderr).trim().to_string(),
            });
        }
        Ok(())
    }

    async fn wait_and_stream_pod(
        &self,
        pod_name: &str,
        timeout_secs: u64,
        log_tx: Option<mpsc::Sender<RuntimeLogLine>>,
    ) -> Result<(), RuntimeError> {
        let wait_fut = async {
            loop {
                let out = Command::new(&self.kubectl_bin)
                    .args([
                        "get",
                        "pod",
                        pod_name,
                        "-n",
                        &self.namespace,
                        "-o",
                        "jsonpath={.status.phase}",
                    ])
                    .output()
                    .await
                    .map_err(|e| RuntimeError::Unavailable(format!("kubectl get pod failed: {e}")))?;
                let phase = String::from_utf8_lossy(&out.stdout).trim().to_string();
                match phase.as_str() {
                    "Succeeded" => {
                        self.fetch_pod_logs(pod_name, log_tx).await;
                        return Ok(());
                    }
                    "Failed" => {
                        self.fetch_pod_logs(pod_name, log_tx).await;
                        return Err(RuntimeError::ExecFailed {
                            code: Some(1),
                            message: format!("kubernetes pod '{pod_name}' failed"),
                        });
                    }
                    _ => tokio::time::sleep(Duration::from_secs(2)).await,
                }
            }
        };

        let res = timeout(Duration::from_secs(timeout_secs.max(60)), wait_fut).await;
        let _ = Command::new(&self.kubectl_bin)
            .args(["delete", "pod", pod_name, "-n", &self.namespace, "--ignore-not-found"])
            .status()
            .await;

        match res {
            Ok(inner) => inner,
            Err(_) => Err(RuntimeError::ExecFailed {
                code: None,
                message: format!("kubernetes pod '{pod_name}' timed out after {timeout_secs}s"),
            }),
        }
    }

    async fn fetch_pod_logs(
        &self,
        pod_name: &str,
        log_tx: Option<mpsc::Sender<RuntimeLogLine>>,
    ) {
        let Some(tx) = log_tx else {
            return;
        };
        if let Ok(mut child) = Command::new(&self.kubectl_bin)
            .args(["logs", pod_name, "-n", &self.namespace])
            .stdout(Stdio::piped())
            .spawn()
        {
            if let Some(stdout) = child.stdout.take() {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let _ = tx
                        .send(RuntimeLogLine {
                            stream: "stdout".into(),
                            line,
                        })
                        .await;
                }
            }
            let _ = child.wait().await;
        }
    }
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
        .take(60)
        .collect();
    s.trim_matches('-').to_string()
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
        let pod_name = format!(
            "buildit-bk-{}",
            &sanitize_k8s_label(&spec.tag)
                .chars()
                .rev()
                .take(16)
                .collect::<String>()
        );
        let manifest = self.build_buildkit_pod_manifest(&pod_name, &spec);
        info!(pod = %pod_name, tag = %spec.tag, "launching rootless BuildKit Pod in Kubernetes");
        self.kubectl_apply_json(&manifest).await?;
        self.wait_and_stream_pod(&pod_name, 1800, log_tx).await?;
        Ok(spec.tag)
    }

    async fn run_step(
        &self,
        opts: RunOptions,
        log_tx: Option<mpsc::Sender<RuntimeLogLine>>,
    ) -> Result<(), RuntimeError> {
        let pod_name = format!("buildit-step-{}", sanitize_k8s_label(&opts.step.name));
        let manifest = self.build_step_pod_manifest(&pod_name, &opts);
        info!(
            pod = %pod_name,
            network_enabled = opts.step.network_enabled,
            runtime_class = ?self.runtime_class_name,
            "launching Kubernetes build step Pod"
        );
        self.kubectl_apply_json(&manifest).await?;
        self.wait_and_stream_pod(&pod_name, opts.timeout_secs, log_tx)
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

    use buildit_core::ContainerStep;

    use super::*;

    #[test]
    fn k8s_stage2_pod_enforces_network_isolation_and_runtime_class() {
        let rt = KubernetesPodRuntime::new("buildit-prod", "buildit-worker", Some("kata".into()));
        let opts = RunOptions {
            image: "registry.local:5000/buildit-env/alpine-3.24/aarch64:abc".into(),
            step: ContainerStep {
                name: "stage2-build".into(),
                workdir: "/workspace/src".into(),
                user: Some("builder".into()),
                command: vec!["sh".into(), "-c".into(), "abuild -r".into()],
                env: BTreeMap::from([("SOURCE_DATE_EPOCH".into(), "1700000000".into())]),
                network_enabled: false,
            },
            mounts: vec![],
            memory_limit_mb: Some(4096),
            cpus: Some(2.0),
            timeout_secs: 1800,
            platform: Some("linux/arm64".into()),
        };

        let pod = rt.build_step_pod_manifest("buildit-step-test", &opts);
        assert_eq!(pod["metadata"]["namespace"], "buildit-prod");
        assert_eq!(pod["metadata"]["labels"]["buildit.io/network-isolated"], "true");
        assert_eq!(pod["spec"]["runtimeClassName"], "kata");
        assert_eq!(pod["spec"]["hostNetwork"], false);
        assert_eq!(pod["spec"]["automountServiceAccountToken"], false);
        assert_eq!(pod["spec"]["containers"][0]["securityContext"]["runAsNonRoot"], true);
        assert_eq!(pod["spec"]["containers"][0]["resources"]["limits"]["memory"], "4096Mi");
    }

    #[test]
    fn k8s_buildkit_pod_uses_rootless_buildctl() {
        let rt = KubernetesPodRuntime::new("buildit", "buildit-worker", Some("gvisor".into()));
        let pod = rt.build_buildkit_pod_manifest(
            "buildit-bk-1",
            &ImageBuildSpec {
                tag: "registry.local:5000/buildit-env/fedora-44/x86_64:deadbeef".into(),
                context_dir: PathBuf::from("/tmp/ctx"),
                dockerfile_content: "FROM scratch".into(),
                platform: Some("linux/amd64".into()),
            },
        );
        assert_eq!(pod["spec"]["runtimeClassName"], "gvisor");
        assert_eq!(pod["spec"]["containers"][0]["image"], "moby/buildkit:rootless");
        assert_eq!(pod["spec"]["containers"][0]["command"][0], "buildctl-daemonless.sh");
    }
}
