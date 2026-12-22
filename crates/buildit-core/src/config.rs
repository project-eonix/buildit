//! Structured YAML configuration models for `buildit-hub` and `buildit-worker`.
//!
//! Non-sensitive configuration lives exclusively in YAML config files
//! (`--config` / `BUILDIT_CONFIG`). Sensitive credentials (tokens, database
//! URLs, S3 keys, OIDC secrets) are read exclusively from environment
//! variables and never stored in YAML files.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read config file '{path}': {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse YAML config '{path}': {source}")]
    Yaml {
        path: PathBuf,
        #[source]
        source: serde_yaml::Error,
    },
    #[error("invalid configuration: {0}")]
    Invalid(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RuntimeKind {
    #[default]
    Docker,
    Kubernetes,
}

impl RuntimeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Docker => "docker",
            Self::Kubernetes => "kubernetes",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DockerMountMode {
    /// Detect `/.dockerenv`: use `copy` inside containers (DooD) and `bind` on bare-metal.
    #[default]
    Auto,
    /// Direct host bind mounts (`-v host:container`), zero-copy on bare-metal.
    Bind,
    /// `docker create` + `docker cp` + `docker start` + `docker cp`, works in DooD without host path mapping.
    Copy,
}

fn default_docker_binary() -> String {
    "docker".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DockerRuntimeConfig {
    #[serde(default = "default_docker_binary")]
    pub binary: String,
    #[serde(default)]
    pub use_buildx: bool,
    #[serde(default)]
    pub mount_mode: DockerMountMode,
}

impl Default for DockerRuntimeConfig {
    fn default() -> Self {
        Self {
            binary: default_docker_binary(),
            use_buildx: false,
            mount_mode: DockerMountMode::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "UPPERCASE")]
pub enum PvcAccessMode {
    /// ReadWriteOnce: pin spawned Pods to the controller Pod's node.
    #[default]
    Rwo,
    /// ReadWriteMany: allow spawned Pods to schedule on any node.
    Rwx,
}

fn default_k8s_namespace() -> String {
    "buildit".into()
}

fn default_k8s_service_account() -> String {
    "buildit-worker".into()
}

fn default_buildctl_bin() -> String {
    "buildctl".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KubernetesRuntimeConfig {
    #[serde(default = "default_k8s_namespace")]
    pub namespace: String,
    #[serde(default = "default_k8s_service_account")]
    pub service_account: String,
    #[serde(default)]
    pub runtime_class: Option<String>,
    /// Shared PVC name mounted at `work_dir`. Supports `${POD_NAME}` expansion
    /// for StatefulSet per-replica PVCs (e.g. `work-${POD_NAME}`).
    #[serde(default)]
    pub work_pvc: String,
    /// Mount root of `work_pvc` inside the controller Pod (used to compute `subPath`).
    #[serde(default)]
    pub work_dir: PathBuf,
    #[serde(default)]
    pub pvc_access_mode: PvcAccessMode,
    /// Optional explicit node name override; when omitted in RWO mode,
    /// Downward API env `NODE_NAME` is used.
    #[serde(default)]
    pub node_name: Option<String>,
    /// Rootless BuildKit daemon address (e.g. `tcp://buildkitd.buildit.svc.cluster.local:1234`).
    #[serde(default)]
    pub buildkit_addr: Option<String>,
    #[serde(default = "default_buildctl_bin")]
    pub buildctl_bin: String,
    #[serde(default)]
    pub image_pull_secrets: Vec<String>,
}

impl Default for KubernetesRuntimeConfig {
    fn default() -> Self {
        Self {
            namespace: default_k8s_namespace(),
            service_account: default_k8s_service_account(),
            runtime_class: None,
            work_pvc: String::new(),
            work_dir: PathBuf::new(),
            pvc_access_mode: PvcAccessMode::Rwo,
            node_name: None,
            buildkit_addr: None,
            buildctl_bin: default_buildctl_bin(),
            image_pull_secrets: Vec::new(),
        }
    }
}

impl KubernetesRuntimeConfig {
    /// Resolve runtime placeholders (`${POD_NAME}`) and Downward API `NODE_NAME`.
    pub fn resolved(&self) -> Self {
        let mut out = self.clone();
        out.work_pvc = expand_pod_template(&out.work_pvc);
        if out.node_name.is_none() {
            out.node_name = std::env::var("NODE_NAME").ok().filter(|s| !s.is_empty());
        }
        out
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RuntimeConfig {
    #[serde(default)]
    pub kind: RuntimeKind,
    #[serde(default)]
    pub docker: DockerRuntimeConfig,
    #[serde(default)]
    pub kubernetes: KubernetesRuntimeConfig,
}

fn default_bind() -> String {
    "0.0.0.0:8080".into()
}

fn default_profiles_dir() -> PathBuf {
    PathBuf::from("profiles")
}

fn default_data_dir() -> PathBuf {
    PathBuf::from(".buildit-data")
}

fn default_registry() -> String {
    "127.0.0.1:5000".into()
}

fn default_true() -> bool {
    true
}

fn default_repo_probe_interval_secs() -> u64 {
    300
}

fn default_s3_region() -> String {
    "us-east-1".into()
}

fn default_roles_claim() -> String {
    "roles".into()
}

fn default_public_keys_dir() -> PathBuf {
    PathBuf::from(".dev-secrets")
}

fn default_web_dist_dir() -> PathBuf {
    PathBuf::from("web/dist")
}

fn default_sso_groups_header() -> String {
    "x-remote-groups".into()
}

fn default_task_lease_secs() -> u64 {
    1800
}

fn default_worker_stale_after_secs() -> i64 {
    90
}

fn default_max_upload_mb() -> u64 {
    512
}

fn default_signer_memory_mb() -> Option<u64> {
    Some(1024)
}

fn default_signer_timeout_secs() -> u64 {
    300
}

fn default_signer_run_as_user() -> String {
    "1000:1000".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct S3FileConfig {
    pub endpoint: String,
    pub bucket: String,
    #[serde(default = "default_s3_region")]
    pub region: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OidcFileConfig {
    pub issuer: String,
    pub client_id: String,
    #[serde(default = "default_roles_claim")]
    pub roles_claim: String,
    #[serde(default)]
    pub rs256_pubkey_file: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignerFileConfig {
    /// OCI image containing GPG/rpmsign/createrepo tooling for RPM signing.
    #[serde(default)]
    pub rpm_image: Option<String>,
    /// Optional OCI image containing abuild-sign/apk tooling for APK signing.
    #[serde(default)]
    pub apk_image: Option<String>,
    /// Directory containing ONLY public keys for hub API/UI discovery.
    #[serde(default = "default_public_keys_dir")]
    pub public_keys_dir: PathBuf,
    /// Docker mode: local directory containing signing private keys (mounted
    /// read-only only into ephemeral signer containers).
    #[serde(default)]
    pub secrets_dir: Option<PathBuf>,
    /// Kubernetes mode: Secret name containing GPG private key material,
    /// mounted ONLY into ephemeral offline Signer Pods.
    #[serde(default)]
    pub gpg_secret_name: Option<String>,
    /// Kubernetes mode: Secret name containing abuild RSA key material,
    /// mounted ONLY into ephemeral offline Signer Pods.
    #[serde(default)]
    pub abuild_secret_name: Option<String>,
    /// Optional abuild private key filename inside `/keys` (e.g. `release.rsa`).
    /// When omitted, the signer auto-discovers the `*.rsa` key pair in `/keys`.
    #[serde(default)]
    pub abuild_key_name: Option<String>,
    /// Optional environment variable name providing the GPG signing passphrase.
    #[serde(default)]
    pub gpg_passphrase_env: Option<String>,
    #[serde(default = "default_signer_memory_mb")]
    pub memory_limit_mb: Option<u64>,
    #[serde(default = "default_signer_timeout_secs")]
    pub timeout_secs: u64,
    #[serde(default = "default_signer_run_as_user")]
    pub run_as_user: String,
}

impl Default for SignerFileConfig {
    fn default() -> Self {
        Self {
            rpm_image: None,
            apk_image: None,
            public_keys_dir: default_public_keys_dir(),
            secrets_dir: None,
            gpg_secret_name: None,
            abuild_secret_name: None,
            abuild_key_name: None,
            gpg_passphrase_env: None,
            memory_limit_mb: default_signer_memory_mb(),
            timeout_secs: default_signer_timeout_secs(),
            run_as_user: default_signer_run_as_user(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyConfig {
    /// Fallback proxy URL for outbound connections (`http://`, `https://`,
    /// `socks5://`, or `socks5h://`).
    #[serde(default)]
    pub all_proxy: Option<String>,
    /// Optional HTTP-specific proxy URL override.
    #[serde(default)]
    pub http_proxy: Option<String>,
    /// Optional HTTPS-specific proxy URL override.
    #[serde(default)]
    pub https_proxy: Option<String>,
    /// Comma-separated hosts, domain suffixes, or CIDRs that bypass the proxy.
    #[serde(default)]
    pub no_proxy: Option<String>,
}

impl ProxyConfig {
    fn non_empty(val: &Option<String>) -> Option<&str> {
        val.as_deref().map(str::trim).filter(|s| !s.is_empty())
    }

    pub fn is_configured(&self) -> bool {
        Self::non_empty(&self.all_proxy).is_some()
            || Self::non_empty(&self.http_proxy).is_some()
            || Self::non_empty(&self.https_proxy).is_some()
    }

    pub fn effective_all_proxy(&self) -> Option<&str> {
        Self::non_empty(&self.all_proxy)
    }

    pub fn effective_http_proxy(&self) -> Option<&str> {
        Self::non_empty(&self.http_proxy).or_else(|| self.effective_all_proxy())
    }

    pub fn effective_https_proxy(&self) -> Option<&str> {
        Self::non_empty(&self.https_proxy).or_else(|| self.effective_all_proxy())
    }

    /// Merge built-in local/cluster bypass entries, caller-supplied internal
    /// hosts (such as hub or registry hostnames), and user `no_proxy` entries.
    pub fn effective_no_proxy(&self, extra_bypass: &[&str]) -> String {
        let mut entries: Vec<String> = Vec::new();
        let mut push_unique = |raw: &str| {
            let trimmed = raw.trim();
            if !trimmed.is_empty() && !entries.iter().any(|e| e.eq_ignore_ascii_case(trimmed)) {
                entries.push(trimmed.to_string());
            }
        };
        for base in ["localhost", "127.0.0.1", "::1", ".svc", ".cluster.local"] {
            push_unique(base);
        }
        for extra in extra_bypass {
            for part in extra.split(',') {
                push_unique(part);
            }
        }
        if let Some(user_np) = Self::non_empty(&self.no_proxy) {
            for part in user_np.split(',') {
                push_unique(part);
            }
        }
        entries.join(",")
    }

    /// Build uppercase and lowercase proxy environment variables for outbound
    /// subprocesses such as `git`.
    pub fn env_pairs(&self, extra_bypass: &[&str]) -> Vec<(&'static str, String)> {
        if !self.is_configured() {
            return Vec::new();
        }
        let mut envs = Vec::new();
        if let Some(all) = self.effective_all_proxy() {
            envs.push(("ALL_PROXY", all.to_string()));
            envs.push(("all_proxy", all.to_string()));
        }
        if let Some(http) = self.effective_http_proxy() {
            envs.push(("HTTP_PROXY", http.to_string()));
            envs.push(("http_proxy", http.to_string()));
        }
        if let Some(https) = self.effective_https_proxy() {
            envs.push(("HTTPS_PROXY", https.to_string()));
            envs.push(("https_proxy", https.to_string()));
        }
        let no_proxy = self.effective_no_proxy(extra_bypass);
        if !no_proxy.is_empty() {
            envs.push(("NO_PROXY", no_proxy.clone()));
            envs.push(("no_proxy", no_proxy));
        }
        envs
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        for (field, val) in [
            ("proxy.all_proxy", &self.all_proxy),
            ("proxy.http_proxy", &self.http_proxy),
            ("proxy.https_proxy", &self.https_proxy),
        ] {
            if let Some(url) = Self::non_empty(val) {
                let valid_scheme = url.starts_with("http://")
                    || url.starts_with("https://")
                    || url.starts_with("socks5://")
                    || url.starts_with("socks5h://");
                if !valid_scheme {
                    return Err(ConfigError::Invalid(format!(
                        "{field} must start with http://, https://, socks5://, or socks5h://"
                    )));
                }
            }
        }
        Ok(())
    }

    /// Return a log-safe summary with any embedded `user:pass@` stripped.
    pub fn redacted_summary(&self) -> String {
        fn redact(u: &str) -> String {
            if let Some(scheme_end) = u.find("://") {
                let rest = &u[scheme_end + 3..];
                if let Some(at) = rest.find('@') {
                    return format!("{}***@{}", &u[..scheme_end + 3], &rest[at + 1..]);
                }
            }
            u.to_string()
        }
        let mut parts = Vec::new();
        if let Some(v) = self.effective_all_proxy() {
            parts.push(format!("all={}", redact(v)));
        }
        if let Some(v) = Self::non_empty(&self.http_proxy) {
            parts.push(format!("http={}", redact(v)));
        }
        if let Some(v) = Self::non_empty(&self.https_proxy) {
            parts.push(format!("https={}", redact(v)));
        }
        if let Some(v) = Self::non_empty(&self.no_proxy) {
            parts.push(format!("no_proxy={v}"));
        }
        parts.join(", ")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HubFileConfig {
    #[serde(default = "default_bind")]
    pub bind: String,
    #[serde(default = "default_profiles_dir")]
    pub profiles_dir: PathBuf,
    #[serde(default = "default_data_dir")]
    pub data_dir: PathBuf,
    #[serde(default = "default_web_dist_dir")]
    pub web_dist_dir: PathBuf,
    #[serde(default = "default_registry")]
    pub registry: String,
    /// Allow plain HTTP or self-signed TLS when querying the OCI registry.
    #[serde(default)]
    pub registry_insecure: bool,
    /// Externally reachable base URL of buildit-hub (used for mirrorlists,
    /// webhook commit status links, and SBOM/SLSA URIs).
    #[serde(default)]
    pub public_base_url: Option<String>,
    /// Base URL reachable by Stage 1 buildroot containers for internal tag repos.
    #[serde(default)]
    pub internal_repo_base_url: Option<String>,
    #[serde(default = "default_repo_probe_interval_secs")]
    pub repo_probe_interval_secs: u64,
    #[serde(default = "default_task_lease_secs")]
    pub task_lease_secs: u64,
    #[serde(default = "default_worker_stale_after_secs")]
    pub worker_stale_after_secs: i64,
    /// Maximum HTTP request body size (in MiB) accepted for uploads.
    #[serde(default = "default_max_upload_mb")]
    pub max_upload_mb: u64,
    #[serde(default)]
    pub auth_required: bool,
    #[serde(default = "default_true")]
    pub real_workers: bool,
    #[serde(default)]
    pub otel_endpoint: Option<String>,
    #[serde(default)]
    pub sso_user_header: Option<String>,
    #[serde(default = "default_sso_groups_header")]
    pub sso_groups_header: String,
    #[serde(default)]
    pub s3: Option<S3FileConfig>,
    #[serde(default)]
    pub oidc: Option<OidcFileConfig>,
    #[serde(default)]
    pub signer: SignerFileConfig,
    #[serde(default)]
    pub runtime: RuntimeConfig,
    #[serde(default)]
    pub proxy: ProxyConfig,
}

impl Default for HubFileConfig {
    fn default() -> Self {
        Self {
            bind: default_bind(),
            profiles_dir: default_profiles_dir(),
            data_dir: default_data_dir(),
            web_dist_dir: default_web_dist_dir(),
            registry: default_registry(),
            registry_insecure: false,
            public_base_url: None,
            internal_repo_base_url: None,
            repo_probe_interval_secs: default_repo_probe_interval_secs(),
            task_lease_secs: default_task_lease_secs(),
            worker_stale_after_secs: default_worker_stale_after_secs(),
            max_upload_mb: default_max_upload_mb(),
            auth_required: false,
            real_workers: true,
            otel_endpoint: None,
            sso_user_header: None,
            sso_groups_header: default_sso_groups_header(),
            s3: None,
            oidc: None,
            signer: SignerFileConfig::default(),
            runtime: RuntimeConfig::default(),
            proxy: ProxyConfig::default(),
        }
    }
}

impl HubFileConfig {
    pub fn load_yaml(path: &Path) -> Result<Self, ConfigError> {
        let raw = std::fs::read_to_string(path).map_err(|source| ConfigError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let mut cfg: Self = serde_yaml::from_str(&raw).map_err(|source| ConfigError::Yaml {
            path: path.to_path_buf(),
            source,
        })?;
        if cfg.runtime.kubernetes.work_dir.as_os_str().is_empty() {
            cfg.runtime.kubernetes.work_dir = cfg.data_dir.clone();
        }
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        self.proxy.validate()?;
        if self.max_upload_mb == 0 {
            return Err(ConfigError::Invalid(
                "max_upload_mb must be greater than 0".into(),
            ));
        }
        if self.runtime.kind == RuntimeKind::Kubernetes {
            if self.runtime.kubernetes.work_pvc.trim().is_empty() {
                return Err(ConfigError::Invalid(
                    "runtime.kubernetes.work_pvc must be set when runtime.kind is kubernetes".into(),
                ));
            }
        }
        Ok(())
    }
}

fn default_hub_url() -> String {
    "http://127.0.0.1:8080".into()
}

fn default_worker_name() -> String {
    "worker-local".into()
}

pub fn default_worker_arch() -> String {
    std::env::consts::ARCH.to_string()
}

fn default_worker_work_dir() -> PathBuf {
    PathBuf::from(".buildit-worker-work")
}

fn default_concurrency() -> u32 {
    1
}

fn default_compile_cache_tool() -> String {
    "sccache".into()
}

fn default_prep_memory_mb() -> Option<u64> {
    Some(512)
}

fn default_prep_timeout_secs() -> u64 {
    180
}

fn default_env_build_timeout_secs() -> u64 {
    1800
}

fn default_build_memory_mb() -> Option<u64> {
    Some(4096)
}

fn default_build_timeout_secs() -> u64 {
    3600
}

fn default_inventory_memory_mb() -> Option<u64> {
    Some(512)
}

fn default_inventory_timeout_secs() -> u64 {
    60
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerLimitsConfig {
    #[serde(default = "default_prep_memory_mb")]
    pub prep_memory_mb: Option<u64>,
    #[serde(default = "default_prep_timeout_secs")]
    pub prep_timeout_secs: u64,
    #[serde(default = "default_env_build_timeout_secs")]
    pub env_build_timeout_secs: u64,
    #[serde(default = "default_build_memory_mb")]
    pub build_memory_mb: Option<u64>,
    #[serde(default)]
    pub build_cpus: Option<f32>,
    #[serde(default = "default_build_timeout_secs")]
    pub build_timeout_secs: u64,
    #[serde(default = "default_inventory_memory_mb")]
    pub inventory_memory_mb: Option<u64>,
    #[serde(default = "default_inventory_timeout_secs")]
    pub inventory_timeout_secs: u64,
}

impl Default for WorkerLimitsConfig {
    fn default() -> Self {
        Self {
            prep_memory_mb: default_prep_memory_mb(),
            prep_timeout_secs: default_prep_timeout_secs(),
            env_build_timeout_secs: default_env_build_timeout_secs(),
            build_memory_mb: default_build_memory_mb(),
            build_cpus: None,
            build_timeout_secs: default_build_timeout_secs(),
            inventory_memory_mb: default_inventory_memory_mb(),
            inventory_timeout_secs: default_inventory_timeout_secs(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerCompileCacheConfig {
    #[serde(default = "default_compile_cache_tool")]
    pub tool: String,
    #[serde(default)]
    pub s3_endpoint: Option<String>,
    #[serde(default)]
    pub s3_bucket: Option<String>,
}

impl Default for WorkerCompileCacheConfig {
    fn default() -> Self {
        Self {
            tool: default_compile_cache_tool(),
            s3_endpoint: None,
            s3_bucket: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerFileConfig {
    #[serde(default = "default_hub_url")]
    pub hub_url: String,
    /// Supports `${POD_NAME}` expansion for StatefulSet workers.
    #[serde(default = "default_worker_name")]
    pub name: String,
    #[serde(default = "default_worker_arch")]
    pub arch: String,
    #[serde(default = "default_registry")]
    pub registry: String,
    /// Allow plain HTTP or self-signed TLS when probing the OCI registry cache.
    #[serde(default)]
    pub registry_insecure: bool,
    /// Optional fallback sandbox image when a profile defines neither
    /// `bootstrap_image` nor a matching `base_image_digests` entry.
    #[serde(default)]
    pub default_sandbox_image: Option<String>,
    #[serde(default = "default_worker_work_dir")]
    pub work_dir: PathBuf,
    #[serde(default = "default_concurrency")]
    pub concurrency: u32,
    #[serde(default)]
    pub limits: WorkerLimitsConfig,
    #[serde(default)]
    pub compile_cache: WorkerCompileCacheConfig,
    #[serde(default)]
    pub runtime: RuntimeConfig,
    #[serde(default)]
    pub proxy: ProxyConfig,
}

impl Default for WorkerFileConfig {
    fn default() -> Self {
        Self {
            hub_url: default_hub_url(),
            name: default_worker_name(),
            arch: default_worker_arch(),
            registry: default_registry(),
            registry_insecure: false,
            default_sandbox_image: None,
            work_dir: default_worker_work_dir(),
            concurrency: default_concurrency(),
            limits: WorkerLimitsConfig::default(),
            compile_cache: WorkerCompileCacheConfig::default(),
            runtime: RuntimeConfig::default(),
            proxy: ProxyConfig::default(),
        }
    }
}

impl WorkerFileConfig {
    pub fn load_yaml(path: &Path) -> Result<Self, ConfigError> {
        let raw = std::fs::read_to_string(path).map_err(|source| ConfigError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let mut cfg: Self = serde_yaml::from_str(&raw).map_err(|source| ConfigError::Yaml {
            path: path.to_path_buf(),
            source,
        })?;
        cfg.name = expand_pod_template(&cfg.name);
        if cfg.runtime.kubernetes.work_dir.as_os_str().is_empty() {
            cfg.runtime.kubernetes.work_dir = cfg.work_dir.clone();
        }
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        self.proxy.validate()?;
        if self.runtime.kind == RuntimeKind::Kubernetes {
            if self.runtime.kubernetes.work_pvc.trim().is_empty() {
                return Err(ConfigError::Invalid(
                    "runtime.kubernetes.work_pvc must be set when runtime.kind is kubernetes".into(),
                ));
            }
            if self
                .runtime
                .kubernetes
                .buildkit_addr
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
            {
                return Err(ConfigError::Invalid(
                    "runtime.kubernetes.buildkit_addr must be set for Kubernetes workers".into(),
                ));
            }
        }
        Ok(())
    }
}

/// Expand `${POD_NAME}` using Kubernetes Downward API `POD_NAME` (falling back
/// to `HOSTNAME`) so static ConfigMaps work cleanly across StatefulSet replicas.
pub fn expand_pod_template(input: &str) -> String {
    if !input.contains("${POD_NAME}") {
        return input.to_string();
    }
    let pod_name = std::env::var("POD_NAME")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("HOSTNAME").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "local".into());
    input.replace("${POD_NAME}", &pod_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_k8s_worker_yaml_and_validate() {
        let yaml = r#"
hub_url: http://buildit-hub.buildit.svc.cluster.local:8080
name: worker-x86_64-${POD_NAME}
arch: x86_64
registry: registry.buildit.svc.cluster.local:5000
work_dir: /var/lib/buildit-worker
runtime:
  kind: kubernetes
  kubernetes:
    namespace: buildit
    service_account: buildit-worker
    work_pvc: work-${POD_NAME}
    pvc_access_mode: RWO
    buildkit_addr: tcp://buildkitd.buildit.svc.cluster.local:1234
"#;
        let cfg: WorkerFileConfig = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(cfg.runtime.kind, RuntimeKind::Kubernetes);
        assert_eq!(cfg.runtime.kubernetes.pvc_access_mode, PvcAccessMode::Rwo);
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn k8s_worker_config_requires_work_pvc_and_buildkit_addr() {
        let mut cfg = WorkerFileConfig::default();
        cfg.runtime.kind = RuntimeKind::Kubernetes;
        assert!(cfg.validate().is_err());
        cfg.runtime.kubernetes.work_pvc = "work-0".into();
        assert!(cfg.validate().is_err());
        cfg.runtime.kubernetes.buildkit_addr = Some("tcp://buildkitd:1234".into());
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn parse_docker_hub_yaml_defaults() {
        let yaml = r#"
bind: 0.0.0.0:8080
registry: registry:5000
runtime:
  kind: docker
  docker:
    mount_mode: auto
signer:
  rpm_image: buildit-signer:0.1.0
  public_keys_dir: /etc/buildit/pubkeys
  secrets_dir: /run/secrets/buildit-signer
"#;
        let cfg: HubFileConfig = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(cfg.runtime.kind, RuntimeKind::Docker);
        assert_eq!(cfg.runtime.docker.mount_mode, DockerMountMode::Auto);
        assert_eq!(cfg.max_upload_mb, 512);
        assert!(cfg.validate().is_ok());

        let mut bad = cfg.clone();
        bad.max_upload_mb = 0;
        assert!(bad.validate().is_err());

        let custom_yaml = format!("{yaml}max_upload_mb: 1024\n");
        let custom_cfg: HubFileConfig = serde_yaml::from_str(&custom_yaml).unwrap();
        assert_eq!(custom_cfg.max_upload_mb, 1024);
        assert!(custom_cfg.validate().is_ok());
    }

    #[test]
    fn proxy_config_parses_validates_and_builds_env_pairs() {
        let yaml = r#"
hub_url: http://buildit-hub.buildit.svc.cluster.local
proxy:
  all_proxy: socks5://proxy.example.internal:10801
  no_proxy: .example.internal,mirror.example.com
"#;
        let cfg: WorkerFileConfig = serde_yaml::from_str(yaml).unwrap();
        assert!(cfg.proxy.is_configured());
        assert!(cfg.validate().is_ok());
        let pairs = cfg.proxy.env_pairs(&["registry.example.internal"]);
        assert!(pairs
            .iter()
            .any(|(k, v)| *k == "HTTPS_PROXY" && v == "socks5://proxy.example.internal:10801"));
        assert!(pairs
            .iter()
            .any(|(k, v)| *k == "NO_PROXY" && v.contains("registry.example.internal") && v.contains(".svc")));

        let bad = ProxyConfig {
            all_proxy: Some("ftp://invalid:21".into()),
            ..Default::default()
        };
        assert!(bad.validate().is_err());
    }
}
