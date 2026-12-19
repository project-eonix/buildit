use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CompileCacheMode {
    /// Strict reproducible mode: no shared compile cache (default).
    #[default]
    Strict,
    /// Fast mode: opt-in sccache/ccache synced with S3/MinIO while keeping Stage 2 offline.
    Fast,
}

impl CompileCacheMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Strict => "strict",
            Self::Fast => "fast",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompileCacheConfig {
    pub mode: CompileCacheMode,
    /// "sccache" or "ccache"
    pub tool: String,
    pub s3_endpoint: Option<String>,
    pub s3_bucket: Option<String>,
    pub s3_prefix: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DistroFamily {
    Rpm,
    Apk,
    Custom,
}

impl DistroFamily {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Rpm => "rpm",
            Self::Apk => "apk",
            Self::Custom => "custom",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BuildrootMode {
    RepoScratch,
    BaseImage,
}

impl BuildrootMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::RepoScratch => "repo-scratch",
            Self::BaseImage => "base-image",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SignAlgo {
    GpgRpm,
    AbuildRsa,
    None,
}

impl SignAlgo {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::GpgRpm => "gpg-rpm",
            Self::AbuildRsa => "abuild-rsa",
            Self::None => "none",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceType {
    Git,
    Upload,
    Webhook,
    Rebuild,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuildState {
    Queued,
    Preparing,
    EnvBuilding,
    Building,
    Signing,
    Indexing,
    Succeeded,
    Failed,
    Canceled,
}

impl BuildState {
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Canceled)
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Preparing => "preparing",
            Self::EnvBuilding => "env_building",
            Self::Building => "building",
            Self::Signing => "signing",
            Self::Indexing => "indexing",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Canceled => "canceled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskKind {
    Prep,
    Env,
    Build,
    Sign,
    Repo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskState {
    Queued,
    Leased,
    Running,
    Succeeded,
    Failed,
    Canceled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EnvLayerKind {
    Buildroot,
    Base,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepositoryDef {
    pub name: String,
    pub url_template: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

impl RepositoryDef {
    pub fn render_url(&self, version: &str, arch: &str) -> String {
        self.url_template
            .replace("{version}", version)
            .replace("{arch}", arch)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildrootConfig {
    pub mode: BuildrootMode,
    #[serde(default)]
    pub bootstrap_image: Option<String>,
    #[serde(default)]
    pub base_image_digests: BTreeMap<String, String>,
    #[serde(default)]
    pub base_packages: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceConfig {
    pub recipe_file: String,
    pub dep_extract_cmd: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildConfig {
    pub user: String,
    pub cmd: String,
    #[serde(default)]
    pub artifact_globs: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoConfig {
    pub index_cmd: String,
    pub sign_algo: SignAlgo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DistroProfile {
    pub id: String,
    pub version: String,
    pub family: DistroFamily,
    pub display_name: String,
    pub arches: Vec<String>,
    pub buildroot: BuildrootConfig,
    pub repositories: Vec<RepositoryDef>,
    pub source: SourceConfig,
    pub build: BuildConfig,
    pub repo: RepoConfig,
}

impl DistroProfile {
    pub fn profile_key(&self) -> String {
        format!("{}-{}", self.id, self.version)
    }

    pub fn supports_arch(&self, arch: &str) -> bool {
        self.arches.iter().any(|a| a == arch)
    }

    pub fn base_image_digest_for(&self, arch: &str) -> Option<&str> {
        self.buildroot.base_image_digests.get(arch).map(String::as_str)
    }

    pub fn rendered_repos(&self, arch: &str) -> Vec<(String, String)> {
        self.repositories
            .iter()
            .filter(|r| r.enabled)
            .map(|r| (r.name.clone(), r.render_url(&self.version, arch)))
            .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvImageRecord {
    pub env_key: String,
    pub layer_kind: EnvLayerKind,
    pub parent_env_key: Option<String>,
    pub distro_profile_id: String,
    pub arch: String,
    pub buildroot_mode: BuildrootMode,
    pub repo_snapshot_id: Option<String>,
    pub oci_ref: String,
    pub oci_digest: Option<String>,
    pub deps: Vec<String>,
    pub size_bytes: u64,
    pub hit_count: u64,
    pub pinned: bool,
    pub last_used_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArtifactRecord {
    pub id: Uuid,
    pub build_id: Uuid,
    pub arch: String,
    pub filename: String,
    pub kind: String,
    pub path_or_key: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub signed: bool,
    pub signing_key_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildManifest {
    pub schema_version: u32,
    pub distro_profile_id: String,
    pub arch: String,
    pub buildroot_mode: BuildrootMode,
    pub base_env_key: String,
    pub env_key: String,
    pub env_image_ref: String,
    pub env_image_digest: Option<String>,
    #[serde(default)]
    pub base_image_size_bytes: Option<u64>,
    #[serde(default)]
    pub env_image_size_bytes: Option<u64>,
    pub env_cache_hit: bool,
    pub base_cache_hit: bool,
    pub repo_snapshot_id: String,
    pub source_uri: String,
    pub source_ref: String,
    pub source_commit: Option<String>,
    pub source_sha256: Option<String>,
    pub resolved_build_deps: Vec<String>,
    pub network_isolated: bool,
    #[serde(default)]
    pub compile_cache_mode: CompileCacheMode,
    pub built_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub id: u64,
    pub stage: String,
    pub stream: String,
    pub line: String,
    pub timestamp: DateTime<Utc>,
}
