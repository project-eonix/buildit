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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RepoMutability {
    Immutable,
    #[default]
    Mutable,
}

impl RepoMutability {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Immutable => "immutable",
            Self::Mutable => "mutable",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RepoSyncPolicy {
    Pinned,
    Tracking,
}

impl RepoSyncPolicy {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pinned => "pinned",
            Self::Tracking => "tracking",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum InstalledPackageSource {
    #[default]
    External,
    Internal,
}

impl InstalledPackageSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::External => "external",
            Self::Internal => "internal",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepositoryDef {
    pub name: String,
    pub url_template: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub mutability: RepoMutability,
    #[serde(default)]
    pub sync_policy: Option<RepoSyncPolicy>,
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

    pub fn effective_sync_policy(&self) -> RepoSyncPolicy {
        if let Some(policy) = self.sync_policy {
            return policy;
        }
        match self.mutability {
            RepoMutability::Immutable => RepoSyncPolicy::Pinned,
            RepoMutability::Mutable => RepoSyncPolicy::Tracking,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InternalRepoDef {
    pub tag: String,
    pub url: String,
    pub index_digest: String,
    #[serde(default)]
    pub public_key_url: Option<String>,
    #[serde(default)]
    pub priority: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalRepoDigest {
    pub name: String,
    pub url: String,
    pub mutability: RepoMutability,
    pub sync_policy: RepoSyncPolicy,
    pub metadata_sha256: String,
    pub checked_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoSnapshotRecord {
    pub id: String,
    pub base_snapshot_id: String,
    pub distro_profile_id: String,
    pub tag_name: String,
    pub arch: String,
    #[serde(default)]
    pub external_repos: Vec<ExternalRepoDigest>,
    #[serde(default)]
    pub internal_repos: Vec<InternalRepoDef>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledPackage {
    pub name: String,
    #[serde(default)]
    pub epoch: Option<String>,
    pub version: String,
    #[serde(default)]
    pub release: Option<String>,
    #[serde(default)]
    pub arch: Option<String>,
    #[serde(default)]
    pub checksum: Option<String>,
    #[serde(default)]
    pub source: InstalledPackageSource,
}

impl InstalledPackage {
    pub fn nevra(&self) -> String {
        let mut out = self.name.clone();
        out.push('-');
        if let Some(ep) = self.epoch.as_deref()
            && !ep.is_empty()
            && ep != "0"
        {
            out.push_str(ep);
            out.push(':');
        }
        out.push_str(&self.version);
        if let Some(rel) = self.release.as_deref()
            && !rel.is_empty()
        {
            out.push('-');
            out.push_str(rel);
        }
        if let Some(arch) = self.arch.as_deref()
            && !arch.is_empty()
        {
            out.push('.');
            out.push_str(arch);
        }
        out
    }

    /// Sort canonically and collapse duplicate `(name, epoch, version, release, arch)`
    /// entries while preserving `Internal` provenance and any non-empty checksum.
    pub fn deduplicate(pkgs: &mut Vec<InstalledPackage>) {
        pkgs.sort_by(|a, b| {
            (&a.name, &a.epoch, &a.version, &a.release, &a.arch)
                .cmp(&(&b.name, &b.epoch, &b.version, &b.release, &b.arch))
        });
        let mut deduped: Vec<InstalledPackage> = Vec::with_capacity(pkgs.len());
        for pkg in pkgs.drain(..) {
            if let Some(last) = deduped.last_mut()
                && last.name == pkg.name
                && last.epoch == pkg.epoch
                && last.version == pkg.version
                && last.release == pkg.release
                && last.arch == pkg.arch
            {
                if pkg.source == InstalledPackageSource::Internal {
                    last.source = InstalledPackageSource::Internal;
                }
                if last.checksum.is_none() && pkg.checksum.is_some() {
                    last.checksum = pkg.checksum;
                }
                continue;
            }
            deduped.push(pkg);
        }
        *pkgs = deduped;
    }
}

fn default_build_uid() -> u32 {
    1000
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
    /// Optional package manager binary for RPM-family distros (e.g. `dnf5`, `dnf`, `yum`).
    #[serde(default)]
    pub package_manager: Option<String>,
    /// Optional custom bootstrap command template for `custom` family in `repo-scratch` mode.
    #[serde(default)]
    pub bootstrap_cmd: Option<String>,
    /// Optional dependency install command template for `custom` family (supports `{deps}`).
    #[serde(default)]
    pub install_deps_cmd: Option<String>,
    /// Optional installed package inventory query command for `custom` family.
    #[serde(default)]
    pub inventory_cmd: Option<Vec<String>>,
    /// Numeric UID for the unprivileged build user inside base/buildroot images and K8s Pods.
    #[serde(default = "default_build_uid")]
    pub build_uid: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourcePrepOverride {
    /// Optional command run inside the sandboxed Stage 0 container before dep extraction.
    #[serde(default)]
    pub prep_cmd: Option<String>,
    /// Optional relative subdirectory inside the prepared workspace where the recipe lives.
    #[serde(default)]
    pub recipe_subdir: Option<String>,
}

/// Optional repository-level `.buildit.yaml` manifest for custom packaging layouts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoBuilditManifest {
    #[serde(default)]
    pub prep_cmd: Option<String>,
    #[serde(default)]
    pub recipe_subdir: Option<String>,
    /// Optional per-distro or per-family overrides keyed by `distro_profile_id`
    /// (e.g. `fedora-44`) or `family` (e.g. `rpm`, `apk`, `custom`).
    #[serde(default)]
    pub distros: BTreeMap<String, SourcePrepOverride>,
}

impl RepoBuilditManifest {
    pub fn resolve_for(&self, profile_id: &str, family: DistroFamily) -> SourcePrepOverride {
        let mut out = SourcePrepOverride {
            prep_cmd: self.prep_cmd.clone(),
            recipe_subdir: self.recipe_subdir.clone(),
        };
        if let Some(fam) = self.distros.get(family.as_str()) {
            if fam.prep_cmd.is_some() {
                out.prep_cmd = fam.prep_cmd.clone();
            }
            if fam.recipe_subdir.is_some() {
                out.recipe_subdir = fam.recipe_subdir.clone();
            }
        }
        if let Some(specific) = self.distros.get(profile_id) {
            if specific.prep_cmd.is_some() {
                out.prep_cmd = specific.prep_cmd.clone();
            }
            if specific.recipe_subdir.is_some() {
                out.recipe_subdir = specific.recipe_subdir.clone();
            }
        }
        out
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceConfig {
    pub recipe_file: String,
    pub dep_extract_cmd: String,
    #[serde(default)]
    pub prep_cmd: Option<String>,
    #[serde(default)]
    pub recipe_subdir: Option<String>,
    /// Optional Stage 0 source-fetch command for remote URLs or lookaside
    /// caches (e.g., `spectool -g` for RPM dist-git or `abuild fetch && abuild
    /// verify` for APK). Executed inside a sandboxed container only when set.
    #[serde(default)]
    pub fetch_cmd: Option<String>,
    /// Optional Stage 0 source-package generation command run offline inside
    /// the sandbox container with `OUT_DIR=/workspace/srcout` (e.g.,
    /// `rpmbuild -bs`). When omitted, the worker freezes `recipe_dir` into an
    /// internal `source-bundle.tar.gz` (`kind = "src_bundle"`), which is never
    /// published to end-user repositories.
    #[serde(default)]
    pub package_cmd: Option<String>,
    /// Optional globs matching canonical source packages emitted by
    /// `package_cmd` (e.g., `["SRPMS/*.src.rpm"]`).
    #[serde(default)]
    pub source_artifact_globs: Vec<String>,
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
    #[serde(default)]
    pub installed_packages: Vec<InstalledPackage>,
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
    #[serde(default)]
    pub base_repo_snapshot_id: String,
    pub repo_snapshot_id: String,
    #[serde(default)]
    pub internal_repos: Vec<InternalRepoDef>,
    pub source_uri: String,
    pub source_ref: String,
    pub source_commit: Option<String>,
    pub source_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_date_epoch: Option<i64>,
    pub resolved_build_deps: Vec<String>,
    #[serde(default)]
    pub base_installed_packages: Vec<InstalledPackage>,
    #[serde(default)]
    pub installed_packages: Vec<InstalledPackage>,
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
